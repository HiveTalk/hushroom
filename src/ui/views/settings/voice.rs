//! Settings -> Voice & Video: working hardware device pickers using `kit::ui::Select`
//! backed by `store::device_rows` (Microphone, Speaker, Camera), live `InputMeter`
//! `Progress` tester, Push-to-Talk vs Voice Activity, sensitivity slider, and Noise Suppression.

use kit::icons::Lucide;
use kit::primitives::{ControlSize, Sizable};
use kit::ui::{
    Alert, Badge, Button, ButtonSize, ButtonVariant, Card, CardDensity, Progress, SegmentItem,
    SegmentedControl, Select, Slider, TabsList,
};
use gpui::{rems, App, Entity, FontWeight, div, img, prelude::*, px};
use hushroom_core::{
    application::Action,
    noise::{Strength, Suppressor},
    push_to_talk,
    voice::{self, Resolution, StreamCodec},
};

use crate::ui::{
    layout_prefs::InputMode,
    store::{HushroomStore, device_rows},
    theme::HushroomPalette,
    views::settings::{labeled_field, toggle_row},
};

pub fn render(store: &Entity<HushroomStore>, cx: &App) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let s = store.read(cx);

    let v = &s.app.state.voice;
    let mic_opts = device_rows(&s.devices.microphones, v.microphone.as_deref());
    let spk_opts = device_rows(&s.devices.speakers, v.speaker.as_deref());
    let cam_opts = device_rows(&s.devices.cameras, v.camera.as_deref());
    let testing_camera = s.testing_camera;
    let camera_preview_frame = s
        .camera_preview_feed
        .as_ref()
        .and_then(|f| s.images.get_feed_frame("settings-camera-preview", f, 480, 270));

    let mic_idx = v
        .microphone
        .as_deref()
        .and_then(|id| mic_opts.iter().position(|o| o.id == id))
        .or(Some(0));
    let spk_idx = v
        .speaker
        .as_deref()
        .and_then(|id| spk_opts.iter().position(|o| o.id == id))
        .or(Some(0));
    let cam_idx = v
        .camera
        .as_deref()
        .and_then(|id| cam_opts.iter().position(|o| o.id == id))
        .or(Some(0));

    let mic_ids: Vec<String> = mic_opts.iter().map(|o| o.id.clone()).collect();
    let spk_ids: Vec<String> = spk_opts.iter().map(|o| o.id.clone()).collect();
    let cam_ids: Vec<String> = cam_opts.iter().map(|o| o.id.clone()).collect();

    let st_mic = store.clone();
    let st_spk = store.clone();
    let st_cam = store.clone();
    let st_cam_test = store.clone();
    let st_refresh = store.clone();

    let mut mic_sel = Select::new("voice-mic-select", "Select Microphone").selected(mic_idx);
    for o in &mic_opts {
        mic_sel = mic_sel.option(o.id.clone(), o.label.clone());
    }
    mic_sel = mic_sel.on_select(move |idx, _, cx| {
        if let Some(id) = mic_ids.get(idx).cloned() {
            st_mic.update(cx, |st, cx| {
                st.dispatch(Action::Voice(voice::Command::Microphone(id)), cx);
            });
        }
    });

    let mut spk_sel = Select::new("voice-spk-select", "Select Speaker").selected(spk_idx);
    for o in &spk_opts {
        spk_sel = spk_sel.option(o.id.clone(), o.label.clone());
    }
    spk_sel = spk_sel.on_select(move |idx, _, cx| {
        if let Some(id) = spk_ids.get(idx).cloned() {
            st_spk.update(cx, |st, cx| {
                st.dispatch(Action::Voice(voice::Command::Speaker(id)), cx);
            });
        }
    });

    let mut cam_sel = Select::new("voice-cam-select", "Select Camera").selected(cam_idx);
    for o in &cam_opts {
        cam_sel = cam_sel.option(o.id.clone(), o.label.clone());
    }
    cam_sel = cam_sel.on_select(move |idx, _, cx| {
        if let Some(id) = cam_ids.get(idx).cloned() {
            st_cam.update(cx, |st, cx| {
                st.dispatch(Action::Voice(voice::Command::Camera(id)), cx);
            });
        }
    });

    let mic_vol = f32::from(s.layout.mic_vol());
    let spk_vol = f32::from(s.layout.speaker_vol());
    let testing_mic = s.testing_mic;
    let meter_pct = (s.meter_level * 100.0).clamp(0.0, 100.0);
    let speaking = s.meter_speaking;
    let input_mode = s.layout.input_mode;
    let sens_db = s.layout.sensitivity() as f32;
    let ptt_label = s
        .layout
        .push_to_talk_key
        .as_ref()
        .map(|k| k.name())
        .unwrap_or_else(|| "Unset".to_owned());
    let recording_ptt = s.recording_ptt;
    let release_delay = s.layout.release_delay() as f32;
    let suppressor = s.layout.noise_suppression;
    let strength = s.layout.noise_strength;
    let echo = s.layout.reduce_room_echo;
    let level_voice = s.layout.level_voice.unwrap_or(true);
    let win_fx = s.layout.windows_microphone_effects;
    let unmute_join = s.layout.unmute_on_join.unwrap_or(true);
    let deafen_join = s.layout.deafen_on_join;
    let share_res = s.layout.effective_share_resolution();
    let share_fps = s.layout.effective_share_fps();
    let share_hq = s.layout.effective_share_high_quality();
    let share_mbps = s.layout.effective_share_bitrate_mbps();
    let share_codec = s.layout.effective_share_codec();
    let share_cursor = s.layout.effective_share_include_cursor();
    let share_local_mirror = s.layout.effective_share_local_mirror();

    let st_mv = store.clone();
    let st_sv = store.clone();
    let st_test = store.clone();
    let st_mode = store.clone();
    let st_sens = store.clone();
    let st_ptt_rec = store.clone();
    let st_ptt_clr = store.clone();
    let st_rel = store.clone();
    let st_sup = store.clone();
    let st_str = store.clone();
    let st_echo = store.clone();
    let st_lvl = store.clone();
    let st_wfx = store.clone();
    let st_umj = store.clone();
    let st_dfj = store.clone();
    let st_sres = store.clone();
    let st_sfps = store.clone();
    let st_scod = store.clone();
    let st_sbit = store.clone();
    let st_shq = store.clone();
    let st_scur = store.clone();
    let st_smir = store.clone();

    let share_res_idx = match share_res {
        Resolution::P720 => 0,
        Resolution::P1080 => 1,
        Resolution::Source => 2,
    };
    let share_fps_idx = match share_fps {
        15 => 0,
        30 => 1,
        _ => 2,
    };
    let share_codec_idx = match share_codec {
        StreamCodec::Vp8 => 0,
        StreamCodec::H264 => 1,
        StreamCodec::Vp9 => 2,
    };

    let sup_idx = match suppressor {
        Suppressor::DeepFilterNet => 0,
        Suppressor::RNNoise => 1,
        Suppressor::Off => 2,
    };
    let str_idx = match strength {
        Strength::Full => 0,
        Strength::Medium => 1,
        Strength::Light => 2,
    };

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_4()
        .when_some(s.devices.note.clone(), |d, note| {
            d.child(Alert::default_variant().title("Hardware Status").description(note))
        })
        // Devices & Volumes
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Audio & Video Devices")
                .description(format!(
                    "Detected: {} mic(s), {} speaker(s), {} camera(s)",
                    s.devices.microphones.len(),
                    s.devices.speakers.len(),
                    s.devices.cameras.len()
                ))
                .header_action(
                    Button::new("voice-refresh-devs", "Refresh Devices")
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Secondary)
                        .icon(Lucide::RefreshCw)
                        .disabled(s.devices.loading)
                        .on_click(move |_, _, cx| {
                            st_refresh.update(cx, |st, cx| st.refresh_devices(cx));
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .grid()
                        .grid_cols(2)
                        .gap_3()
                        .child(labeled_field("Input Device (Microphone)", mic_sel, &p))
                        .child(labeled_field("Output Device (Speaker)", spk_sel, &p)),
                )
                .child(labeled_field("Camera Device", cam_sel, &p))
                .child(
                    div()
                        .w_full()
                        .grid()
                        .grid_cols(2)
                        .gap_4()
                        .pt_2()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .text_xs()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(p.secondary)
                                                .child("Input Volume"),
                                        )
                                        .child(
                                            div().text_color(p.muted).child(format!("{mic_vol:.0}%")),
                                        ),
                                )
                                .child(
                                    Slider::new("voice-mic-vol", mic_vol)
                                        .min(0.0)
                                        .max(200.0)
                                        .step(1.0)
                                        .on_change(move |val, _, cx| {
                                            st_mv.update(cx, |st, cx| {
                                                st.layout.microphone_volume = Some(val.round() as u8);
                                                st.layout.apply_audio();
                                                st.schedule_save_layout(cx);
                                                cx.notify();
                                            });
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .text_xs()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(p.secondary)
                                                .child("Output Volume"),
                                        )
                                        .child(
                                            div().text_color(p.muted).child(format!("{spk_vol:.0}%")),
                                        ),
                                )
                                .child(
                                    Slider::new("voice-spk-vol", spk_vol)
                                        .min(0.0)
                                        .max(200.0)
                                        .step(1.0)
                                        .on_change(move |val, _, cx| {
                                            st_sv.update(cx, |st, cx| {
                                                st.layout.speaker_volume = Some(val.round() as u8);
                                                st.layout.apply_audio();
                                                st.schedule_save_layout(cx);
                                                cx.notify();
                                            });
                                        }),
                                ),
                        ),
                ),
        )
        // Live Mic Test
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Microphone Test")
                .description("Verify your input sensitivity threshold with a real-time dB meter.")
                .header_action(
                    Button::new(
                        "voice-mic-test-btn",
                        if testing_mic {
                            "Stop Testing"
                        } else {
                            "Let's Check"
                        },
                    )
                    .size(ButtonSize::Sm)
                    .variant(if testing_mic {
                        ButtonVariant::Destructive
                    } else {
                        ButtonVariant::Default
                    })
                    .icon(Lucide::Mic)
                    .on_click(move |_, _, cx| {
                        st_test.update(cx, |st, cx| st.toggle_mic_test(cx));
                    }),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            Progress::new(meter_pct)
                                .id("voice-mic-meter-bar")
                                .height(px(10.0))
                                .color(if speaking { p.live } else { p.accent }),
                        )
                        .when(testing_mic, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(if speaking { p.live } else { p.muted })
                                    .child(if speaking {
                                        "Voice activity detected"
                                    } else {
                                        "Listening... speak into your microphone"
                                    }),
                            )
                        }),
                ),
        )
        // Live Camera Preview
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Live Camera Preview")
                .description("Test your selected webcam feed locally before joining a video call.")
                .header_action(
                    Button::new(
                        "voice-cam-test-btn",
                        if testing_camera {
                            "Stop Preview"
                        } else {
                            "Test Camera"
                        },
                    )
                    .size(ButtonSize::Sm)
                    .variant(if testing_camera {
                        ButtonVariant::Destructive
                    } else {
                        ButtonVariant::Default
                    })
                    .icon(if testing_camera {
                        Lucide::VideoOff
                    } else {
                        Lucide::Video
                    })
                    .on_click(move |_, _, cx| {
                        st_cam_test.update(cx, |st, cx| st.toggle_camera_test(cx));
                    }),
                )
                .child(
                    div()
                        .w_full()
                        .max_w(px(360.0))
                        .h(px(202.0))
                        .rounded(p.scaled_radius(rems(0.5)))
                        .overflow_hidden()
                        .bg(p.sunken)
                        .border_1()
                        .border_color(if testing_camera { p.live } else { p.line })
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(match camera_preview_frame {
                            Some(ri) => img(ri)
                                .size_full()
                                .object_fit(gpui::ObjectFit::Contain)
                                .into_any_element(),
                            None => div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    kit::icons::Icon::new(Lucide::VideoOff)
                                        .size(px(24.0))
                                        .color(p.muted),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.muted)
                                        .child(if testing_camera {
                                            "Starting camera capture..."
                                        } else {
                                            "Camera preview off"
                                        }),
                                )
                                .into_any_element(),
                        }),
                ),
        )
        // Screen Sharing & Stream Quality
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Screen Sharing & Stream Quality")
                .description("Defaults to full source resolution and 60 FPS with 4:4:4 crisp local preview.")
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.secondary)
                                        .child("Default Stream Resolution"),
                                )
                                .child(
                                    SegmentedControl::new("settings-share-res-seg")
                                        .with_control_size(ControlSize::Sm)
                                        .full_width(true)
                                        .selected(share_res_idx)
                                        .item(SegmentItem::new("ss-res-720", "720p"))
                                        .item(SegmentItem::new("ss-res-1080", "1080p"))
                                        .item(SegmentItem::new("ss-res-src", "Source (Max)"))
                                        .on_select(move |idx, _, cx| {
                                            st_sres.update(cx, |st, cx| {
                                                let next = match idx {
                                                    0 => Resolution::P720,
                                                    1 => Resolution::P1080,
                                                    _ => Resolution::Source,
                                                };
                                                st.share_resolution = next;
                                                st.layout.share_resolution = Some(next);
                                                st.schedule_save_layout(cx);
                                                cx.notify();
                                            });
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.secondary)
                                        .child("Default Frame Rate"),
                                )
                                .child(
                                    SegmentedControl::new("settings-share-fps-seg")
                                        .with_control_size(ControlSize::Sm)
                                        .full_width(true)
                                        .selected(share_fps_idx)
                                        .item(SegmentItem::new("ss-fps-15", "15 FPS"))
                                        .item(SegmentItem::new("ss-fps-30", "30 FPS"))
                                        .item(SegmentItem::new("ss-fps-60", "60 FPS (Max)"))
                                        .on_select(move |idx, _, cx| {
                                            st_sfps.update(cx, |st, cx| {
                                                let next = match idx {
                                                    0 => 15,
                                                    1 => 30,
                                                    _ => 60,
                                                };
                                                st.share_fps = next;
                                                st.layout.share_fps = Some(next);
                                                st.schedule_save_layout(cx);
                                                cx.notify();
                                            });
                                        }),
                                ),
                        )
                        .child(labeled_field(
                            "Video Codec",
                            Select::new("settings-share-codec-sel", "Codec")
                                .option("vp8", "VP8 (Universal)")
                                .option("h264", "H.264 (Low CPU)")
                                .option("vp9", "VP9 (Sharpest Text)")
                                .selected(Some(share_codec_idx))
                                .on_select(move |idx, _, cx| {
                                    st_scod.update(cx, |st, cx| {
                                        let next = match idx {
                                            1 => StreamCodec::H264,
                                            2 => StreamCodec::Vp9,
                                            _ => StreamCodec::Vp8,
                                        };
                                        st.layout.share_codec = Some(next);
                                        st.schedule_save_layout(cx);
                                        cx.notify();
                                    });
                                }),
                            &p,
                        ))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .text_xs()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(p.secondary)
                                                .child("Maximum Stream Bitrate"),
                                        )
                                        .child(
                                            div()
                                                .text_color(p.muted)
                                                .child(format!("{share_mbps} Mbps")),
                                        ),
                                )
                                .child(
                                    Slider::new("settings-share-bitrate", share_mbps as f32)
                                        .min(2.0)
                                        .max(25.0)
                                        .step(1.0)
                                        .on_change(move |val, _, cx| {
                                            st_sbit.update(cx, |st, cx| {
                                                st.layout.share_max_bitrate_mbps =
                                                    Some((val.round() as u32).clamp(2, 25));
                                                st.schedule_save_layout(cx);
                                                cx.notify();
                                            });
                                        }),
                                ),
                        )
                        .child(toggle_row(
                            "settings-share-hq-sw",
                            "High Detail & Sharp Text Mode",
                            "Dedicate the full encoder budget to your native resolution instead of simulcast downscaling.",
                            share_hq,
                            &p,
                            move |checked, _, cx| {
                                st_shq.update(cx, |st, cx| {
                                    st.layout.share_high_quality = Some(checked);
                                    st.schedule_save_layout(cx);
                                    cx.notify();
                                });
                            },
                        ))
                        .child(toggle_row(
                            "settings-share-cursor-sw",
                            "Capture Mouse Cursor",
                            "Include your mouse pointer inside screen and window streams.",
                            share_cursor,
                            &p,
                            move |checked, _, cx| {
                                st_scur.update(cx, |st, cx| {
                                    st.layout.share_include_cursor = Some(checked);
                                    st.schedule_save_layout(cx);
                                    cx.notify();
                                });
                            },
                        ))
                        .child(toggle_row(
                            "settings-share-mirror-sw",
                            "Show Local Screen Preview",
                            "Display a crisp 4:4:4 box-filtered local preview tile on the call stage while sharing.",
                            share_local_mirror,
                            &p,
                            move |checked, _, cx| {
                                st_smir.update(cx, |st, cx| {
                                    st.layout.share_local_mirror = Some(checked);
                                    st.schedule_save_layout(cx);
                                    cx.notify();
                                });
                            },
                        )),
                ),
        )
        // Input Mode & Sensitivity
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Input Mode")
                .child(
                    TabsList::new("voice-input-mode-tabs")
                        .tab(
                            "vim-vad",
                            "Voice Activity",
                            input_mode == InputMode::VoiceActivity,
                        )
                        .tab(
                            "vim-ptt",
                            "Push to Talk",
                            input_mode == InputMode::PushToTalk,
                        )
                        .on_change(move |idx, _, cx| {
                            st_mode.update(cx, |st, cx| {
                                st.layout.input_mode = if idx == 1 {
                                    InputMode::PushToTalk
                                } else {
                                    InputMode::VoiceActivity
                                };
                                st.layout.apply_audio();
                                st.restart_keybinds_watcher();
                                st.schedule_save_layout(cx);
                                cx.notify();
                            });
                        }),
                )
                .when(input_mode == InputMode::VoiceActivity, |c| {
                    c.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .pt_2()
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .text_xs()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.secondary)
                                            .child("Input Sensitivity Threshold"),
                                    )
                                    .child(
                                        div().text_color(p.muted).child(format!("{sens_db:.0} dB")),
                                    ),
                            )
                            .child(
                                Slider::new("voice-sens-slider", sens_db)
                                    .min(-80.0)
                                    .max(0.0)
                                    .step(1.0)
                                    .on_change(move |val, _, cx| {
                                        st_sens.update(cx, |st, cx| {
                                            st.layout.input_sensitivity = Some(val.round() as i32);
                                            st.layout.apply_audio();
                                            st.schedule_save_layout(cx);
                                            cx.notify();
                                        });
                                    }),
                            ),
                    )
                })
                .when(input_mode == InputMode::PushToTalk, |c| {
                    c.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .pt_2()
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.secondary)
                                                    .child("Shortcut Key:"),
                                            )
                                            .child(Badge::mono(if recording_ptt {
                                                "Press keys...".to_owned()
                                            } else {
                                                ptt_label
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                Button::new(
                                                    "ptt-rec-btn",
                                                    if recording_ptt {
                                                        "Listening..."
                                                    } else {
                                                        "Record Keybind"
                                                    },
                                                )
                                                .size(ButtonSize::Xs)
                                                .variant(if recording_ptt {
                                                    ButtonVariant::Default
                                                } else {
                                                    ButtonVariant::Secondary
                                                })
                                                .on_click(move |_, _, cx| {
                                                    st_ptt_rec.update(cx, |st, cx| {
                                                        st.recording_ptt = !st.recording_ptt;
                                                        st.recording_keybind_id = None;
                                                        st.recording_in_app_key = None;
                                                        st.key_recorder = Default::default();
                                                        cx.notify();
                                                    });
                                                }),
                                            )
                                            .child(
                                                Button::new("ptt-clr-btn", "Clear")
                                                    .size(ButtonSize::Xs)
                                                    .variant(ButtonVariant::Ghost)
                                                    .on_click(move |_, _, cx| {
                                                        st_ptt_clr.update(cx, |st, cx| {
                                                            st.layout.push_to_talk_key = None;
                                                            st.restart_keybinds_watcher();
                                                            st.schedule_save_layout(cx);
                                                            cx.notify();
                                                        });
                                                    }),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .flex()
                                            .justify_between()
                                            .text_xs()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.secondary)
                                                    .child("Push to Talk Release Delay"),
                                            )
                                            .child(
                                                div()
                                                    .text_color(p.muted)
                                                    .child(format!("{release_delay:.0} ms")),
                                            ),
                                    )
                                    .child(
                                        Slider::new("voice-ptt-delay", release_delay)
                                            .min(0.0)
                                            .max(push_to_talk::MOST_RELEASE_DELAY as f32)
                                            .step(20.0)
                                            .on_change(move |val, _, cx| {
                                                st_rel.update(cx, |st, cx| {
                                                    st.layout.push_to_talk_release_delay =
                                                        Some(val.round() as u32);
                                                    st.layout.apply_audio();
                                                    st.schedule_save_layout(cx);
                                                    cx.notify();
                                                });
                                            }),
                                    ),
                            ),
                    )
                }),
        )
        // Voice Processing & Join defaults
        .child(
            Card::new()
                .density(CardDensity::Compact)
                .title("Voice Processing & Call Behavior")
                .child(
                    div()
                        .w_full()
                        .grid()
                        .grid_cols(2)
                        .gap_3()
                        .child(labeled_field(
                            "Noise Suppression",
                            Select::new("voice-sup-sel", "Suppressor")
                                .option("df", "DeepFilterNet 3 (AI)")
                                .option("rn", "RNNoise")
                                .option("off", "Off")
                                .selected(Some(sup_idx))
                                .on_select(move |idx, _, cx| {
                                    st_sup.update(cx, |st, cx| {
                                        st.layout.noise_suppression = match idx {
                                            0 => Suppressor::DeepFilterNet,
                                            1 => Suppressor::RNNoise,
                                            _ => Suppressor::Off,
                                        };
                                        st.layout.apply_audio();
                                        st.schedule_save_layout(cx);
                                        cx.notify();
                                    });
                                }),
                            &p,
                        ))
                        .child(labeled_field(
                            "Suppression Strength",
                            Select::new("voice-str-sel", "Strength")
                                .option("full", "Full")
                                .option("med", "Medium")
                                .option("light", "Light")
                                .selected(Some(str_idx))
                                .on_select(move |idx, _, cx| {
                                    st_str.update(cx, |st, cx| {
                                        st.layout.noise_strength = match idx {
                                            0 => Strength::Full,
                                            1 => Strength::Medium,
                                            _ => Strength::Light,
                                        };
                                        st.layout.apply_audio();
                                        st.schedule_save_layout(cx);
                                        cx.notify();
                                    });
                                }),
                            &p,
                        )),
                )
                .child(toggle_row(
                    "voice-echo-sw",
                    "Echo Cancellation / Dereverb",
                    "Reduce room echo captured by speakers.",
                    echo,
                    &p,
                    move |checked, _, cx| {
                        st_echo.update(cx, |st, cx| {
                            st.layout.reduce_room_echo = checked;
                            st.layout.apply_audio();
                            st.schedule_save_layout(cx);
                            cx.notify();
                        });
                    },
                ))
                .child(toggle_row(
                    "voice-agc-sw",
                    "Automatic Gain Control",
                    "Level quiet or loud microphone peaks automatically.",
                    level_voice,
                    &p,
                    move |checked, _, cx| {
                        st_lvl.update(cx, |st, cx| {
                            st.layout.level_voice = Some(checked);
                            st.layout.apply_audio();
                            st.schedule_save_layout(cx);
                            cx.notify();
                        });
                    },
                ))
                .child(toggle_row(
                    "voice-winfx-sw",
                    "System Microphone Audio Effects",
                    "Allow OS enhancements when capturing on Windows.",
                    win_fx,
                    &p,
                    move |checked, _, cx| {
                        st_wfx.update(cx, |st, cx| {
                            st.layout.windows_microphone_effects = checked;
                            st.layout.apply_audio();
                            st.schedule_save_layout(cx);
                            cx.notify();
                        });
                    },
                ))
                .child(toggle_row(
                    "voice-unmute-join",
                    "Unmute Automatically on Join",
                    "Enable your microphone immediately when connecting to voice calls.",
                    unmute_join,
                    &p,
                    move |checked, _, cx| {
                        st_umj.update(cx, |st, cx| {
                            st.layout.unmute_on_join = Some(checked);
                            st.schedule_save_layout(cx);
                            cx.notify();
                        });
                    },
                ))
                .child(toggle_row(
                    "voice-deafen-join",
                    "Deafen on Join",
                    "Start calls deafened until manually un-deafened.",
                    deafen_join,
                    &p,
                    move |checked, _, cx| {
                        st_dfj.update(cx, |st, cx| {
                            st.layout.deafen_on_join = checked;
                            st.schedule_save_layout(cx);
                            cx.notify();
                        });
                    },
                )),
        )
        .into_any_element()
}
