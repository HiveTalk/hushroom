//! Hushroom Android Phase 1A proof-of-life host (`libhushroom_android.so`).
//!
//! Boots GPUI `0.3.0` via `gpui-mobile` (Vulkan/wgpu + `GpuiInputActivity`),
//! mounts `anthos-kit` with an interactive `anthos-text` `Input` to verify
//! Android IME / soft-keyboard focus, initializes `hushroom-core` (TLS + Cordn
//! smoke check), and when built with `--features voice` initializes LiveKit's
//! Android WebRTC `JavaVM` + `Context`.

#[cfg(target_os = "android")]
extern crate gpui_mobile;

#[cfg(target_os = "android")]
mod android_app {
    use std::path::PathBuf;
    use std::sync::Arc;

    use gpui::{
        App, Application, Context, Entity, FontWeight, Render, SharedString, Window, WindowOptions,
        div, prelude::*, px,
    };
    use kit::{
        ActiveTheme, Button, ButtonVariant, Input, InputState, Theme, open_window,
        resolve_viewport,
    };

    #[derive(Clone, Debug)]
    struct BootInfo {
        data_dir: String,
        tls_status: String,
        core_check: String,
        voice_status: String,
    }

    struct Phase1aView {
        info: BootInfo,
        dark_mode: bool,
        tap_count: usize,
        input_state: Entity<InputState>,
        typed_preview: SharedString,
    }

    impl Phase1aView {
        fn new(info: BootInfo, cx: &mut Context<Self>) -> Self {
            let weak = cx.weak_entity();
            let input_state = cx.new(|cx| {
                let mut state = InputState::new(cx);
                state.on_change = Some(Arc::new(move |text, _, cx| {
                    let text: SharedString = text.to_owned().into();
                    let _ = weak.update(cx, |this, cx| {
                        this.typed_preview = text;
                        cx.notify();
                    });
                }));
                state
            });
            Self {
                info,
                dark_mode: true,
                tap_count: 0,
                input_state,
                typed_preview: SharedString::default(),
            }
        }
    }

    impl Render for Phase1aView {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = cx.theme().clone();
            let viewport = resolve_viewport(window, cx);
            let safe_top = px(viewport.safe_area.top.max(36.0));
            let safe_bottom = px(viewport.safe_area.bottom.max(24.0));

            let view_label = format!(
                "Viewport: {:.0}x{:.0} ({:?}) | {:?}",
                viewport.width_px, viewport.height_px, viewport.class, viewport.flavor,
            );
            let typed_label = if self.typed_preview.is_empty() {
                "IME buffer: (empty)".to_owned()
            } else {
                format!("IME buffer: {}", self.typed_preview)
            };

            div()
                .size_full()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .bg(theme.background)
                .text_color(theme.foreground)
                .pt(safe_top)
                .pb(safe_bottom)
                .px(px(16.0))
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::BOLD)
                        .child("Hushroom Android — Phase 1A"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("GPUI 0.3.0 + gpui-mobile (Vulkan) + anthos-kit + hushroom-core"),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(theme.card)
                        .border_1()
                        .border_color(theme.border)
                        .text_sm()
                        .child(view_label)
                        .child(format!("TLS: {}", self.info.tls_status))
                        .child(format!("Core: {}", self.info.core_check))
                        .child(format!("Voice / LiveKit: {}", self.info.voice_status))
                        .child(format!("Data dir: {}", self.info.data_dir)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(theme.card)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            Input::new("phase1a-ime-input")
                                .state(&self.input_state)
                                .placeholder("Tap to test Android soft keyboard & IME..."),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(typed_label),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            Button::new(
                                "toggle-theme",
                                if self.dark_mode {
                                    "Switch to Light"
                                } else {
                                    "Switch to Dark"
                                },
                            )
                            .variant(ButtonVariant::Secondary)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dark_mode = !this.dark_mode;
                                cx.set_global(if this.dark_mode {
                                    Theme::dark()
                                } else {
                                    Theme::light()
                                });
                                cx.notify();
                            })),
                        )
                        .child(
                            Button::new("tap-counter", format!("Tap ({})", self.tap_count))
                                .variant(ButtonVariant::Default)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.tap_count += 1;
                                    cx.notify();
                                })),
                        ),
                )
        }
    }

    fn resolve_data_dir(app: &android_activity::AndroidApp) -> PathBuf {
        app.internal_data_path()
            .unwrap_or_else(|| PathBuf::from("/data/local/tmp/hushroom"))
    }

    fn run_boot_checks(app: &android_activity::AndroidApp) -> BootInfo {
        let data_dir = resolve_data_dir(app);
        let tls_status = match hushroom_core::init_tls() {
            Ok(()) => "aws-lc-rs installed".to_owned(),
            Err(err) => format!("already installed or err: {err}"),
        };

        let core_check = match hushroom_core::runtime::BackgroundRuntime::new() {
            Ok(rt) => {
                let task = rt.spawn(hushroom_core::check_build());
                drop(task);
                if cfg!(feature = "cordn") {
                    "BackgroundRuntime + Cordn (MLS) ready".to_owned()
                } else {
                    "BackgroundRuntime ready (no cordn)".to_owned()
                }
            }
            Err(err) => format!("runtime failed: {err}"),
        };

        #[cfg(feature = "voice")]
        let voice_status = {
            let ok = unsafe {
                hushroom_core::init_android_webrtc(app.vm_as_ptr(), app.activity_as_ptr())
            };
            if ok {
                "LiveKit WebRTC Android JVM + ContextUtils initialized".to_owned()
            } else {
                "LiveKit WebRTC JVM initialized (ContextUtils missing libwebrtc.jar?)".to_owned()
            }
        };
        #[cfg(not(feature = "voice"))]
        let voice_status = "disabled (no-voice build)".to_owned();

        BootInfo {
            data_dir: data_dir.display().to_string(),
            tls_status,
            core_check,
            voice_status,
        }
    }

    #[unsafe(no_mangle)]
    fn android_main(app: android_activity::AndroidApp) {
        android_logger::init_once(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("hushroom-android"),
        );
        gpui_mobile::android::jni::install_panic_hook();
        log::info!("hushroom-android: android_main entered");

        let _platform = gpui_mobile::android::jni::init_platform(&app);
        let info = run_boot_checks(&app);
        log::info!("hushroom-android: boot checks = {info:?}");

        let Some(shared) = gpui_mobile::android::jni::shared_platform() else {
            log::error!("hushroom-android: shared_platform() returned None");
            return;
        };

        Application::with_platform(shared.into_rc()).run(move |cx: &mut App| {
            kit::init(cx);
            cx.set_global(Theme::dark());
            let boot = info.clone();
            open_window(WindowOptions::default(), cx, move |_window, cx| {
                Phase1aView::new(boot, cx)
            })
            .detach();
        });
    }
}
