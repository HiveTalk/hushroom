//! Interactive LiveKit E2EE Voice & Video Call Stage (`ParticipantGrid`, spotlighting,
//! native screen/window `ShareMenu`, E2EE privacy `CallLinkCard`, per-user `Volume` sliders,
//! floating `StreamPip`, fullscreen stage portal, and `IncomingCall` overlay).

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use kit::base::StateStyle;
use kit::core::{ActiveTheme, motion};
use kit::icons::{Icon, Lucide};
use kit::primitives::{Align, ControlSize, DragAxis, PointerDrag, Side, Sizable};
use kit::scroll::SmoothScrollViewport;
use kit::ui::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, ContextMenu, DropdownMenu,
    DropdownMenuItem, Popover, Pressable, SegmentItem, SegmentedControl, Slider, Switch, Text,
};
use gpui::{rems, 
    App, AvailableSpace, Bounds, ContentMask, Context, Entity, FontWeight, Hsla, MouseButton,
    Render, RenderImage, Role, SharedString, Window, canvas, div, fill, hsla, linear_color_stop,
    linear_gradient, point, prelude::*, px, relative, size, svg,
};
use hushroom_core::{
    application::Action,
    chat::ChatRoom,
    voice::{self, CameraPhase, Phase, Quality, Resolution},
    volume,
};

use crate::ui::{
    store::{CallPopoverAnchor, SettingsSection, HushroomStore},
    theme::HushroomPalette,
    views::common::{attach_tooltip, copy_with_toast, render_avatar},
};

/// Computes responsive grid columns for a tile count matching Hushroom's stage geometry.
pub fn grid_columns(tile_count: usize) -> usize {
    match tile_count {
        0 | 1 => 1,
        2..=4 => 2,
        _ => 3,
    }
}

/// Splits a 30-digit privacy code string into 5-digit monospace blocks for display.
pub fn format_privacy_code_groups(code: &str) -> Vec<String> {
    let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return Vec::new();
    }
    digits
        .as_bytes()
        .chunks(5)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect()
}

/// Computes the largest `(width, height)` fitting `(media_w, media_h)` inside
/// `(avail_w, avail_h)` while preserving exact media aspect ratio.
pub fn compute_contained_rect(
    avail_w: f32,
    avail_h: f32,
    media_w: f32,
    media_h: f32,
) -> (f32, f32) {
    if avail_w <= 0.0 || avail_h <= 0.0 {
        return (0.0, 0.0);
    }
    let ar = if media_w > 0.0 && media_h > 0.0 {
        (media_w / media_h).clamp(0.05, 20.0)
    } else {
        16.0 / 9.0
    };
    if avail_w / avail_h > ar {
        (avail_h * ar, avail_h)
    } else {
        (avail_w, avail_w / ar)
    }
}

/// Deterministic surface color for non-video participant cards (matching Discord/Hushroom tiles).
pub fn participant_tile_color(seed: &str, is_dark: bool) -> Hsla {
    const DARK_PALETTE: [(f32, f32, f32); 8] = [
        (46.0 / 360.0, 0.24, 0.28),
        (205.0 / 360.0, 0.28, 0.40),
        (246.0 / 360.0, 0.72, 0.62),
        (34.0 / 360.0, 0.12, 0.48),
        (278.0 / 360.0, 0.19, 0.22),
        (150.0 / 360.0, 0.20, 0.30),
        (338.0 / 360.0, 0.17, 0.35),
        (214.0 / 360.0, 0.11, 0.36),
    ];
    const LIGHT_PALETTE: [(f32, f32, f32); 8] = [
        (46.0 / 360.0, 0.26, 0.84),
        (205.0 / 360.0, 0.36, 0.82),
        (246.0 / 360.0, 0.56, 0.86),
        (34.0 / 360.0, 0.20, 0.84),
        (278.0 / 360.0, 0.22, 0.85),
        (150.0 / 360.0, 0.26, 0.83),
        (338.0 / 360.0, 0.24, 0.85),
        (214.0 / 360.0, 0.18, 0.86),
    ];
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in seed.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let idx = (hash as usize) % DARK_PALETTE.len();
    let (h, s, l) = if is_dark {
        DARK_PALETTE[idx]
    } else {
        LIGHT_PALETTE[idx]
    };
    hsla(h, s, l, 1.0)
}

/// Paints a live video frame inside its parent bounds without injecting Taffy `aspect_ratio`
/// constraints that could overflow vertically in wide containers.
fn render_video_canvas(ri: Arc<RenderImage>, fit: gpui::ObjectFit) -> gpui::AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
                return;
            }
            let img_bounds = fit.get_bounds(bounds, ri.size(0));
            let _ = window.paint_image(
                bounds,
                img_bounds,
                gpui::Corners::default(),
                ri.clone(),
                0,
                false,
            );
        },
    )
    .size_full()
    .into_any_element()
}

/// Underdamped 2D corner-snapping spring integrator for floating PiP reactive bounce.
pub fn step_pip_spring(
    mut pos: (f32, f32),
    mut vel: (f32, f32),
    target: (f32, f32),
    dt: f32,
) -> ((f32, f32), (f32, f32), bool) {
    let dt = dt.clamp(0.001, 0.032);
    let stiffness = 280.0_f32;
    let damping = 19.0_f32;
    let substeps = if dt > 0.016 { 2 } else { 1 };
    let h = dt / substeps as f32;
    for _ in 0..substeps {
        let ax = stiffness * (target.0 - pos.0) - damping * vel.0;
        let ay = stiffness * (target.1 - pos.1) - damping * vel.1;
        vel.0 += ax * h;
        vel.1 += ay * h;
        pos.0 += vel.0 * h;
        pos.1 += vel.1 * h;
    }
    let dx = target.0 - pos.0;
    let dy = target.1 - pos.1;
    let dist_sq = dx * dx + dy * dy;
    let speed_sq = vel.0 * vel.0 + vel.1 * vel.1;
    if dist_sq < 0.15 && speed_sq < 4.0 {
        (target, (0.0, 0.0), false)
    } else {
        (pos, vel, true)
    }
}

/// Positioned geometry for a focused stage stream and its sliding member strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FocusedStageLayout {
    pub video_x: f32,
    pub video_y: f32,
    pub video_w: f32,
    pub video_h: f32,
    pub strip_y: f32,
    pub strip_clip_h: f32,
    pub strip_inner_offset_y: f32,
}

/// Computes focused stream + sliding member strip geometry:
/// - Maximizes stream size to full `stage_w x stage_h` when members are hidden (`strip_progress == 0`).
/// - Anchors `video_y` identically across all `strip_progress` values (0.0px upward "lift").
/// - Deducts at most the height actually consumed by member tiles (`consumed_h`), and 0px when
///   existing bottom letterbox space already accommodates the strip.
pub fn compute_focused_stage_layout(
    stage_w: f32,
    stage_h: f32,
    media_w: f32,
    media_h: f32,
    strip_full_h: f32,
    strip_progress: f32,
) -> FocusedStageLayout {
    let stage_w = stage_w.max(1.0);
    let stage_h = stage_h.max(1.0);
    let t = strip_progress.clamp(0.0, 1.0);
    let max_strip = strip_full_h.max(0.0).min((stage_h - 80.0).max(0.0));
    let consumed_h = max_strip * t;

    if media_w <= 0.0 || media_h <= 0.0 {
        let video_h = (stage_h - consumed_h).max(1.0);
        return FocusedStageLayout {
            video_x: 0.0,
            video_y: 0.0,
            video_w: stage_w,
            video_h,
            strip_y: video_h,
            strip_clip_h: consumed_h,
            strip_inner_offset_y: -max_strip * (1.0 - t),
        };
    }

    let (_base_w, base_h) = compute_contained_rect(stage_w, stage_h, media_w, media_h);
    let video_y = ((stage_h - base_h) * 0.5).max(0.0);
    let avail_video_h = (stage_h - video_y - consumed_h).max(1.0);
    let (video_w, video_h) = compute_contained_rect(stage_w, avail_video_h, media_w, media_h);
    let video_x = ((stage_w - video_w) * 0.5).max(0.0);
    let strip_y = video_y + video_h;

    FocusedStageLayout {
        video_x,
        video_y,
        video_w,
        video_h,
        strip_y,
        strip_clip_h: consumed_h,
        strip_inner_offset_y: -max_strip * (1.0 - t),
    }
}

#[derive(Clone)]
struct StageTileData {
    key: String,
    person_id: String,
    participant_id: String,
    streamer_name: String,
    title: String,
    local: bool,
    speaking: bool,
    muted: bool,
    deafened: bool,
    is_screen: bool,
    streaming: bool,
    watching: bool,
    video_disabled_locally: bool,
    has_video: bool,
    problem: Option<String>,
    avatar_img: Option<Arc<RenderImage>>,
    video_frame: Option<Arc<RenderImage>>,
}

fn collect_stage_tiles(
    store: &Entity<HushroomStore>,
    voice_state: &voice::State,
    focused_key: Option<&str>,
    in_fullscreen: bool,
    is_pip: bool,
    cx: &App,
) -> Vec<StageTileData> {
    let s = store.read(cx);
    let show_local_mirror = s.layout.effective_share_local_mirror();
    let total_tiles: usize = voice_state
        .participants
        .iter()
        .map(|part| {
            let has_screen = part.streaming
                || part.stream_video.is_some()
                || (part.local && voice_state.local_stream_feed.is_some());
            1 + usize::from(has_screen)
        })
        .sum();
    let mut out = Vec::with_capacity(total_tiles);

    for part in &voice_state.participants {
        let display_name = if !part.user.trim().is_empty() {
            part.user.clone()
        } else {
            part.person.clone()
        };
        let peer_video_disabled =
            !part.local && s.disabled_video_peers.contains(&part.person);
        let avatar_url = part.avatar.clone().or_else(|| {
            s.app
                .state
                .person(&part.person)
                .or_else(|| s.app.state.person(&part.id))
                .and_then(|m| m.avatar)
        });
        let avatar_img = avatar_url
            .as_deref()
            .and_then(|u| s.images.get_or_queue(u, &s.app.state.pictures));

        let cam_key = format!("cam:{}", part.id);
        let (cam_w, cam_h) = if is_pip {
            (480, 270)
        } else if in_fullscreen || focused_key == Some(cam_key.as_str()) {
            (1280, 720)
        } else {
            (640, 360)
        };
        let cam_frame = if peer_video_disabled {
            None
        } else {
            part.video.as_ref().and_then(|feed| {
                let key = if part.local {
                    "local-camera".to_owned()
                } else {
                    format!("remote-video-{}", part.id)
                };
                s.images.get_feed_frame(&key, feed, cam_w, cam_h)
            })
        };

        out.push(StageTileData {
            key: cam_key,
            person_id: part.person.clone(),
            participant_id: part.id.clone(),
            streamer_name: display_name.clone(),
            title: if part.local {
                format!("{display_name} (You)")
            } else {
                display_name.clone()
            },
            local: part.local,
            speaking: part.speaking,
            muted: part.muted,
            deafened: part.deafened,
            is_screen: false,
            streaming: part.streaming,
            watching: false,
            video_disabled_locally: peer_video_disabled,
            has_video: cam_frame.is_some(),
            problem: part.problem.clone(),
            avatar_img: avatar_img.clone(),
            video_frame: cam_frame,
        });

        let screen_feed = if part.local {
            voice_state
                .local_stream_feed
                .as_ref()
                .or(part.stream_video.as_ref())
        } else {
            part.stream_video.as_ref()
        };
        if part.streaming || screen_feed.is_some() {
            let scr_key = format!("screen:{}", part.id);
            let (scr_w, scr_h) = if is_pip {
                (640, 360)
            } else if in_fullscreen {
                (2560, 1440)
            } else if focused_key == Some(scr_key.as_str()) || total_tiles <= 2 {
                (1920, 1080)
            } else {
                (1280, 720)
            };
            let is_watched_stream = !peer_video_disabled
                && !(part.local && !show_local_mirror)
                && s.stream_watch.watched.contains(&scr_key);
            let stream_frame = if is_watched_stream {
                screen_feed.and_then(|feed| {
                    let key = if part.local {
                        "local-screen".to_owned()
                    } else {
                        format!("remote-screen-{}", part.id)
                    };
                    s.images.get_feed_frame(&key, feed, scr_w, scr_h)
                })
            } else {
                None
            };
            out.push(StageTileData {
                key: scr_key,
                person_id: part.person.clone(),
                participant_id: part.id.clone(),
                streamer_name: display_name.clone(),
                title: if part.local {
                    "Your Screen".to_owned()
                } else {
                    format!("{display_name}'s Screen")
                },
                local: part.local,
                speaking: part.speaking,
                muted: false,
                deafened: false,
                is_screen: true,
                streaming: true,
                watching: is_watched_stream,
                video_disabled_locally: peer_video_disabled,
                has_video: is_watched_stream,
                problem: None,
                avatar_img,
                video_frame: stream_frame,
            });
        }
    }

    out
}

/// Renders the full-center Voice/Video Channel Stage (used for VOIP rooms and active un-collapsed calls),
/// with header title, live elapsed duration timer, participant filter chip, right-side Chat toggle,
/// video grid / focused view with animated member strip, and three-zone call controls bar.
pub fn render_full_call_stage_view(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let p = cx.global::<HushroomPalette>().clone();
    let theme = cx.theme().clone();
    let (
        room_opt,
        voice_state,
        focused_tile_key,
        call_chat_open,
        show_non_video,
        has_active_call_ann,
        pictures,
        chess_entity,
        chess_room_id,
        chess_open,
    ) = {
        let s = store.read(cx);
        let sel = s.app.state.selected_room().cloned();
        let active_ann = sel.as_ref().is_some_and(|r| {
            s.app
                .state
                .cordn
                .as_ref()
                .is_some_and(|snap| snap.active_calls.contains_key(&r.id))
        });
        (
            sel,
            s.app.state.voice.clone(),
            s.call_focused_tile.clone(),
            s.call_chat_open,
            s.layout.effective_show_non_video_participants(),
            active_ann,
            s.app.state.pictures.clone(),
            s.chess_activity.clone(),
            s.chess_room_id.clone(),
            s.chess_activity_open,
        )
    };

    let Some(room) = room_opt else {
        return div().flex_1().bg(p.stage).into_any_element();
    };

    let rid = room.id.clone();
    let in_call_here =
        voice_state.active() && voice_state.room.as_deref() == Some(rid.as_str());
    let has_chess_here = chess_room_id.as_deref() == Some(rid.as_str());
    let chess_open_here = chess_open && has_chess_here;
    let call_timer = store.read(cx).room_call_elapsed_text(&rid);
    let participant_count = if in_call_here {
        voice_state.participants.len().max(1)
    } else {
        room.people.len()
    };

    let st_unfocus = store.clone();
    let st_filter = store.clone();
    let st_sec = store.clone();
    let st_chat = store.clone();
    let st_min = store.clone();
    let st_chess_toggle = store.clone();
    let is_dark = p.stage.l < 0.5;

    let top_header = div()
        .id("full-call-stage-header")
        .w_full()
        .h(px(48.0))
        .px_3()
        .flex_shrink_0()
        .bg(p.stage)
        .border_b_1()
        .border_color(p.line)
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Icon::new(Lucide::Volume2)
                        .size(px(17.0))
                        .color(if in_call_here || call_timer.is_some() {
                            p.live
                        } else {
                            p.muted
                        }),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.text)
                        .truncate()
                        .child(room.name.clone()),
                )
                .when_some(call_timer, |d, timer_str| {
                    d.child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(p.scaled_radius(rems(0.25)))
                            .bg(p.live.opacity(0.14))
                            .flex_shrink_0()
                            .child(
                                Text::metric(timer_str)
                                    .text_size(px(12.0))
                                    .weight(FontWeight::SEMIBOLD)
                                    .color(p.live),
                            ),
                    )
                })
                .when(room.encrypted || voice_state.end_to_end, |d| {
                    d.child(attach_tooltip(
                        div()
                            .id("stage-hdr-e2ee-btn-wrap")
                            .child(
                                Pressable::new("stage-hdr-e2ee-btn")
                                    .role(Role::Button)
                                    .aria_label("End-to-End Encrypted (MLS)")
                                    .p_1()
                                    .rounded(p.scaled_radius(rems(0.25)))
                                    .on_click(move |_, _, cx| {
                                        st_sec.update(cx, |s, cx| s.open_security_modal(cx));
                                    })
                                    .child(Icon::new(Lucide::Shield).size(px(13.0)).color(p.live)),
                            ),
                        "stage-hdr-e2ee-tip",
                        "End-to-End Encrypted (MLS)",
                    ))
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1p5()
                .child(attach_tooltip(
                    div()
                        .id("stage-hdr-nonvideo-btn-wrap")
                        .child(
                            Pressable::new("stage-hdr-nonvideo-btn")
                                .role(Role::Button)
                                .aria_label(if show_non_video {
                                    "Hide Non-Video Participants"
                                } else {
                                    "Show All Participants"
                                })
                                .selected(!show_non_video)
                                .state_style(
                                    StateStyle::new().selected(|s| {
                                        s.bg(p.accent_soft).border_color(p.accent)
                                    }),
                                )
                                .px_2()
                                .py_1()
                                .rounded(p.scaled_radius(rems(0.375)))
                                .bg(if !show_non_video {
                                    p.accent_soft
                                } else {
                                    p.raised
                                })
                                .border_1()
                                .border_color(if !show_non_video { p.accent } else { p.line })
                                .flex()
                                .items_center()
                                .gap_1()
                                .on_click(move |_, _, cx| {
                                    st_filter.update(cx, |s, cx| {
                                        let next = !s.layout.effective_show_non_video_participants();
                                        s.layout.show_non_video_participants = Some(next);
                                        s.schedule_save_layout(cx);
                                        cx.notify();
                                    });
                                })
                                .child(
                                    Icon::new(if show_non_video {
                                        Lucide::Users
                                    } else {
                                        Lucide::EyeOff
                                    })
                                    .size(px(13.5))
                                    .color(if !show_non_video { p.accent } else { p.secondary }),
                                )
                                .child(
                                    Text::metric(participant_count.to_string())
                                        .text_size(px(12.0))
                                        .weight(FontWeight::SEMIBOLD)
                                        .color(if !show_non_video { p.accent } else { p.text }),
                                ),
                        ),
                    "stage-hdr-nonvideo-tip",
                    if show_non_video {
                        "Hide Non-Video Participants"
                    } else {
                        "Show All Participants"
                    },
                ))
                .when(has_chess_here, |d| {
                    let toggle_lbl = if !chess_open_here {
                        "Chess"
                    } else if in_call_here || room.voice {
                        "Video Stage"
                    } else {
                        "Back to Chat"
                    };
                    let toggle_icon = if !chess_open_here {
                        Lucide::Rocket
                    } else if in_call_here || room.voice {
                        Lucide::Video
                    } else {
                        Lucide::MessageSquare
                    };
                    d.child(
                        Button::new("stage-toggle-chess-btn", toggle_lbl)
                            .size(ButtonSize::Xs)
                            .variant(if chess_open_here {
                                ButtonVariant::Secondary
                            } else {
                                ButtonVariant::Ghost
                            })
                            .icon(toggle_icon)
                            .on_click(move |_, _, cx| {
                                st_chess_toggle.update(cx, |s, cx| {
                                    s.chess_activity_open = !s.chess_activity_open;
                                    cx.notify();
                                });
                            }),
                    )
                })
                .when(!chess_open_here && in_call_here && focused_tile_key.is_some(), |d| {
                    d.child(
                        Button::new("full-stage-grid-btn", "Grid")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Ghost)
                            .icon(Lucide::LayoutGrid)
                            .on_click(move |_, _, cx| {
                                st_unfocus.update(cx, |s, cx| {
                                    s.call_focused_tile = None;
                                    cx.notify();
                                });
                            }),
                    )
                })
                .when(!room.voice && in_call_here, |d| {
                    d.child(
                        Button::new("full-stage-min-btn", "Text View")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Ghost)
                            .icon(Lucide::ChevronUp)
                            .on_click(move |_, _, cx| {
                                st_min.update(cx, |s, cx| {
                                    s.call_stage_collapsed = true;
                                    cx.notify();
                                });
                            }),
                    )
                })
                .child(attach_tooltip(
                    div()
                        .id("stage-hdr-chat-btn")
                        .relative()
                        .w(px(if cfg!(any(target_os = "android", target_os = "ios")) { 44.0 } else { 30.0 }))
                        .h(px(if cfg!(any(target_os = "android", target_os = "ios")) { 44.0 } else { 30.0 }))
                        .rounded(p.scaled_radius(rems(0.375)))
                        .bg(if call_chat_open {
                            p.active
                        } else {
                            gpui::transparent_black()
                        })
                        .hover(move |st| st.bg(p.hover))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            st_chat.update(cx, |s, cx| {
                                s.call_chat_open = !s.call_chat_open;
                                cx.notify();
                            });
                        })
                        .child(
                            Icon::new(Lucide::MessageSquare)
                                .size(px(16.0))
                                .color(if call_chat_open { p.accent } else { p.text }),
                        )
                        .when(!call_chat_open && room.unread_badge(), |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .top(px(3.0))
                                    .right(px(3.0))
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .rounded_full()
                                    .bg(p.danger),
                            )
                        }),
                    "stage-hdr-chat-tip",
                    if call_chat_open {
                        "Hide Channel Chat"
                    } else {
                        "Open Chat"
                    },
                )),
        );

    let stage_body: gpui::AnyElement = if chess_open_here {
        let close_chess: Arc<dyn Fn(&mut Window, &mut App) + 'static> = Arc::new({
            let st_close = store.clone();
            move |_, cx| {
                st_close.update(cx, |s, cx| {
                    s.chess_activity_open = false;
                    cx.notify();
                });
            }
        });
        let chess_el = anthos_chess::render_chess_activity(&chess_entity, Some(close_chess), cx);
        div()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(theme.background)
            .flex()
            .flex_col()
            .when_some(
                in_call_here.then(|| voice_state.error.clone()).flatten(),
                |d, err| d.child(render_call_error_strip(err, &p)),
            )
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(chess_el),
            )
            .when(in_call_here, |d| {
                d.child(render_call_controls_bar(
                    store,
                    &rid,
                    &voice_state,
                    false,
                    &p,
                    cx,
                ))
            })
            .into_any_element()
    } else if in_call_here {
        let tiles = collect_stage_tiles(
            store,
            &voice_state,
            focused_tile_key.as_deref(),
            false,
            false,
            cx,
        );
        let grid_el = render_participant_grid(
            store,
            &tiles,
            focused_tile_key.as_deref(),
            false,
            window,
            &p,
            &theme,
            cx,
        );
        div()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(gpui::black())
            .flex()
            .flex_col()
            .when_some(voice_state.error.clone(), |d, err| {
                d.child(render_call_error_strip(err, &p))
            })
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .when(focused_tile_key.is_none(), |d| d.p_2p5())
                    .when(focused_tile_key.is_some(), |d| d.px_1().pt_1())
                    .flex()
                    .flex_col()
                    .child(grid_el),
            )
            .child(render_call_controls_bar(
                store,
                &rid,
                &voice_state,
                false,
                &p,
                cx,
            ))
            .into_any_element()
    } else {
        let st_jv = store.clone();
        let st_jvid = store.clone();
        let rid_v = rid.clone();
        let rid_vid = rid.clone();

        let lobby_tiles: Vec<gpui::AnyElement> = room
            .people
            .iter()
            .map(|vp| {
                let av = vp
                    .avatar
                    .as_deref()
                    .and_then(|u| store.read(cx).images.get_or_queue(u, &pictures));
                let card_bg = participant_tile_color(&vp.id, is_dark);
                div()
                    .relative()
                    .w(px(220.0))
                    .h(px(140.0))
                    .rounded(theme.control_radius(theme.radius_lg()))
                    .bg(card_bg)
                    .border_1()
                    .border_color(p.line)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(render_avatar(av, &vp.name, 56.0, None, None, card_bg, &p))
                    .child(
                        div()
                            .absolute()
                            .bottom_2()
                            .left_2()
                            .px_2()
                            .py_0p5()
                            .rounded(p.scaled_radius(rems(0.375)))
                            .bg(hsla(0.0, 0.0, 0.0, 0.58))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(gpui::white())
                            .child(vp.name.clone()),
                    )
                    .when(vp.streaming, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top_2()
                                .right_2()
                                .child(Badge::new("LIVE").variant(BadgeVariant::Destructive)),
                        )
                    })
                    .into_any_element()
            })
            .collect();

        let has_lobby_tiles = !lobby_tiles.is_empty();

        div()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .bg(p.stage)
            .p_6()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_5()
            .when(has_lobby_tiles, |d| {
                d.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .children(lobby_tiles),
                )
            })
            .when(!has_lobby_tiles, |d| {
                d.child(
                    div()
                        .w(px(72.0))
                        .h(px(72.0))
                        .rounded_full()
                        .bg(p.live.opacity(0.15))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(Lucide::Volume2).size(px(32.0)).color(p.live)),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .text_color(p.text)
                            .child(if has_active_call_ann || !room.people.is_empty() {
                                format!("{} · Call in Progress", room.name)
                            } else {
                                room.name.clone()
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child("End-to-end encrypted VOIP, camera & screen share via MLS"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        Button::new("lobby-join-voice-btn", "Join Voice")
                            .size(ButtonSize::Sm)
                            .variant(ButtonVariant::Default)
                            .icon(Lucide::Phone)
                            .on_click(move |_, _, cx| {
                                st_jv.update(cx, |s, cx| {
                                    s.dispatch(Action::RequestJoinVoice(rid_v.clone()), cx);
                                });
                            }),
                    )
                    .child(
                        Button::new("lobby-join-video-btn", "Join with Camera")
                            .size(ButtonSize::Sm)
                            .variant(ButtonVariant::Secondary)
                            .icon(Lucide::Video)
                            .on_click(move |_, _, cx| {
                                st_jvid.update(cx, |s, cx| {
                                    s.dispatch(Action::StartVideoCall(rid_vid.clone()), cx);
                                });
                            }),
                    ),
            )
            .into_any_element()
    };

    div()
        .id("full-call-stage-view")
        .flex_1()
        .h_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(p.stage)
        .flex()
        .flex_col()
        .child(top_header)
        .child(stage_body)
        .into_any_element()
}

/// Renders either the unjoined call invite banner or the interactive active call stage
/// above the selected room's chat timeline.
#[allow(clippy::too_many_arguments)]
pub fn render_in_room_call_stage(
    store: &Entity<HushroomStore>,
    room: &ChatRoom,
    voice_state: &voice::State,
    in_call_here: bool,
    has_active_call_ann: bool,
    window: &mut Window,
    p: &HushroomPalette,
    cx: &mut App,
) -> gpui::AnyElement {
    if !in_call_here {
        return render_unjoined_banner(store, room, has_active_call_ann, p, cx);
    }

    let p = p.clone();
    let theme = cx.theme().clone();
    let stage_collapsed = store.read(cx).call_stage_collapsed && !room.voice;
    let stage_height = store.read(cx).call_stage_height.clamp(200.0, 620.0);
    let focused_tile_key = store.read(cx).call_focused_tile.clone();
    let elapsed = store
        .read(cx)
        .room_call_elapsed_text(&room.id)
        .unwrap_or_else(|| store.read(cx).call_elapsed_text());

    let phase_label = match voice_state.phase {
        Phase::Joining => "Connecting...",
        Phase::Reconnecting => "Reconnecting...",
        Phase::Connected => "Voice Connected",
        Phase::Leaving => "Disconnecting...",
        Phase::Disconnected => "Disconnected",
    };

    let st_unfocus = store.clone();
    let st_collapse = store.clone();
    let st_full = store.clone();

    let top_bar = div()
        .w_full()
        .h(px(36.0))
        .px_3()
        .flex_shrink_0()
        .border_b_1()
        .border_color(p.line)
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(p.live).flex_shrink_0())
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.live)
                        .truncate()
                        .child(phase_label),
                )
                .child(
                    div()
                        .px_1p5()
                        .py(px(1.5))
                        .rounded(theme.control_radius(theme.radius_sm()))
                        .bg(theme.surface_sunken())
                        .border_1()
                        .border_color(theme.border)
                        .flex_shrink_0()
                        .child(
                            Text::metric(elapsed)
                                .text_size(px(11.0))
                                .weight(FontWeight::MEDIUM)
                                .color(theme.muted_foreground),
                        ),
                )
                .when(voice_state.end_to_end, |d| {
                    d.child(Badge::new("MLS E2EE").variant(BadgeVariant::Success))
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1()
                .when(focused_tile_key.is_some(), |d| {
                    d.child(
                        Button::new("stage-grid-btn", "Grid")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Ghost)
                            .icon(Lucide::LayoutGrid)
                            .on_click(move |_, _, cx| {
                                st_unfocus.update(cx, |s, cx| {
                                    s.call_focused_tile = None;
                                    cx.notify();
                                });
                            }),
                    )
                })
                .when(!room.voice, |d| {
                    d.child(
                        Button::new(
                            "stage-collapse-btn",
                            if stage_collapsed { "Show Stage" } else { "Minimize" },
                        )
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Ghost)
                        .icon(if stage_collapsed {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronUp
                        })
                        .on_click(move |_, _, cx| {
                            st_collapse.update(cx, |s, cx| {
                                s.call_stage_collapsed = !s.call_stage_collapsed;
                                cx.notify();
                            });
                        }),
                    )
                })
                .child(
                    Button::new("stage-fullscreen-btn", "Fullscreen")
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Ghost)
                        .icon(Lucide::Maximize2)
                        .on_click(move |_, _, cx| {
                            st_full.update(cx, |s, cx| {
                                s.call_fullscreen = true;
                                cx.notify();
                            });
                        }),
                ),
        );

    let resizing_state = window.use_keyed_state("call-stage-resizing", cx, |_, _| false);
    let is_resizing = *resizing_state.read(cx);
    let st_drag_move = store.clone();
    let st_drag_start = resizing_state.clone();
    let st_drag_end = resizing_state.clone();
    let st_drag_dbl = store.clone();

    let resize_bar = div()
        .id("call-stage-resizer")
        .w_full()
        .h(px(6.0))
        .flex_shrink_0()
        .bg(if is_resizing {
            p.accent.opacity(0.6)
        } else {
            p.line
        })
        .hover(|st| st.bg(p.accent.opacity(0.5)))
        .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
            if ev.click_count >= 2 {
                st_drag_dbl.update(cx, |s, cx| {
                    s.call_stage_height = 320.0;
                    cx.notify();
                });
            }
        })
        .child(
            PointerDrag::new("call-stage-drag", div().size_full())
                .axis(DragAxis::Vertical)
                .on_drag_start(move |_, _, cx| {
                    st_drag_start.update(cx, |b, _| *b = true);
                })
                .on_drag_move(move |frame, window, cx| {
                    let top_offset = 86.0_f32;
                    let max_h = (f32::from(window.viewport_size().height) - 210.0).max(240.0);
                    let next_h = (f32::from(frame.position.y) - top_offset).clamp(200.0, max_h);
                    st_drag_move.update(cx, |s, cx| {
                        s.call_stage_height = next_h;
                        cx.notify();
                    });
                })
                .on_drag_end(move |_, cx| {
                    st_drag_end.update(cx, |b, _| *b = false);
                }),
        );

    let tiles = if stage_collapsed {
        Vec::new()
    } else {
        collect_stage_tiles(store, voice_state, focused_tile_key.as_deref(), false, false, cx)
    };

    let controls_el = render_call_controls_bar(store, &room.id, voice_state, false, &p, cx);

    let mut stage_col = div()
        .id("live-call-stage")
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .bg(p.stage)
        .flex()
        .flex_col()
        .child(top_bar);

    if stage_collapsed {
        stage_col = stage_col
            .when_some(voice_state.error.clone(), |d, err| {
                d.child(render_call_error_strip(err, &p))
            })
            .child(controls_el)
            .child(div().w_full().h(px(1.0)).bg(p.line));
    } else {
        let grid_el = render_participant_grid(
            store,
            &tiles,
            focused_tile_key.as_deref(),
            false,
            window,
            &p,
            &theme,
            cx,
        );
        stage_col = stage_col
            .h(px(stage_height))
            .flex_shrink_0()
            .when_some(voice_state.error.clone(), |d, err| {
                d.child(render_call_error_strip(err, &p))
            })
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .when(focused_tile_key.is_none(), |d| d.p_2p5())
                    .when(focused_tile_key.is_some(), |d| d.px_1().pt_1())
                    .flex()
                    .flex_col()
                    .child(grid_el),
            )
            .child(controls_el)
            .child(resize_bar);
    }

    stage_col.into_any_element()
}

fn render_call_error_strip(err: String, p: &HushroomPalette) -> gpui::AnyElement {
    div()
        .w_full()
        .px_3()
        .py_1()
        .flex_shrink_0()
        .bg(p.danger.opacity(0.14))
        .border_b_1()
        .border_color(p.danger.opacity(0.3))
        .flex()
        .items_center()
        .gap_2()
        .text_xs()
        .text_color(p.danger)
        .child(Icon::new(Lucide::TriangleAlert).size(px(13.5)).color(p.danger))
        .child(div().flex_1().min_w_0().truncate().child(err))
        .into_any_element()
}

fn render_unjoined_banner(
    store: &Entity<HushroomStore>,
    room: &ChatRoom,
    has_active_call_ann: bool,
    p: &HushroomPalette,
    cx: &App,
) -> gpui::AnyElement {
    let st_join_voice = store.clone();
    let st_join_video = store.clone();
    let rid_voice = room.id.clone();
    let rid_video = room.id.clone();
    let pictures = &store.read(cx).app.state.pictures;

    let peer_avatars: Vec<gpui::AnyElement> = room
        .people
        .iter()
        .take(5)
        .map(|vp| {
            let img_opt = vp
                .avatar
                .as_deref()
                .and_then(|u| store.read(cx).images.get_or_queue(u, pictures));
            render_avatar(img_opt, &vp.name, 26.0, None, None, p.stage, p)
        })
        .collect();

    div()
        .id("live-call-banner")
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .px_4()
        .py_3()
        .bg(p.stage)
        .border_b_1()
        .border_color(p.line)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex_1()
                .min_w(px(220.0))
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(38.0))
                        .h(px(38.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(p.live.opacity(0.18))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(Lucide::Volume2).size(px(18.0)).color(p.live)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(p.text)
                                        .truncate()
                                        .child(if has_active_call_ann {
                                            format!("Live Call in #{}", room.name)
                                        } else {
                                            format!("{} · Voice & Video Channel", room.name)
                                        }),
                                )
                                .child(
                                    Badge::new("Hushwire E2EE")
                                        .variant(BadgeVariant::Success),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .truncate()
                                .child(if !peer_avatars.is_empty() {
                                    format!("{} participant(s) in call", room.people.len())
                                } else {
                                    "End-to-end encrypted VOIP, camera & screen share via MLS"
                                        .to_owned()
                                }),
                        ),
                )
                .when(!peer_avatars.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .children(peer_avatars),
                    )
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new("stage-join-voice-btn", "Join Voice")
                        .size(ButtonSize::Sm)
                        .variant(ButtonVariant::Default)
                        .icon(Lucide::Phone)
                        .on_click(move |_, _, cx| {
                            st_join_voice.update(cx, |s, cx| {
                                s.dispatch(Action::RequestJoinVoice(rid_voice.clone()), cx);
                            });
                        }),
                )
                .child(
                    Button::new("stage-join-video-btn", "With Camera")
                        .size(ButtonSize::Sm)
                        .variant(ButtonVariant::Secondary)
                        .icon(Lucide::Video)
                        .on_click(move |_, _, cx| {
                            st_join_video.update(cx, |s, cx| {
                                s.dispatch(Action::StartVideoCall(rid_video.clone()), cx);
                            });
                        }),
                ),
        )
        .into_any_element()
}

#[derive(Clone, Copy)]
struct MemberStripAnim {
    from_val: f32,
    to_open: bool,
    started_at: Instant,
}

fn render_participant_grid(
    store: &Entity<HushroomStore>,
    tiles: &[StageTileData],
    focused_key: Option<&str>,
    is_fullscreen: bool,
    window: &mut Window,
    p: &HushroomPalette,
    theme: &kit::core::Theme,
    cx: &mut App,
) -> gpui::AnyElement {
    let (show_non_video, members_expanded) = {
        let s = store.read(cx);
        (
            s.layout.effective_show_non_video_participants(),
            s.call_stage_members_expanded,
        )
    };
    let visible_grid_tiles: Vec<&StageTileData> = if show_non_video {
        tiles.iter().collect()
    } else {
        tiles.iter().filter(|t| t.has_video).collect()
    };

    if tiles.is_empty() {
        return div()
            .flex_1()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(p.muted)
            .child("Waiting for participants...")
            .into_any_element();
    }

    if visible_grid_tiles.is_empty() && !show_non_video {
        let st_show_all = store.clone();
        let is_dark = p.stage.l < 0.5;
        return div()
            .flex_1()
            .w_full()
            .h_full()
            .min_w_0()
            .min_h_0()
            .rounded(theme.control_radius(theme.radius_lg()))
            .when(is_dark, |d| {
                d.bg(linear_gradient(
                    180.0,
                    linear_color_stop(hsla(248.0 / 360.0, 0.52, 0.18, 0.72), 0.0),
                    linear_color_stop(gpui::black(), 0.65),
                ))
            })
            .when(!is_dark, |d| d.bg(p.stage))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if is_dark { gpui::white() } else { p.text })
                    .child("Participants without video are currently hidden"),
            )
            .child(
                Button::new("show-all-participants-btn", "Show All Participants")
                    .size(ButtonSize::Sm)
                    .variant(ButtonVariant::Secondary)
                    .on_click(move |_, _, cx| {
                        st_show_all.update(cx, |s, cx| {
                            s.layout.show_non_video_participants = Some(true);
                            s.schedule_save_layout(cx);
                            cx.notify();
                        });
                    }),
            )
            .into_any_element();
    }

    if let Some(f_key) = focused_key
        && let Some(focused_tile) = tiles.iter().find(|t| t.key == f_key)
        && !(focused_tile.is_screen && !focused_tile.watching)
        && (show_non_video || focused_tile.has_video)
    {
        let (media_w, media_h) = if let Some(ri) = focused_tile.video_frame.as_ref() {
            let sz = ri.size(0);
            (i32::from(sz.width) as f32, i32::from(sz.height) as f32)
        } else if focused_tile.is_screen {
            (1920.0, 1080.0)
        } else {
            (0.0, 0.0)
        };

        let strip_tiles: Vec<&StageTileData> = if show_non_video {
            tiles.iter().collect()
        } else {
            tiles
                .iter()
                .filter(|t| t.has_video || (t.is_screen && t.streaming && !t.video_disabled_locally))
                .collect()
        };

        let anim_key = if is_fullscreen {
            "focused-member-strip-anim-fs"
        } else {
            "focused-member-strip-anim"
        };
        let now = Instant::now();
        let dur = Duration::from_millis(if motion::reduced_motion() { 1 } else { 220 });
        let strip_anim_state = window.use_keyed_state(anim_key, cx, |_, _| MemberStripAnim {
            from_val: if members_expanded { 1.0 } else { 0.0 },
            to_open: members_expanded,
            started_at: now - dur,
        });
        let (strip_progress, anim_in_flight) = strip_anim_state.update(cx, |st, _| {
            let eval = |cell: &MemberStripAnim| -> (f32, bool) {
                if motion::reduced_motion() {
                    return (if cell.to_open { 1.0 } else { 0.0 }, false);
                }
                let t = (now.saturating_duration_since(cell.started_at).as_secs_f32()
                    / dur.as_secs_f32())
                .clamp(0.0, 1.0);
                let target = if cell.to_open { 1.0 } else { 0.0 };
                let val = motion::lerp(cell.from_val, target, motion::ease_out_cubic(t));
                (val.clamp(0.0, 1.0), t < 1.0)
            };
            let (cur, _) = eval(st);
            if st.to_open != members_expanded {
                st.from_val = cur;
                st.to_open = members_expanded;
                st.started_at = now;
            }
            eval(st)
        });
        if anim_in_flight {
            window.request_animation_frame();
        }

        let video_id = if is_fullscreen {
            "focused-fitted-video-fs"
        } else {
            "focused-fitted-video"
        };
        let video_grp = if is_fullscreen {
            "focused-fitted-video-grp-fs"
        } else {
            "focused-fitted-video-grp"
        };
        let pill_id = if is_fullscreen {
            "stage-toggle-members-pill-fs"
        } else {
            "stage-toggle-members-pill"
        };
        let tip_pill_id = if is_fullscreen {
            "tip-stage-toggle-members-fs"
        } else {
            "tip-stage-toggle-members"
        };

        let st_toggle_members = store.clone();
        let has_strip_members = !strip_tiles.is_empty();
        let strip_h = 96.0_f32;
        let p_hover_bg = hsla(0.0, 0.0, 0.16, 0.96);
        let p_pill_border = p.line.opacity(0.65);

        let focused_tile_owned = focused_tile.clone();
        let st_video = store.clone();
        let p_video = p.clone();
        let theme_video = theme.clone();

        let strip_el_opt: Option<gpui::AnyElement> =
            if has_strip_members && strip_progress > 0.001 {
                Some(
                    div()
                        .w_full()
                        .h(px(strip_h))
                        .pt_1p5()
                        .pb_1()
                        .px_2()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .overflow_hidden()
                        .children(strip_tiles.into_iter().map(|t| {
                            let thumb_focused = t.key == focused_tile.key;
                            div()
                                .w(px(148.0))
                                .min_w(px(76.0))
                                .h_full()
                                .flex()
                                .child(render_stage_tile(
                                    store,
                                    t,
                                    thumb_focused,
                                    is_fullscreen,
                                    true,
                                    None,
                                    p,
                                    theme,
                                    cx,
                                ))
                        }))
                        .into_any_element(),
                )
            } else {
                None
            };

        return canvas(
            move |bounds, window, cx| {
                let geom = compute_focused_stage_layout(
                    f32::from(bounds.size.width),
                    f32::from(bounds.size.height),
                    media_w,
                    media_h,
                    strip_h,
                    strip_progress,
                );
                let prepped_strip = if geom.strip_clip_h > 0.5 {
                    if let Some(mut strip_el) = strip_el_opt {
                        let clip_bounds = Bounds::new(
                            point(bounds.origin.x, bounds.origin.y + px(geom.strip_y)),
                            size(bounds.size.width, px(geom.strip_clip_h)),
                        );
                        let strip_origin = point(
                            bounds.origin.x,
                            bounds.origin.y + px(geom.strip_y + geom.strip_inner_offset_y),
                        );
                        let strip_space = size(
                            AvailableSpace::Definite(bounds.size.width),
                            AvailableSpace::Definite(px(strip_h)),
                        );
                        window.with_content_mask(
                            Some(ContentMask {
                                bounds: clip_bounds,
                            }),
                            |window| {
                                strip_el.prepaint_as_root(strip_origin, strip_space, window, cx);
                            },
                        );
                        Some((strip_el, clip_bounds))
                    } else {
                        None
                    }
                } else {
                    None
                };

                let vw = geom.video_w.max(1.0);
                let vh = geom.video_h.max(1.0);
                let mut video_el = div()
                    .id(video_id)
                    .group(video_grp)
                    .relative()
                    .w(px(vw))
                    .h(px(vh))
                    .flex()
                    .overflow_hidden()
                    .child(render_stage_tile(
                        &st_video,
                        &focused_tile_owned,
                        true,
                        is_fullscreen,
                        false,
                        Some((vw, vh)),
                        &p_video,
                        &theme_video,
                        cx,
                    ))
                    .when(has_strip_members, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(px(8.0))
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .invisible()
                                .group_hover(video_grp, |st| st.visible())
                                .child(attach_tooltip(
                                    div()
                                        .id(pill_id)
                                        .h(px(if cfg!(any(target_os = "android", target_os = "ios")) { 36.0 } else { 26.0 }))
                                        .px_2p5()
                                        .rounded_full()
                                        .bg(hsla(0.0, 0.0, 0.07, 0.88))
                                        .border_1()
                                        .border_color(p_pill_border)
                                        .hover(move |st| st.bg(p_hover_bg))
                                        .shadow_md()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .on_mouse_down(MouseButton::Left, move |_, win, cx| {
                                            win.prevent_default();
                                            cx.stop_propagation();
                                            st_toggle_members.update(cx, |s, cx| {
                                                s.call_stage_members_expanded =
                                                    !s.call_stage_members_expanded;
                                                cx.notify();
                                            });
                                        })
                                        .child(
                                            Icon::new(if members_expanded {
                                                Lucide::ChevronDown
                                            } else {
                                                Lucide::ChevronUp
                                            })
                                            .size(px(13.0))
                                            .color(gpui::white()),
                                        )
                                        .child(
                                            Icon::new(Lucide::Users)
                                                .size(px(13.5))
                                                .color(gpui::white()),
                                        ),
                                    tip_pill_id,
                                    if members_expanded {
                                        "Hide Members"
                                    } else {
                                        "Show Members"
                                    },
                                )),
                        )
                    })
                    .into_any_element();

                let video_origin = point(
                    bounds.origin.x + px(geom.video_x),
                    bounds.origin.y + px(geom.video_y),
                );
                let video_space = size(
                    AvailableSpace::Definite(px(vw)),
                    AvailableSpace::Definite(px(vh)),
                );
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    video_el.prepaint_as_root(video_origin, video_space, window, cx);
                });
                (video_el, prepped_strip)
            },
            move |bounds, (mut video_el, prepped_strip), window, cx| {
                window.paint_quad(fill(bounds, gpui::black()));
                if let Some((mut strip_el, clip_bounds)) = prepped_strip {
                    window.with_content_mask(
                        Some(ContentMask {
                            bounds: clip_bounds,
                        }),
                        |window| {
                            strip_el.paint(window, cx);
                        },
                    );
                }
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    video_el.paint(window, cx);
                });
            },
        )
        .flex_1()
        .w_full()
        .h_full()
        .min_w_0()
        .min_h_0()
        .into_any_element();
    }

    let cols = grid_columns(visible_grid_tiles.len());
    let mut rows: Vec<gpui::AnyElement> = Vec::new();
    for chunk in visible_grid_tiles.chunks(cols) {
        let partial_row = chunk.len() < cols && visible_grid_tiles.len() > 1;
        let mut row = div()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .items_stretch()
            .justify_center()
            .gap_2();
        for tile in chunk {
            let tile_el = render_stage_tile(
                store,
                tile,
                false,
                is_fullscreen,
                false,
                None,
                p,
                theme,
                cx,
            );
            let cell = if visible_grid_tiles.len() == 1 {
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .child(tile_el)
            } else if partial_row {
                div()
                    .w(relative((1.0 / cols as f32) - 0.01))
                    .h_full()
                    .flex_shrink_0()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .child(tile_el)
            } else {
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .child(tile_el)
            };
            row = row.child(cell);
        }
        rows.push(row.into_any_element());
    }

    div()
        .flex_1()
        .w_full()
        .h_full()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .gap_2()
        .children(rows)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_stage_tile(
    store: &Entity<HushroomStore>,
    tile: &StageTileData,
    is_focused: bool,
    is_fullscreen: bool,
    is_thumb: bool,
    explicit_size: Option<(f32, f32)>,
    p: &HushroomPalette,
    theme: &kit::core::Theme,
    cx: &App,
) -> gpui::AnyElement {
    let is_dark = p.stage.l < 0.5;
    let already_watching_any = !store.read(cx).stream_watch.watched.is_empty();
    let card_bg = if tile.video_frame.is_some() {
        gpui::black()
    } else if tile.is_screen {
        if is_dark {
            hsla(225.0 / 360.0, 0.07, 0.11, 1.0)
        } else {
            p.raised
        }
    } else {
        participant_tile_color(&tile.person_id, is_dark)
    };
    let st_click = store.clone();
    let tile_key_click = tile.key.clone();
    let is_watching = tile.watching;
    let is_unwatched_screen = tile.is_screen && !is_watching;

    let vol_popover_open = !tile.local
        && store.read(cx).volume_popover_target.as_deref() == Some(tile.person_id.as_str());
    let st_vol_open = store.clone();
    let pid_for_vol = tile.person_id.clone();

    let outer_r = theme.control_radius(theme.radius_lg());
    let border_col = if tile.speaking {
        p.live
    } else if is_focused {
        p.accent
    } else {
        p.line.opacity(0.65)
    };

    let media_body: gpui::AnyElement = match tile.video_frame.clone() {
        Some(ri) => render_video_canvas(ri, gpui::ObjectFit::Contain),
        None => {
            let av_sz = if is_thumb {
                34.0
            } else if is_fullscreen || is_focused {
                84.0
            } else {
                68.0
            };
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .when(!tile.is_screen, |d| {
                    d.child(render_avatar(
                        tile.avatar_img.clone(),
                        &tile.title,
                        av_sz,
                        None,
                        None,
                        card_bg,
                        p,
                    ))
                })
                .when(is_unwatched_screen, |d| {
                    let st_w_single = store.clone();
                    let st_w_multi = store.clone();
                    let wpid_single = tile.participant_id.clone();
                    let wpid_multi = tile.participant_id.clone();
                    let scr_key_single = tile.key.clone();
                    let scr_key_multi = tile.key.clone();
                    let is_local_tile = tile.local;
                    let label = if is_thumb || already_watching_any {
                        "Watch"
                    } else {
                        "Watch Stream"
                    };
                    let btn_bg = if is_dark {
                        hsla(225.0 / 360.0, 0.06, 0.22, 1.0)
                    } else {
                        p.raised
                    };
                    let btn_h = if is_thumb { 26.0 } else { 32.0 };
                    let btn_fg = if is_dark { gpui::white() } else { p.text };

                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1p5()
                            .child(
                                Pressable::new(SharedString::from(format!(
                                    "watch-cta-{}{}{}",
                                    tile.participant_id,
                                    if is_fullscreen { "-fs" } else { "" },
                                    if is_thumb { "-th" } else { "" }
                                )))
                                .role(Role::Button)
                                .aria_label(label)
                                .h(px(btn_h))
                                .px(px(if is_thumb { 10.0 } else { 14.0 }))
                                .rounded(p.scaled_radius(rems(0.375)))
                                .bg(btn_bg)
                                .border_1()
                                .border_color(p.line.opacity(0.6))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(if is_thumb { 11.5 } else { 12.5 }))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(btn_fg)
                                .on_click(move |_, _, cx| {
                                    st_w_single.update(cx, |s, cx| {
                                        let focus_stage = !already_watching_any
                                            || s.call_focused_tile.is_some();
                                        s.watch_single_stream(
                                            &scr_key_single,
                                            &wpid_single,
                                            is_local_tile,
                                            focus_stage,
                                            cx,
                                        );
                                    });
                                })
                                .child(label),
                            )
                            .when(already_watching_any, |dd| {
                                let icon_sz = if is_thumb { 14.5 } else { 16.0 };
                                dd.child(attach_tooltip(
                                    div()
                                        .id(SharedString::from(format!(
                                            "watch-multi-cta-wrap-{}{}{}",
                                            tile.participant_id,
                                            if is_fullscreen { "-fs" } else { "" },
                                            if is_thumb { "-th" } else { "" }
                                        )))
                                        .child(
                                            Pressable::new(SharedString::from(format!(
                                                "watch-multi-cta-{}{}{}",
                                                tile.participant_id,
                                                if is_fullscreen { "-fs" } else { "" },
                                                if is_thumb { "-th" } else { "" }
                                            )))
                                            .role(Role::Button)
                                            .aria_label("Start watching multiple streams")
                                            .w(px(btn_h))
                                            .h(px(btn_h))
                                            .rounded(p.scaled_radius(rems(0.375)))
                                            .bg(btn_bg)
                                            .border_1()
                                            .border_color(p.line.opacity(0.6))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .on_click(move |_, _, cx| {
                                                st_w_multi.update(cx, |s, cx| {
                                                    s.watch_additional_stream(
                                                        &scr_key_multi,
                                                        &wpid_multi,
                                                        is_local_tile,
                                                        cx,
                                                    );
                                                });
                                            })
                                            .child(
                                                svg()
                                                    .path("hushroom/eye-plus.svg")
                                                    .size(px(icon_sz))
                                                    .text_color(btn_fg),
                                            ),
                                        ),
                                    SharedString::from(format!(
                                        "tip-watch-multi-{}{}{}",
                                        tile.participant_id,
                                        if is_fullscreen { "-fs" } else { "" },
                                        if is_thumb { "-th" } else { "" }
                                    )),
                                    "Start watching multiple streams",
                                ))
                            }),
                    )
                })
                .when(tile.is_screen && is_watching && tile.local && !is_thumb, |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(gpui::white().opacity(0.8))
                            .child("Sharing Your Screen · Live"),
                    )
                })
                .into_any_element()
        }
    };

    let group_id = SharedString::from(format!(
        "stage-tile-grp-{}{}{}",
        tile.key,
        if is_fullscreen { "-fs" } else { "" },
        if is_thumb { "-th" } else { "" }
    ));

    let st_fs_toggle = store.clone();
    let key_for_fs = tile.key.clone();
    let st_stop_watch = store.clone();
    let scr_key_stop = tile.key.clone();
    let p_stop_bg = if is_dark {
        hsla(225.0 / 360.0, 0.08, 0.18, 0.92)
    } else {
        p.raised.opacity(0.94)
    };
    let p_stop_hover = if is_dark {
        hsla(225.0 / 360.0, 0.08, 0.28, 0.96)
    } else {
        p.hover
    };

    let mut tile_el = div()
        .id(SharedString::from(format!(
            "stage-tile-{}{}{}",
            tile.key,
            if is_fullscreen { "-fs" } else { "" },
            if is_thumb { "-th" } else { "" }
        )))
        .group(group_id.clone())
        .relative();
    tile_el = if let Some((w, h)) = explicit_size {
        tile_el.w(px(w)).h(px(h)).flex()
    } else {
        tile_el.size_full().flex()
    };
    let tile_el = tile_el
        .min_w_0()
        .min_h_0()
        .rounded(outer_r)
        .overflow_hidden()
        .bg(card_bg)
        .border(px(if tile.speaking { 2.5 } else { 1.0 }))
        .border_color(border_col)
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
            if is_unwatched_screen {
                return;
            }
            if ev.click_count >= 2 {
                st_click.update(cx, |s, cx| {
                    s.call_focused_tile = Some(tile_key_click.clone());
                    s.call_fullscreen = !s.call_fullscreen;
                    cx.notify();
                });
            } else {
                st_click.update(cx, |s, cx| {
                    if !is_thumb && s.call_focused_tile.as_deref() == Some(tile_key_click.as_str())
                    {
                        s.call_focused_tile = None;
                    } else {
                        s.call_focused_tile = Some(tile_key_click.clone());
                    }
                    cx.notify();
                });
            }
        })
        .child(media_body)
        // Top-right LIVE badge & Watch/Stop toggle for screen shares
        .when(tile.is_screen, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(if is_thumb { 4.0 } else { 8.0 }))
                    .right(px(if is_thumb { 4.0 } else { 8.0 }))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(Badge::new("LIVE").variant(BadgeVariant::Destructive))
                    .when(is_watching && !is_thumb, |dd| {
                        dd.child(attach_tooltip(
                            div()
                                .id(SharedString::from(format!(
                                    "stop-watch-{}{}",
                                    tile.participant_id,
                                    if is_fullscreen { "-fs" } else { "" }
                                )))
                                .h(px(if cfg!(any(target_os = "android", target_os = "ios")) { 36.0 } else { 22.0 }))
                                .px_1p5()
                                .rounded(p.scaled_radius(rems(0.375)))
                                .bg(p_stop_bg)
                                .border_1()
                                .border_color(p.line.opacity(0.6))
                                .hover(move |st| st.bg(p_stop_hover))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if is_dark { gpui::white() } else { p.text })
                                .on_mouse_down(MouseButton::Left, move |_, win, cx| {
                                    win.prevent_default();
                                    cx.stop_propagation();
                                    st_stop_watch.update(cx, |s, cx| {
                                        s.stop_watching_stream(&scr_key_stop, cx);
                                    });
                                })
                                .child(
                                    Icon::new(Lucide::X)
                                        .size(px(12.0))
                                        .color(if is_dark { gpui::white() } else { p.text }),
                                )
                                .child("Stop"),
                            SharedString::from(format!(
                                "tip-stop-watch-{}{}",
                                tile.participant_id,
                                if is_fullscreen { "-fs" } else { "" }
                            )),
                            "Stop Watching",
                        ))
                    }),
            )
        })
        // Bottom-left dark scrim TileChip
        .child(
            div()
                .absolute()
                .bottom(px(if is_thumb { 4.0 } else { 8.0 }))
                .left(px(if is_thumb { 4.0 } else { 8.0 }))
                .max_w(px(if is_thumb { 134.0 } else { 220.0 }))
                .px_2()
                .py_0p5()
                .rounded(p.scaled_radius(rems(0.375)))
                .bg(hsla(0.0, 0.0, 0.05, 0.72))
                .flex()
                .items_center()
                .gap_1()
                .when(tile.is_screen, |d| {
                    d.child(Icon::new(Lucide::Monitor).size(px(11.5)).color(gpui::white()))
                })
                .child(
                    div()
                        .text_size(px(if is_thumb { 10.5 } else { 11.5 }))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::white())
                        .truncate()
                        .child(if tile.is_screen {
                            tile.streamer_name.clone()
                        } else {
                            tile.title.clone()
                        }),
                )
                .when(tile.muted, |d| {
                    d.child(Icon::new(Lucide::MicOff).size(px(11.5)).color(p.danger))
                })
                .when(tile.deafened, |d| {
                    d.child(Icon::new(Lucide::VolumeX).size(px(11.5)).color(p.danger))
                })
                .when(tile.problem.is_some(), |d| {
                    d.child(Icon::new(Lucide::TriangleAlert).size(px(11.5)).color(p.loud))
                }),
        )
        // Top-left hover quick controls (Volume Popover for remote peers + Fullscreen)
        .when(!is_thumb, |d| {
            d.child(
                div()
                    .absolute()
                    .top_2()
                    .left_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .invisible()
                    .group_hover(group_id, |st| st.visible())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .when(!tile.local, |dd| {
                        let pid_pop = pid_for_vol.clone();
                        let pname = tile.title.clone();
                        let st_vpop = st_vol_open.clone();
                        let has_str = tile.streaming || tile.is_screen;
                        dd.child(
                            Popover::new(SharedString::from(format!("tile-vol-pop-{}", tile.key)))
                                .open(vol_popover_open)
                                .side(Side::Bottom)
                                .align(Align::Start)
                                .width(px(240.0))
                                .on_open_change(move |open, _, cx| {
                                    st_vpop.update(cx, |s, cx| {
                                        s.volume_popover_target =
                                            open.then(|| pid_pop.clone());
                                        cx.notify();
                                    });
                                })
                                .trigger(
                                    Button::new(
                                        SharedString::from(format!("tile-vol-btn-{}", tile.key)),
                                        "Vol",
                                    )
                                    .size(ButtonSize::Xs)
                                    .variant(ButtonVariant::Secondary)
                                    .icon(Lucide::Volume2),
                                )
                                .content(render_volume_popover_content(
                                    &tile.person_id,
                                    &pname,
                                    has_str,
                                    store,
                                    p,
                                )),
                        )
                    })
                    .when(!is_unwatched_screen, |dd| {
                        dd.child(
                            Button::new(
                                SharedString::from(format!("tile-fs-btn-{}", tile.key)),
                                "",
                            )
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .icon(if is_fullscreen {
                                Lucide::Minimize2
                            } else {
                                Lucide::Maximize2
                            })
                            .on_click(move |_, _, cx| {
                                st_fs_toggle.update(cx, |s, cx| {
                                    if s.call_fullscreen {
                                        s.call_fullscreen = false;
                                    } else {
                                        s.call_focused_tile = Some(key_for_fs.clone());
                                        s.call_fullscreen = true;
                                    }
                                    cx.notify();
                                });
                            }),
                        )
                    }),
            )
        });

    wrap_participant_context_menu(store, tile, tile_el, is_fullscreen, is_thumb, cx)
}

fn wrap_participant_context_menu(
    store: &Entity<HushroomStore>,
    tile: &StageTileData,
    trigger: impl IntoElement,
    is_fullscreen: bool,
    is_thumb: bool,
    cx: &App,
) -> gpui::AnyElement {
    let (show_non_video, already_watching_any) = {
        let s = store.read(cx);
        (
            s.layout.effective_show_non_video_participants(),
            !s.stream_watch.watched.is_empty(),
        )
    };
    let is_locally_muted = !tile.local && volume::muted(&tile.person_id);
    let peer_video_disabled = tile.video_disabled_locally;
    let menu_id = SharedString::from(format!(
        "tile-ctx-{}{}{}",
        tile.key,
        if is_fullscreen { "-fs" } else { "" },
        if is_thumb { "-th" } else { "" }
    ));

    let mut menu = ContextMenu::new(menu_id)
        .full_width(true)
        .size_full()
        .trigger(trigger);

    if tile.is_screen || tile.streaming {
        let scr_key = format!("screen:{}", tile.participant_id);
        let wpid = tile.participant_id.clone();
        let is_local = tile.local;
        let watching = tile.watching;

        let st_w = store.clone();
        let scr_w = scr_key.clone();
        let pid_w = wpid.clone();
        menu = menu.item(
            DropdownMenuItem::new(if watching {
                "Stop Watching"
            } else {
                "Watch Stream"
            })
            .icon(if watching {
                Lucide::ScreenShareOff
            } else {
                Lucide::ScreenShare
            })
            .on_click(move |_, cx| {
                st_w.update(cx, |s, cx| {
                    if watching {
                        s.stop_watching_stream(&scr_w, cx);
                    } else {
                        s.watch_single_stream(&scr_w, &pid_w, is_local, true, cx);
                    }
                });
            }),
        );

        if !watching && already_watching_any {
            let st_m = store.clone();
            menu = menu.item(
                DropdownMenuItem::new("Start Watching Multiple Streams")
                    .icon(Lucide::Eye)
                    .on_click(move |_, cx| {
                        st_m.update(cx, |s, cx| {
                            s.watch_additional_stream(&scr_key, &wpid, is_local, cx);
                        });
                    }),
            );
        }
        menu = menu.separator();
    }

    if !tile.local {

        let st_p = store.clone();
        let pid_prof = tile.person_id.clone();
        let st_dm = store.clone();
        let pid_dm = tile.person_id.clone();
        let st_m = store.clone();
        let pid_mute = tile.person_id.clone();
        let st_50 = store.clone();
        let pid_50 = tile.person_id.clone();
        let st_100 = store.clone();
        let pid_100 = tile.person_id.clone();
        let st_200 = store.clone();
        let pid_200 = tile.person_id.clone();
        let st_sl = store.clone();
        let pid_slider = tile.person_id.clone();
        let st_dv = store.clone();
        let pid_dv = tile.person_id.clone();
        let st_ver = store.clone();

        menu = menu
            .item(
                DropdownMenuItem::new("Profile")
                    .icon(Lucide::User)
                    .on_click(move |_, cx| {
                        st_p.update(cx, |s, cx| {
                            s.dispatch(
                                Action::ShowProfile {
                                    user: pid_prof.clone(),
                                    large: false,
                                },
                                cx,
                            );
                        });
                    }),
            )
            .item(
                DropdownMenuItem::new("Message")
                    .icon(Lucide::MessageSquare)
                    .on_click(move |_, cx| {
                        st_dm.update(cx, |s, cx| {
                            s.dispatch(Action::MessagePerson(pid_dm.clone()), cx);
                        });
                    }),
            )
            .separator()
            .item(
                DropdownMenuItem::new(if is_locally_muted {
                    "Unmute"
                } else {
                    "Mute"
                })
                .icon(if is_locally_muted {
                    Lucide::CheckSquare
                } else {
                    Lucide::VolumeX
                })
                .on_click(move |_, cx| {
                    volume::mute(&pid_mute, !is_locally_muted);
                    st_m.update(cx, |_, cx| cx.notify());
                }),
            )
            .item(
                DropdownMenuItem::new("User Volume: 50%")
                    .icon(Lucide::Volume1)
                    .on_click(move |_, cx| {
                        volume::set(volume::Kind::Voice, &pid_50, volume::from_slider(50.0));
                        st_50.update(cx, |_, cx| cx.notify());
                    }),
            )
            .item(
                DropdownMenuItem::new("User Volume: 100%")
                    .icon(Lucide::Volume2)
                    .on_click(move |_, cx| {
                        volume::set(volume::Kind::Voice, &pid_100, volume::from_slider(100.0));
                        st_100.update(cx, |_, cx| cx.notify());
                    }),
            )
            .item(
                DropdownMenuItem::new("User Volume: 200%")
                    .icon(Lucide::Volume2)
                    .on_click(move |_, cx| {
                        volume::set(volume::Kind::Voice, &pid_200, volume::from_slider(200.0));
                        st_200.update(cx, |_, cx| cx.notify());
                    }),
            )
            .item(
                DropdownMenuItem::new("Adjust User Volume...")
                    .icon(Lucide::SlidersHorizontal)
                    .on_click(move |_, cx| {
                        st_sl.update(cx, |s, cx| {
                            s.volume_popover_target = Some(pid_slider.clone());
                            cx.notify();
                        });
                    }),
            )
            .item(
                DropdownMenuItem::new("Disable Video")
                    .icon(if peer_video_disabled {
                        Lucide::CheckSquare
                    } else {
                        Lucide::VideoOff
                    })
                    .on_click(move |_, cx| {
                        st_dv.update(cx, |s, cx| {
                            if !s.disabled_video_peers.remove(&pid_dv) {
                                s.disabled_video_peers.insert(pid_dv.clone());
                            }
                            cx.notify();
                        });
                    }),
            )
            .item(
                DropdownMenuItem::new("View Verification Code")
                    .icon(Lucide::Shield)
                    .on_click(move |_, cx| {
                        st_ver.update(cx, |s, cx| {
                            s.call_link_anchor = Some(CallPopoverAnchor::Stage);
                            cx.notify();
                        });
                    }),
            )
            .separator();
    }

    let st_pop = store.clone();
    let key_pop = tile.key.clone();
    let st_nonvid = store.clone();
    let pid_copy = tile.person_id.clone();

    menu.item(
        DropdownMenuItem::new("Pop Out")
            .icon(Lucide::ExternalLink)
            .on_click(move |_, cx| {
                st_pop.update(cx, |s, cx| s.open_stream_popout(Some(key_pop.clone()), cx));
            }),
    )
    .item(
        DropdownMenuItem::new("Show Non-Video Participants")
            .icon(if show_non_video {
                Lucide::CheckSquare
            } else {
                Lucide::EyeOff
            })
            .on_click(move |_, cx| {
                st_nonvid.update(cx, |s, cx| {
                    let next = !s.layout.effective_show_non_video_participants();
                    s.layout.show_non_video_participants = Some(next);
                    s.schedule_save_layout(cx);
                    cx.notify();
                });
            }),
    )
    .separator()
    .item(
        DropdownMenuItem::new("Copy User ID")
            .icon(Lucide::Copy)
            .on_click(move |_, cx| {
                copy_with_toast("user id", pid_copy.clone(), cx);
            }),
    )
    .into_any_element()
}

/// Interactive per-user User Volume + Stream Volume slider card (used in tile popovers & profile cards).
pub fn render_volume_popover_content(
    person_id: &str,
    display_name: &str,
    show_stream_slider: bool,
    store: &Entity<HushroomStore>,
    p: &HushroomPalette,
) -> gpui::AnyElement {
    let user_pct = volume::to_slider(volume::get(volume::Kind::Voice, person_id)).clamp(0.0, 200.0);
    let stream_pct =
        volume::to_slider(volume::get(volume::Kind::Stream, person_id)).clamp(0.0, 200.0);
    let muted_local = volume::muted(person_id);

    let pid_mute = person_id.to_owned();
    let pid_u = person_id.to_owned();
    let pid_s = person_id.to_owned();
    let st_m = store.clone();
    let st_u = store.clone();
    let st_s = store.clone();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2p5()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.text)
                        .truncate()
                        .child(display_name.to_owned()),
                )
                .child(
                    Switch::new(SharedString::from(format!("vol-local-mute-{person_id}")))
                        .checked(muted_local)
                        .on_checked_change(move |checked, _, cx| {
                            volume::mute(&pid_mute, checked);
                            st_m.update(cx, |_, cx| cx.notify());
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
                        .flex()
                        .justify_between()
                        .text_size(px(11.0))
                        .child(div().text_color(p.secondary).child("User Volume"))
                        .child(div().text_color(p.muted).child(format!("{user_pct:.0}%"))),
                )
                .child(
                    Slider::new(SharedString::from(format!("vol-usr-sl-{person_id}")), user_pct)
                        .min(0.0)
                        .max(200.0)
                        .step(1.0)
                        .on_change(move |val, _, cx| {
                            volume::set(volume::Kind::Voice, &pid_u, volume::from_slider(val));
                            st_u.update(cx, |_, cx| cx.notify());
                        }),
                ),
        )
        .when(show_stream_slider, |d| {
            d.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_size(px(11.0))
                            .child(div().text_color(p.secondary).child("Stream Volume"))
                            .child(div().text_color(p.muted).child(format!("{stream_pct:.0}%"))),
                    )
                    .child(
                        Slider::new(
                            SharedString::from(format!("vol-str-sl-{person_id}")),
                            stream_pct,
                        )
                        .min(0.0)
                        .max(200.0)
                        .step(1.0)
                        .on_change(move |val, _, cx| {
                            volume::set(volume::Kind::Stream, &pid_s, volume::from_slider(val));
                            st_s.update(cx, |_, cx| cx.notify());
                        }),
                    ),
            )
        })
        .into_any_element()
}

/// Three-zone floating pill Call Controls bar matching Discord/Hushroom layout:
/// Left: Invite; Center: Audio/Video pills + Disconnect; Right: Pop Out & Fullscreen.
pub fn render_call_controls_bar(
    store: &Entity<HushroomStore>,
    room_id: &str,
    voice_state: &voice::State,
    in_fullscreen: bool,
    p: &HushroomPalette,
    cx: &mut App,
) -> gpui::AnyElement {
    let muted = voice_state.muted;
    let deafened = voice_state.deafened;
    let cam_phase = voice_state.camera_phase;
    let cam_on = cam_phase != CameraPhase::Off;
    let scr_on = voice_state.sharing.is_some() || voice_state.local_stream_feed.is_some();
    let (share_open, link_open, activities_active, show_non_video, speaker_on) = {
        let s = store.read(cx);
        let chess_here = s.chess_activity_open && s.chess_room_id.as_deref() == Some(room_id);
        (
            s.share_menu_anchor == Some(CallPopoverAnchor::Stage),
            s.call_link_anchor == Some(CallPopoverAnchor::Stage),
            s.activities_modal_open || chess_here,
            s.layout.effective_show_non_video_participants(),
            s.speaker_on,
        )
    };

    let st_inv = store.clone();
    let inv_rid = room_id.to_owned();
    let act_rid = room_id.to_owned();
    let st_mute = store.clone();
    let st_deaf = store.clone();
    let st_cam = store.clone();
    let st_spk = store.clone();
    let st_scr_toggle = store.clone();
    let st_scr_stop = store.clone();
    let st_act = store.clone();
    let st_link_toggle = store.clone();
    let st_nonvid = store.clone();
    let st_vsettings = store.clone();
    let st_leave = store.clone();
    let st_popout = store.clone();
    let st_fs = store.clone();

    let pill_icon_btn = |id: &'static str,
                         icon: Lucide,
                         tip: &'static str,
                         bg: gpui::Hsla,
                         fg: gpui::Hsla,
                         hover_bg: gpui::Hsla,
                         on_click: Option<Box<dyn Fn(&mut Window, &mut App) + 'static>>| {
        let call_ctl_px = if cfg!(any(target_os = "android", target_os = "ios")) { 44.0 } else { 34.0 };
        let mut btn = div()
            .id(id)
            .w(px(if cfg!(any(target_os = "android", target_os = "ios")) { 44.0 } else { 38.0 }))
            .h(px(call_ctl_px))
            .flex_shrink_0()
            .rounded(p.scaled_radius(rems(0.5)))
            .bg(bg)
            .hover(move |st| st.bg(hover_bg))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(icon)
                    .size(px(if cfg!(any(target_os = "android", target_os = "ios")) { 20.0 } else { 17.0 }))
                    .color(fg),
            );
        if let Some(cb) = on_click {
            btn = btn.on_mouse_down(MouseButton::Left, move |_, win, cx| {
                win.prevent_default();
                cx.stop_propagation();
                cb(win, cx);
            });
        }
        attach_tooltip(btn, SharedString::from(format!("tip-{id}")), tip)
    };

    let share_trigger = if scr_on {
        pill_icon_btn(
            "call-ctl-share-stop",
            Lucide::ScreenShareOff,
            "Stop Sharing Screen",
            p.live,
            p.on_accent,
            p.danger,
            Some(Box::new(move |_, cx| {
                st_scr_stop.update(cx, |s, cx| {
                    s.share_menu_anchor = None;
                    s.dispatch(Action::Voice(voice::Command::StopLive), cx);
                });
            })),
        )
        .into_any_element()
    } else {
        Popover::new("call-ctl-share-pop")
            .open(share_open)
            .side(Side::Top)
            .align(Align::Center)
            .width(px(340.0))
            .on_open_change(move |open, _, cx| {
                st_scr_toggle.update(cx, |s, cx| {
                    s.share_menu_anchor = open.then_some(CallPopoverAnchor::Stage);
                    if open {
                        s.refresh_share_sources(cx);
                    }
                    cx.notify();
                });
            })
            .trigger(pill_icon_btn(
                "call-ctl-share",
                Lucide::ScreenShare,
                "Share Screen or Window",
                if share_open { p.active } else { gpui::transparent_black() },
                p.text,
                p.hover,
                None,
            ))
            .content(build_share_menu_content(store, p, cx))
            .into_any_element()
    };

    let link_popover = Popover::new("call-ctl-link-pop")
        .open(link_open)
        .side(Side::Top)
        .align(Align::Center)
        .width(px(310.0))
        .on_open_change(move |open, _, cx| {
            st_link_toggle.update(cx, |s, cx| {
                s.call_link_anchor = open.then_some(CallPopoverAnchor::Stage);
                cx.notify();
            });
        })
        .trigger(pill_icon_btn(
            "call-ctl-link",
            Lucide::Shield,
            "Connection & E2EE Privacy Code",
            if link_open { p.active } else { gpui::transparent_black() },
            p.live,
            p.hover,
            None,
        ))
        .content(build_call_link_card_content(store, p, cx));

    let more_menu = DropdownMenu::new("call-ctl-more-menu")
        .align(Align::End)
        .trigger(pill_icon_btn(
            "call-ctl-more-btn",
            Lucide::Ellipsis,
            "More Call Options",
            gpui::transparent_black(),
            p.text,
            p.hover,
            None,
        ))
        .item(
            DropdownMenuItem::new("Show Non-Video Participants")
                .icon(if show_non_video {
                    Lucide::CheckSquare
                } else {
                    Lucide::EyeOff
                })
                .on_click(move |_, cx| {
                    st_nonvid.update(cx, |s, cx| {
                        let next = !s.layout.effective_show_non_video_participants();
                        s.layout.show_non_video_participants = Some(next);
                        s.schedule_save_layout(cx);
                        cx.notify();
                    });
                }),
        )
        .item(
            DropdownMenuItem::new("Voice & Stream Settings")
                .icon(Lucide::Settings)
                .on_click(move |_, cx| {
                    st_vsettings.update(cx, |s, cx| {
                        s.open_settings(SettingsSection::Voice, cx);
                    });
                }),
        );

    let center_cluster = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            div()
                .px_1()
                .py_1()
                .rounded(p.scaled_radius(rems(0.75)))
                .bg(p.panel)
                .border_1()
                .border_color(p.line)
                .flex()
                .items_center()
                .gap_1()
                .child(pill_icon_btn(
                    "call-ctl-mute",
                    if muted { Lucide::MicOff } else { Lucide::Mic },
                    if muted { "Unmute" } else { "Mute" },
                    if muted { p.danger.opacity(0.22) } else { gpui::transparent_black() },
                    if muted { p.danger } else { p.text },
                    p.hover,
                    Some(Box::new(move |_, cx| {
                        st_mute.update(cx, |s, cx| {
                            s.dispatch(Action::Voice(voice::Command::Mute(!muted)), cx);
                        });
                    })),
                ))
                .child(pill_icon_btn(
                    "call-ctl-deafen",
                    if deafened {
                        Lucide::VolumeX
                    } else {
                        Lucide::Headphones
                    },
                    if deafened { "Undeafen" } else { "Deafen" },
                    if deafened {
                        p.danger.opacity(0.22)
                    } else {
                        gpui::transparent_black()
                    },
                    if deafened { p.danger } else { p.text },
                    p.hover,
                    Some(Box::new(move |_, cx| {
                        st_deaf.update(cx, |s, cx| {
                            s.dispatch(Action::Voice(voice::Command::Deafen(!deafened)), cx);
                        });
                    })),
                ))
                .child(pill_icon_btn(
                    "call-ctl-cam",
                    if cam_on { Lucide::Video } else { Lucide::VideoOff },
                    if cam_phase == CameraPhase::Starting {
                        "Starting Camera..."
                    } else if cam_on {
                        "Turn Off Camera"
                    } else {
                        "Turn On Camera"
                    },
                    if cam_on { p.live } else { gpui::transparent_black() },
                    if cam_on { p.on_accent } else { p.text },
                    if cam_on { p.live.opacity(0.85) } else { p.hover },
                    Some(Box::new(move |_, cx| {
                        st_cam.update(cx, |s, cx| {
                            s.dispatch(Action::Voice(voice::Command::Video(!cam_on)), cx);
                        });
                    })),
                ))
                .when(cfg!(any(target_os = "android", target_os = "ios")), |d| {
                    d.child(pill_icon_btn(
                        "call-ctl-speaker",
                        Lucide::Volume,
                        if speaker_on {
                            "Speakerphone: On"
                        } else {
                            "Speakerphone: Off"
                        },
                        if speaker_on { p.live } else { gpui::transparent_black() },
                        if speaker_on { p.on_accent } else { p.text },
                        if speaker_on { p.live.opacity(0.85) } else { p.hover },
                        Some(Box::new(move |_, cx| {
                            st_spk.update(cx, |s, cx| {
                                s.toggle_speakerphone(cx);
                            });
                        })),
                    ))
                }),
        )
        .child(
            div()
                .px_1()
                .py_1()
                .rounded(p.scaled_radius(rems(0.75)))
                .bg(p.panel)
                .border_1()
                .border_color(p.line)
                .flex()
                .items_center()
                .gap_1()
                .child(share_trigger)
                .child(pill_icon_btn(
                    "call-ctl-activities",
                    Lucide::Rocket,
                    "Start an Activity",
                    if activities_active {
                        p.active
                    } else {
                        gpui::transparent_black()
                    },
                    if activities_active { p.accent } else { p.text },
                    p.hover,
                    Some(Box::new(move |_, cx| {
                        let rid = act_rid.clone();
                        st_act.update(cx, |s, cx| {
                            s.open_activities_modal((!rid.is_empty()).then_some(rid), cx);
                        });
                    })),
                ))
                .child(link_popover)
                .child(more_menu),
        )
        .child(attach_tooltip(
            div()
                .id("call-ctl-leave")
                .w(px(if cfg!(any(target_os = "android", target_os = "ios")) { 64.0 } else { 56.0 }))
                .h(px(if cfg!(any(target_os = "android", target_os = "ios")) { 44.0 } else { 40.0 }))
                .flex_shrink_0()
                .rounded(p.scaled_radius(rems(0.75)))
                .bg(p.danger)
                .hover(move |st| st.bg(p.danger.opacity(0.85)))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, move |_, win, cx| {
                    win.prevent_default();
                    cx.stop_propagation();
                    st_leave.update(cx, |s, cx| {
                        s.dispatch(Action::Voice(voice::Command::Leave), cx);
                    });
                })
                .child(Icon::new(Lucide::PhoneOff).size(px(18.0)).color(p.on_danger)),
            "tip-call-ctl-leave",
            "Disconnect",
        ));

    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .px_4()
        .py_1p5()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .when(!inv_rid.is_empty(), |d| {
                    d.child(pill_icon_btn(
                        "call-ctl-invite",
                        Lucide::UserPlus,
                        "Invite to Voice",
                        gpui::transparent_black(),
                        p.secondary,
                        p.hover,
                        Some(Box::new(move |_, cx| {
                            st_inv.update(cx, |s, cx| {
                                s.open_invite_for_room(&inv_rid, cx);
                            });
                        })),
                    ))
                }),
        )
        .child(center_cluster)
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(pill_icon_btn(
                    "call-ctl-popout",
                    Lucide::ExternalLink,
                    "Pop Out",
                    gpui::transparent_black(),
                    p.secondary,
                    p.hover,
                    Some(Box::new(move |_, cx| {
                        st_popout.update(cx, |s, cx| {
                            let target = s.call_focused_tile.clone();
                            s.open_stream_popout(target, cx);
                        });
                    })),
                ))
                .child(pill_icon_btn(
                    "call-ctl-fs",
                    if in_fullscreen {
                        Lucide::Minimize2
                    } else {
                        Lucide::Maximize2
                    },
                    if in_fullscreen {
                        "Exit Fullscreen"
                    } else {
                        "Fullscreen"
                    },
                    gpui::transparent_black(),
                    p.secondary,
                    p.hover,
                    Some(Box::new(move |_, cx| {
                        st_fs.update(cx, |s, cx| {
                            s.call_fullscreen = !s.call_fullscreen;
                            cx.notify();
                        });
                    })),
                )),
        )
        .into_any_element()
}

/// Interactive Screen/Window + Resolution + FPS picker matching Hushroom's `ShareMenu`.
pub fn build_share_menu_content(
    store: &Entity<HushroomStore>,
    p: &HushroomPalette,
    cx: &App,
) -> gpui::AnyElement {
    let (sources, selected_idx, res, fps, share_scroll) = {
        let s = store.read(cx);
        (
            s.share_sources.clone(),
            s.share_selected_idx,
            s.share_resolution,
            s.share_fps,
            s.share_sources_scroll.clone(),
        )
    };
    let st_ref = store.clone();
    let st_res = store.clone();
    let st_fps = store.clone();
    let st_go = store.clone();
    let st_more = store.clone();
    let chosen_source = sources.get(selected_idx).map(|s| s.source);

    let res_idx = match res {
        Resolution::P720 => 0,
        Resolution::P1080 => 1,
        Resolution::Source => 2,
    };
    let fps_idx = match fps {
        15 => 0,
        60 => 2,
        _ => 1,
    };

    let make_src_row = |ix: usize, title: String, is_window: bool| {
        let active = ix == selected_idx;
        let st_pick = store.clone();
        Pressable::new(SharedString::from(format!("share-src-row-{ix}")))
            .role(Role::ListBoxOption)
            .aria_label(title.clone())
            .selected(active)
            .state_style(
                StateStyle::new().selected(|s| s.bg(p.accent_soft).border_color(p.accent)),
            )
            .w_full()
            .px_2p5()
            .py_1p5()
            .rounded(p.scaled_radius(rems(0.375)))
            .bg(if active { p.accent_soft } else { p.panel })
            .border_1()
            .border_color(if active { p.accent } else { p.line })
            .flex()
            .items_center()
            .gap_2()
            .on_click(move |_, _, cx| {
                st_pick.update(cx, |s, cx| {
                    s.share_selected_idx = ix;
                    cx.notify();
                });
            })
            .child(
                Icon::new(if is_window {
                    Lucide::AppWindow
                } else {
                    Lucide::Monitor
                })
                .size(px(14.0))
                .color(if active { p.accent } else { p.muted }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(p.text)
                    .truncate()
                    .child(title),
            )
            .into_any_element()
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2p5()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.text)
                        .child("Share Screen or Window"),
                )
                .child(
                    Button::new("share-refresh-btn", "Refresh")
                        .size(ButtonSize::Xs)
                        .variant(ButtonVariant::Ghost)
                        .icon(Lucide::RefreshCw)
                        .on_click(move |_, _, cx| {
                            st_ref.update(cx, |s, cx| s.refresh_share_sources(cx));
                        }),
                ),
        )
        .child(if sources.is_empty() {
            div()
                .w_full()
                .p_2p5()
                .rounded(p.scaled_radius(rems(0.375)))
                .bg(p.sunken)
                .text_xs()
                .text_color(p.muted)
                .child("Default primary display will be captured (no specific windows listed yet).")
                .into_any_element()
        } else {
            let mut list_items: Vec<gpui::AnyElement> = Vec::new();
            let screens: Vec<(usize, &voice::ShareSourceInfo)> = sources
                .iter()
                .enumerate()
                .filter(|(_, src)| !src.is_window)
                .collect();
            let windows: Vec<(usize, &voice::ShareSourceInfo)> = sources
                .iter()
                .enumerate()
                .filter(|(_, src)| src.is_window)
                .collect();

            if !screens.is_empty() {
                list_items.push(
                    div()
                        .px_1()
                        .pt_0p5()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.muted)
                        .child("SCREENS")
                        .into_any_element(),
                );
                for (ix, src) in screens {
                    list_items.push(make_src_row(ix, src.title.clone(), false));
                }
            }
            if !windows.is_empty() {
                list_items.push(
                    div()
                        .px_1()
                        .pt_1()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.muted)
                        .child("WINDOWS")
                        .into_any_element(),
                );
                for (ix, src) in windows {
                    list_items.push(make_src_row(ix, src.title.clone(), true));
                }
            }

            div()
                .w_full()
                .h(px(216.0))
                .rounded(p.scaled_radius(rems(0.375)))
                .border_1()
                .border_color(p.line)
                .bg(p.sunken)
                .p_1()
                .flex()
                .flex_col()
                .child(
                    SmoothScrollViewport::new("share-sources-scroll-vp", &share_scroll)
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(list_items),
                        ),
                )
                .into_any_element()
        })
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.muted)
                        .child("Resolution"),
                )
                .child(
                    SegmentedControl::new("share-res-seg")
                        .with_control_size(ControlSize::Xs)
                        .full_width(true)
                        .selected(res_idx)
                        .item(SegmentItem::new("sr-720", "720p"))
                        .item(SegmentItem::new("sr-1080", "1080p"))
                        .item(SegmentItem::new("sr-src", "Source (Max)"))
                        .on_select(move |idx, _, cx| {
                            st_res.update(cx, |s, cx| {
                                let next = match idx {
                                    0 => Resolution::P720,
                                    2 => Resolution::Source,
                                    _ => Resolution::P1080,
                                };
                                s.share_resolution = next;
                                s.layout.share_resolution = Some(next);
                                s.schedule_save_layout(cx);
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
                        .text_size(px(11.0))
                        .text_color(p.muted)
                        .child("Frame Rate"),
                )
                .child(
                    SegmentedControl::new("share-fps-seg")
                        .with_control_size(ControlSize::Xs)
                        .full_width(true)
                        .selected(fps_idx)
                        .item(SegmentItem::new("sf-15", "15 FPS"))
                        .item(SegmentItem::new("sf-30", "30 FPS"))
                        .item(SegmentItem::new("sf-60", "60 FPS (Max)"))
                        .on_select(move |idx, _, cx| {
                            st_fps.update(cx, |s, cx| {
                                let next = match idx {
                                    0 => 15,
                                    2 => 60,
                                    _ => 30,
                                };
                                s.share_fps = next;
                                s.layout.share_fps = Some(next);
                                s.schedule_save_layout(cx);
                                cx.notify();
                            });
                        }),
                ),
        )
        .child(
            Button::new("share-go-live-btn", "Go Live")
                .size(ButtonSize::Sm)
                .variant(ButtonVariant::Default)
                .icon(Lucide::ScreenShare)
                .full_width(true)
                .on_click(move |_, _, cx| {
                    st_go.update(cx, |s, cx| {
                        s.share_menu_anchor = None;
                        let quality = s.build_stream_quality(chosen_source);
                        s.dispatch(Action::Voice(voice::Command::GoLive(quality)), cx);
                    });
                }),
        )
        .child(
            div().w_full().flex().justify_end().child(
                Button::new("share-more-settings-btn", "More Stream Settings")
                    .size(ButtonSize::Xs)
                    .variant(ButtonVariant::Ghost)
                    .icon(Lucide::Settings)
                    .on_click(move |_, _, cx| {
                        st_more.update(cx, |s, cx| {
                            s.share_menu_anchor = None;
                            s.open_settings(SettingsSection::Voice, cx);
                        });
                    }),
            ),
        )
        .into_any_element()
}

/// Connection telemetry + 30-digit MLS E2EE Voice Privacy Code card (`CallLinkCard`).
pub fn build_call_link_card_content(
    store: &Entity<HushroomStore>,
    p: &HushroomPalette,
    cx: &App,
) -> gpui::AnyElement {
    let s = store.read(cx);
    let v = &s.app.state.voice;
    let elapsed = s.call_elapsed_text();
    let stats = v.link.as_ref().map(|l| l.read()).unwrap_or_default();
    let last_ping = stats.pings.last().copied().unwrap_or(24);
    let loss_pct = stats.loss.unwrap_or(0.0);
    let qual_label = match v.link_quality {
        Quality::Fine => "Connected · Strong Signal",
        Quality::Average => "Connected · Moderate Signal",
        Quality::Bad => "Poor Connection",
        Quality::Unknown => "Measuring Connection...",
    };
    let code_raw = stats.privacy_code.unwrap_or_default();
    let code_groups = format_privacy_code_groups(&code_raw);
    let code_copy = code_raw.clone();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2p5()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(Icon::new(Lucide::Wifi).size(px(14.0)).color(p.live))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.live)
                                .child(qual_label),
                        ),
                )
                .child(
                    div()
                        .px_1p5()
                        .py(px(1.5))
                        .rounded(p.scaled_radius(rems(0.25)))
                        .bg(p.sunken)
                        .border_1()
                        .border_color(p.line)
                        .flex_shrink_0()
                        .child(
                            Text::metric(elapsed)
                                .text_size(px(11.0))
                                .weight(FontWeight::MEDIUM)
                                .color(p.muted),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .p_2()
                .rounded(p.scaled_radius(rems(0.375)))
                .bg(p.sunken)
                .border_1()
                .border_color(p.line)
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_size(px(10.5)).text_color(p.muted).child("Latency"))
                        .child(
                            Text::metric(format!("{last_ping} ms"))
                                .text_size(px(12.0))
                                .weight(FontWeight::BOLD)
                                .color(p.text),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_size(px(10.5)).text_color(p.muted).child("Packet Loss"))
                        .child(
                            Text::metric(format!("{loss_pct:.1}%"))
                                .text_size(px(12.0))
                                .weight(FontWeight::BOLD)
                                .color(p.text),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_size(px(10.5)).text_color(p.muted).child("Transport"))
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.live)
                                .child("Hushwire LiveKit SFU"),
                        ),
                ),
        )
        .when(!code_groups.is_empty(), |d| {
            d.child(
                div()
                    .w_full()
                    .p_2p5()
                    .rounded(p.scaled_radius(rems(0.375)))
                    .bg(p.sunken)
                    .border_1()
                    .border_color(p.live.opacity(0.35))
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(Icon::new(Lucide::Shield).size(px(13.0)).color(p.live))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(p.text)
                                            .child("E2EE Voice Privacy Code"),
                                    ),
                            )
                            .child(
                                Button::new("copy-e2ee-sas", "Copy")
                                    .size(ButtonSize::Xs)
                                    .variant(ButtonVariant::Ghost)
                                    .icon(Lucide::Copy)
                                    .on_click(move |_, _, cx| {
                                        copy_with_toast(
                                            "E2EE voice privacy code",
                                            code_copy.clone(),
                                            cx,
                                        );
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .grid()
                            .grid_cols(3)
                            .gap_1()
                            .children(code_groups.into_iter().map(|grp| {
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(p.scaled_radius(rems(0.25)))
                                    .bg(p.panel)
                                    .text_center()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(grp)
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(p.muted)
                            .child("Compare these 30 digits out-of-band to verify frame key agreement."),
                    ),
            )
        })
        .when_some(stats.stream, |d, st| {
            d.child(
                div()
                    .w_full()
                    .px_2()
                    .py_1p5()
                    .rounded(p.scaled_radius(rems(0.375)))
                    .bg(p.sunken)
                    .text_size(px(11.0))
                    .text_color(p.secondary)
                    .child(format!(
                        "Stream: {} · {}x{} @ {} fps ({})",
                        st.codec, st.width, st.height, st.fps, st.engine
                    )),
            )
        })
        .into_any_element()
}

/// Edge-to-edge Fullscreen Call Stage overlay (`call_fullscreen == true`).
pub fn render_fullscreen_call_portal(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let s = store.read(cx);
    if !s.call_fullscreen || !s.app.state.voice.active() {
        return div().into_any_element();
    }
    let voice_state = s.app.state.voice.clone();
    let room_id = voice_state.room.clone().unwrap_or_default();
    let focused_key = s.call_focused_tile.clone();
    let chess_open_here = s.chess_activity_open && s.chess_room_id.as_deref() == Some(room_id.as_str());
    let chess_entity = s.chess_activity.clone();
    let elapsed = s
        .room_call_elapsed_text(&room_id)
        .unwrap_or_else(|| s.call_elapsed_text());
    let p = cx.global::<HushroomPalette>().clone();
    let theme = cx.theme().clone();
    let tiles = if chess_open_here {
        Vec::new()
    } else {
        collect_stage_tiles(store, &voice_state, focused_key.as_deref(), true, false, cx)
    };
    let st_exit = store.clone();
    let stage_middle_el = if chess_open_here {
        let close_chess: Arc<dyn Fn(&mut Window, &mut App) + 'static> = Arc::new({
            let st_close = store.clone();
            move |_, cx| {
                st_close.update(cx, |s, cx| {
                    s.chess_activity_open = false;
                    cx.notify();
                });
            }
        });
        anthos_chess::render_chess_activity(&chess_entity, Some(close_chess), cx)
    } else {
        render_participant_grid(
            store,
            &tiles,
            focused_key.as_deref(),
            true,
            window,
            &p,
            &theme,
            cx,
        )
    };

    div()
        .id("call-fullscreen-portal")
        .occlude()
        .absolute()
        .inset_0()
        .bg(gpui::black())
        .flex()
        .flex_col()
        .p_3()
        .gap_2p5()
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
                        .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(p.live))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(gpui::white())
                                .child(voice_state.name.clone()),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py(px(1.5))
                                .rounded(theme.control_radius(theme.radius_sm()))
                                .bg(theme.surface_sunken())
                                .border_1()
                                .border_color(theme.border)
                                .flex_shrink_0()
                                .child(
                                    Text::metric(elapsed)
                                        .text_size(px(11.0))
                                        .weight(FontWeight::MEDIUM)
                                        .color(theme.muted_foreground),
                                ),
                        )
                        .child(Badge::new("MLS E2EE").variant(BadgeVariant::Success)),
                )
                .child(
                    Button::new("fs-call-exit", "Exit Fullscreen (Esc)")
                        .size(ButtonSize::Sm)
                        .variant(ButtonVariant::Secondary)
                        .icon(Lucide::Minimize2)
                        .on_click(move |_, _, cx| {
                            st_exit.update(cx, |s, cx| {
                                s.call_fullscreen = false;
                                cx.notify();
                            });
                        }),
                ),
        )
        .child(
            div()
                .flex_1()
                .w_full()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(stage_middle_el),
        )
        .child(render_call_controls_bar(
            store,
            &room_id,
            &voice_state,
            true,
            &p,
            cx,
        ))
        .into_any_element()
}

#[derive(Clone, Copy)]
struct PipPhysicsState {
    pos: (f32, f32),
    vel: (f32, f32),
    dragging: bool,
    drag_origin_card: (f32, f32),
    initialized: bool,
    last_tick: Instant,
}

const PIP_W: f32 = 300.0;
const PIP_H: f32 = 169.0;

fn pip_corner_target(
    corner_left: bool,
    corner_bottom: bool,
    win_w: f32,
    win_h: f32,
) -> (f32, f32) {
    let left_x = 88.0_f32;
    let right_x = (win_w - PIP_W - 20.0).max(left_x);
    let top_y = 56.0_f32;
    let bottom_y = (win_h - PIP_H - 36.0).max(top_y);
    (
        if corner_left { left_x } else { right_x },
        if corner_bottom { bottom_y } else { top_y },
    )
}

/// Floating corner Picture-in-Picture player when navigating away from a video/screen-share call.
/// Draggable across the window with underdamped corner-snapping spring bounce and hover overlay controls.
pub fn render_stream_pip(
    store: &Entity<HushroomStore>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::AnyElement {
    let (
        voice_active,
        call_fullscreen,
        open_popout,
        viewing_same_room,
        selected_is_voice,
        stage_collapsed,
        voice_state,
        focused_tile_key,
        dismissed_key,
        corner_bottom,
        corner_left,
    ) = {
        let s = store.read(cx);
        let sel_room = s.app.state.selected_room();
        let viewing_same = s.app.state.voice.room.is_some()
            && s.app.state.voice.room.as_deref() == s.app.state.selected.as_deref();
        (
            s.app.state.voice.active(),
            s.call_fullscreen,
            s.has_open_popout(cx),
            viewing_same,
            sel_room.is_some_and(|r| r.voice),
            s.call_stage_collapsed,
            s.app.state.voice.clone(),
            s.call_focused_tile.clone(),
            s.pip_dismissed_key.clone(),
            s.pip_corner_bottom,
            s.pip_corner_left,
        )
    };

    if !voice_active || call_fullscreen || open_popout {
        return div().into_any_element();
    }
    if viewing_same_room && (selected_is_voice || !stage_collapsed) {
        return div().into_any_element();
    }

    let tiles = collect_stage_tiles(store, &voice_state, None, false, true, cx);
    let picked = focused_tile_key
        .as_deref()
        .and_then(|fk| tiles.iter().find(|t| t.key == fk && t.video_frame.is_some()))
        .or_else(|| {
            tiles
                .iter()
                .find(|t| t.is_screen && !t.local && t.video_frame.is_some())
        })
        .or_else(|| tiles.iter().find(|t| t.is_screen && t.video_frame.is_some()))
        .or_else(|| tiles.iter().find(|t| t.video_frame.is_some()))
        .cloned();

    let Some(best_tile) = picked else {
        return div().into_any_element();
    };
    if dismissed_key.as_deref() == Some(best_tile.key.as_str()) {
        return div().into_any_element();
    }

    let p = cx.global::<HushroomPalette>().clone();
    let viewer_count = voice_state.participants.len().max(1);
    let vp_size = window.viewport_size();
    let win_w = f32::from(vp_size.width).max(PIP_W + 40.0);
    let win_h = f32::from(vp_size.height).max(PIP_H + 80.0);
    let target = pip_corner_target(corner_left, corner_bottom, win_w, win_h);
    let now = Instant::now();

    let pip_phys = window.use_keyed_state("pip-spring-physics", cx, |_, _| PipPhysicsState {
        pos: target,
        vel: (0.0, 0.0),
        dragging: false,
        drag_origin_card: target,
        initialized: false,
        last_tick: now,
    });

    let (pos_x, pos_y, keep_animating) = pip_phys.update(cx, |st, _| {
        if !st.initialized {
            st.pos = target;
            st.vel = (0.0, 0.0);
            st.initialized = true;
            st.last_tick = now;
            return (st.pos.0, st.pos.1, false);
        }
        if st.dragging {
            st.last_tick = now;
            return (st.pos.0, st.pos.1, false);
        }
        if motion::reduced_motion() {
            st.pos = target;
            st.vel = (0.0, 0.0);
            st.last_tick = now;
            return (st.pos.0, st.pos.1, false);
        }
        let dt = now.saturating_duration_since(st.last_tick).as_secs_f32();
        st.last_tick = now;
        let (next_pos, next_vel, active) = step_pip_spring(st.pos, st.vel, target, dt);
        st.pos = next_pos;
        st.vel = next_vel;
        (st.pos.0, st.pos.1, active)
    });
    if keep_animating {
        window.request_animation_frame();
    }

    let phys_start = pip_phys.clone();
    let phys_move = pip_phys.clone();
    let phys_end = pip_phys;
    let st_snap = store.clone();

    let st_open = store.clone();
    let st_popout = store.clone();
    let st_stop = store.clone();
    let focus_key = best_tile.key.clone();
    let focus_key_pop = best_tile.key.clone();
    let focus_key_stop = best_tile.key.clone();
    let stop_is_screen = best_tile.is_screen;

    let channel_name = if voice_state.name.trim().is_empty() {
        "Voice Channel".to_owned()
    } else {
        voice_state.name.clone()
    };

    let video_surface = match best_tile.video_frame {
        Some(ri) => render_video_canvas(ri, gpui::ObjectFit::Contain),
        None => div().size_full().bg(gpui::black()).into_any_element(),
    };

    let draggable_video = PointerDrag::new("pip-video-drag", div().size_full().child(video_surface))
        .axis(DragAxis::Both)
        .on_drag_start(move |_, _, cx| {
            phys_start.update(cx, |st, _| {
                st.dragging = true;
                st.drag_origin_card = st.pos;
                st.vel = (0.0, 0.0);
            });
        })
        .on_drag_move(move |frame, window, cx| {
            let vp = window.viewport_size();
            let max_x = (f32::from(vp.width) - PIP_W - 16.0).max(16.0);
            let max_y = (f32::from(vp.height) - PIP_H - 16.0).max(40.0);
            let total_dx = f32::from(frame.position.x - frame.start_position.x);
            let total_dy = f32::from(frame.position.y - frame.start_position.y);
            let dvx = f32::from(frame.delta.x) * 60.0;
            let dvy = f32::from(frame.delta.y) * 60.0;
            phys_move.update(cx, |st, cx| {
                st.pos = (
                    (st.drag_origin_card.0 + total_dx).clamp(16.0, max_x),
                    (st.drag_origin_card.1 + total_dy).clamp(40.0, max_y),
                );
                st.vel = (dvx.clamp(-1400.0, 1400.0), dvy.clamp(-1400.0, 1400.0));
                st.last_tick = Instant::now();
                cx.notify();
            });
        })
        .on_drag_end(move |window, cx| {
            let vp = window.viewport_size();
            let vw = f32::from(vp.width).max(PIP_W + 40.0);
            let vh = f32::from(vp.height).max(PIP_H + 80.0);
            let (left, bottom) = phys_end.update(cx, |st, cx| {
                st.dragging = false;
                st.last_tick = Instant::now();
                let proj_x = st.pos.0 + st.vel.0 * 0.14;
                let proj_y = st.pos.1 + st.vel.1 * 0.14;
                let left = (proj_x + PIP_W * 0.5) < (vw * 0.5);
                let bottom = (proj_y + PIP_H * 0.5) >= (vh * 0.5);
                cx.notify();
                (left, bottom)
            });
            st_snap.update(cx, |s, cx| {
                s.pip_corner_left = left;
                s.pip_corner_bottom = bottom;
                cx.notify();
            });
        });

    div()
        .id("call-stream-pip")
        .group("pip-hover-grp")
        .occlude()
        .absolute()
        .top(px(pos_y))
        .left(px(pos_x))
        .w(px(PIP_W))
        .h(px(PIP_H))
        .rounded(p.scaled_radius(rems(0.75)))
        .overflow_hidden()
        .bg(gpui::black())
        .border_2()
        .border_color(if best_tile.speaking { p.live } else { p.line })
        .shadow_2xl()
        // Base draggable video layer
        .child(div().size_full().child(draggable_video))
        // Visual hover scrim strips (top & bottom)
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(34.0))
                .bg(hsla(0.0, 0.0, 0.0, 0.58))
                .invisible()
                .group_hover("pip-hover-grp", |st| st.visible()),
        )
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(38.0))
                .px_2p5()
                .pb_1p5()
                .bg(hsla(0.0, 0.0, 0.0, 0.65))
                .flex()
                .items_end()
                .invisible()
                .group_hover("pip-hover-grp", |st| st.visible())
                .child(
                    div()
                        .max_w(px(145.0))
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(gpui::white())
                        .truncate()
                        .child(best_tile.streamer_name),
                ),
        )
        // Top-left interactive channel return link (hover underlines, click returns to channel)
        .child(
            div()
                .id("pip-channel-return")
                .group("pip-ret-link")
                .absolute()
                .top_1p5()
                .left_2()
                .max_w(px(230.0))
                .px_1()
                .py_0p5()
                .rounded(p.scaled_radius(rems(0.25)))
                .invisible()
                .group_hover("pip-hover-grp", |st| st.visible())
                .flex()
                .items_center()
                .gap_1()
                .hover(|st| st.bg(hsla(0.0, 0.0, 1.0, 0.12)))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    st_open.update(cx, |s, cx| {
                        s.call_stage_collapsed = false;
                        s.call_focused_tile = Some(focus_key.clone());
                        s.dispatch(Action::GoToCall, cx);
                    });
                })
                .child(Icon::new(Lucide::ArrowLeft).size(px(13.5)).color(gpui::white()))
                .child(Icon::new(Lucide::Volume2).size(px(12.5)).color(p.live))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::white())
                        .truncate()
                        .group_hover("pip-ret-link", |st| st.underline())
                        .child(channel_name),
                ),
        )
        // Bottom-right interactive controls (viewer count, Pop Out, Stop Watching)
        .child(
            div()
                .absolute()
                .bottom_1p5()
                .right_2()
                .invisible()
                .group_hover("pip-hover-grp", |st| st.visible())
                .flex()
                .items_center()
                .gap_1p5()
                .child(attach_tooltip(
                    div()
                        .id("pip-viewer-count")
                        .px_1p5()
                        .h(px(24.0))
                        .rounded(p.scaled_radius(rems(0.375)))
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(Icon::new(Lucide::Eye).size(px(13.5)).color(gpui::white()))
                        .child(
                            Text::metric(viewer_count.to_string())
                                .text_size(px(12.0))
                                .weight(FontWeight::SEMIBOLD)
                                .color(gpui::white()),
                        ),
                    "tip-pip-viewers",
                    "Participants in call",
                ))
                .child(attach_tooltip(
                    div()
                        .id("pip-popout-btn")
                        .w(px(if cfg!(any(target_os = "android", target_os = "ios")) { 36.0 } else { 26.0 }))
                        .h(px(if cfg!(any(target_os = "android", target_os = "ios")) { 36.0 } else { 24.0 }))
                        .rounded(p.scaled_radius(rems(0.375)))
                        .bg(hsla(0.0, 0.0, 1.0, 0.14))
                        .hover(|st| st.bg(hsla(0.0, 0.0, 1.0, 0.28)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            st_popout.update(cx, |s, cx| {
                                s.open_stream_popout(Some(focus_key_pop.clone()), cx);
                            });
                        })
                        .child(Icon::new(Lucide::ExternalLink).size(px(14.0)).color(gpui::white())),
                    "tip-pip-popout",
                    "Pop Out",
                ))
                .child(attach_tooltip(
                    div()
                        .id("pip-stop-watching-btn")
                        .w(px(if cfg!(any(target_os = "android", target_os = "ios")) { 36.0 } else { 26.0 }))
                        .h(px(if cfg!(any(target_os = "android", target_os = "ios")) { 36.0 } else { 24.0 }))
                        .rounded(p.scaled_radius(rems(0.375)))
                        .bg(hsla(0.0, 0.0, 0.94, 0.92))
                        .hover(|st| st.bg(gpui::white()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            st_stop.update(cx, |s, cx| {
                                if stop_is_screen {
                                    s.stop_watching_stream(&focus_key_stop, cx);
                                } else {
                                    s.pip_dismissed_key = Some(focus_key_stop.clone());
                                    cx.notify();
                                }
                            });
                        })
                        .child(
                            Icon::new(Lucide::ScreenShareOff)
                                .size(px(14.0))
                                .color(gpui::black()),
                        ),
                    "tip-pip-stop-watch",
                    "Stop Watching",
                )),
        )
        .into_any_element()
}

/// Standalone Pop-Out Stream Player window (`Pop Out`), maintaining its own GPU texture
/// eviction on its dedicated `Window` while staying live-synced to `HushroomStore`.
pub struct StreamPopoutView {
    store: Entity<HushroomStore>,
    seen_frame: Option<Arc<RenderImage>>,
}

impl StreamPopoutView {
    pub fn new(store: Entity<HushroomStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let store_close = store.clone();
        window.on_window_should_close(cx, move |_, cx| {
            let sc = store_close.clone();
            cx.defer(move |app| {
                let _ = sc.update(app, |s, cx| {
                    s.popout_window = None;
                    s.popout_opening = false;
                    cx.notify();
                });
            });
            true
        });
        Self {
            store,
            seen_frame: None,
        }
    }
}

impl Render for StreamPopoutView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = self.store.read(cx).layout.clone();
        crate::ui::theme::apply_layout_globals(&layout, cx);
        let p = cx.global::<HushroomPalette>().clone();

        let (voice_state, target_key, room_id, elapsed) = {
            let s = self.store.read(cx);
            let v = s.app.state.voice.clone();
            let rid = v.room.clone().unwrap_or_default();
            let elapsed = s
                .room_call_elapsed_text(&rid)
                .unwrap_or_else(|| s.call_elapsed_text());
            (v, s.popout_target_tile.clone(), rid, elapsed)
        };

        if !voice_state.active() {
            if let Some(prev) = self.seen_frame.take() {
                let _ = window.drop_image(prev);
            }
            let st_close = self.store.clone();
            return div()
                .size_full()
                .bg(gpui::black())
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(
                    div()
                        .text_sm()
                        .text_color(gpui::white())
                        .child("Call ended"),
                )
                .child(
                    Button::new("popout-close-btn", "Close Window")
                        .size(ButtonSize::Sm)
                        .variant(ButtonVariant::Secondary)
                        .on_click(move |_, win, cx| {
                            st_close.update(cx, |s, _| s.popout_window = None);
                            win.remove_window();
                        }),
                )
                .into_any_element();
        }

        let tiles = collect_stage_tiles(&self.store, &voice_state, None, true, false, cx);
        let picked = target_key
            .as_deref()
            .and_then(|tk| tiles.iter().find(|t| t.key == tk))
            .or_else(|| tiles.iter().find(|t| t.is_screen && t.video_frame.is_some()))
            .or_else(|| tiles.iter().find(|t| t.video_frame.is_some()))
            .or_else(|| tiles.first())
            .cloned();

        let next_frame = picked.as_ref().and_then(|t| t.video_frame.clone());
        match (&self.seen_frame, &next_frame) {
            (Some(prev), Some(next)) if prev.id != next.id => {
                let prev_cl = prev.clone();
                let _ = window.drop_image(prev_cl);
                self.seen_frame = Some(next.clone());
            }
            (Some(prev), None) => {
                let prev_cl = prev.clone();
                let _ = window.drop_image(prev_cl);
                self.seen_frame = None;
            }
            (None, Some(next)) => {
                self.seen_frame = Some(next.clone());
            }
            _ => {}
        }

        let muted = voice_state.muted;
        let cam_on = voice_state.camera_phase != CameraPhase::Off;
        let st_ret = self.store.clone();
        let st_mute = self.store.clone();
        let st_cam = self.store.clone();
        let st_dock = self.store.clone();
        let st_leave = self.store.clone();
        let tile_title = picked
            .as_ref()
            .map(|t| t.title.clone())
            .unwrap_or_else(|| voice_state.name.clone());
        let focus_ret_key = picked.as_ref().map(|t| t.key.clone());

        let center_media = match next_frame {
            Some(ri) => render_video_canvas(ri, gpui::ObjectFit::Contain),
            None => {
                let av = picked.as_ref().and_then(|t| t.avatar_img.clone());
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(render_avatar(av, &tile_title, 84.0, None, None, gpui::black(), &p))
                    .child(
                        div()
                            .text_sm()
                            .text_color(gpui::white().opacity(0.85))
                            .child(tile_title.clone()),
                    )
                    .into_any_element()
            }
        };

        let _ = room_id;

        div()
            .id("popout-stream-window")
            .group("popout-win-grp")
            .relative()
            .size_full()
            .bg(gpui::black())
            .flex()
            .flex_col()
            .child(div().flex_1().size_full().min_h_0().child(center_media))
            // Top hover header bar
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(40.0))
                    .px_3()
                    .bg(hsla(0.0, 0.0, 0.0, 0.64))
                    .invisible()
                    .group_hover("popout-win-grp", |st| st.visible())
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("popout-return-btn", format!("<- {}", voice_state.name))
                                    .size(ButtonSize::Xs)
                                    .variant(ButtonVariant::Ghost)
                                    .on_click(move |_, win, cx| {
                                        st_ret.update(cx, |s, cx| {
                                            s.popout_window = None;
                                            s.call_stage_collapsed = false;
                                            s.call_focused_tile = focus_ret_key.clone();
                                            s.dispatch(Action::GoToCall, cx);
                                        });
                                        win.remove_window();
                                    }),
                            )
                            .child(
                                Text::metric(elapsed)
                                    .text_size(px(12.0))
                                    .weight(FontWeight::SEMIBOLD)
                                    .color(p.live),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(gpui::white().opacity(0.85))
                            .child(tile_title),
                    ),
            )
            // Bottom hover controls bar
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .py_2()
                    .px_3()
                    .bg(hsla(0.0, 0.0, 0.0, 0.68))
                    .invisible()
                    .group_hover("popout-win-grp", |st| st.visible())
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        Button::new("popout-mute-btn", if muted { "Unmute" } else { "Mute" })
                            .size(ButtonSize::Xs)
                            .variant(if muted {
                                ButtonVariant::Destructive
                            } else {
                                ButtonVariant::Secondary
                            })
                            .icon(if muted { Lucide::MicOff } else { Lucide::Mic })
                            .on_click(move |_, _, cx| {
                                st_mute.update(cx, |s, cx| {
                                    s.dispatch(Action::Voice(voice::Command::Mute(!muted)), cx);
                                });
                            }),
                    )
                    .child(
                        Button::new("popout-cam-btn", if cam_on { "Cam Off" } else { "Cam On" })
                            .size(ButtonSize::Xs)
                            .variant(if cam_on {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Secondary
                            })
                            .icon(if cam_on { Lucide::Video } else { Lucide::VideoOff })
                            .on_click(move |_, _, cx| {
                                st_cam.update(cx, |s, cx| {
                                    s.dispatch(Action::Voice(voice::Command::Video(!cam_on)), cx);
                                });
                            }),
                    )
                    .child(
                        Button::new("popout-dock-pip-btn", "Dock to PiP")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Secondary)
                            .icon(Lucide::PictureInPicture2)
                            .on_click(move |_, win, cx| {
                                st_dock.update(cx, |s, cx| {
                                    s.popout_window = None;
                                    s.pip_dismissed_key = None;
                                    cx.notify();
                                });
                                win.remove_window();
                            }),
                    )
                    .child(
                        Button::new("popout-leave-btn", "Disconnect")
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Destructive)
                            .icon(Lucide::PhoneOff)
                            .on_click(move |_, win, cx| {
                                st_leave.update(cx, |s, cx| {
                                    s.popout_window = None;
                                    s.dispatch(Action::Voice(voice::Command::Leave), cx);
                                });
                                win.remove_window();
                            }),
                    ),
            )
            .into_any_element()
    }
}

/// Floating Incoming Call banner when another room is ringing (`room.incoming == true`).
pub fn render_incoming_call_banner(
    store: &Entity<HushroomStore>,
    cx: &App,
) -> gpui::AnyElement {
    let incoming_room = {
        let s = store.read(cx);
        s.app
            .state
            .rooms
            .iter()
            .find(|r| r.incoming && s.app.state.voice.room.as_deref() != Some(r.id.as_str()))
            .cloned()
    };
    let Some(room) = incoming_room else {
        return div().into_any_element();
    };
    let p = cx.global::<HushroomPalette>().clone();
    let avatar_img = room
        .avatar
        .as_deref()
        .and_then(|u| store.read(cx).images.get_or_queue(u, &store.read(cx).app.state.pictures));

    let st_acc = store.clone();
    let st_dec = store.clone();
    let rid_acc = room.id.clone();
    let rid_dec = room.id.clone();

    div()
        .id("incoming-call-card")
        .occlude()
        .absolute()
        .top(px(52.0))
        .right(px(20.0))
        .w(px(300.0))
        .p_3()
        .rounded(p.scaled_radius(rems(0.75)))
        .bg(p.panel)
        .border_2()
        .border_color(p.live)
        .shadow_2xl()
        .flex()
        .flex_col()
        .gap_2p5()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2p5()
                .child(render_avatar(
                    avatar_img,
                    &room.name,
                    42.0,
                    None,
                    room.presence,
                    p.panel,
                    &p,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.live)
                                .child("Incoming E2EE Call"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.text)
                                .truncate()
                                .child(room.name.clone()),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new("incoming-decline-btn", "Decline")
                        .size(ButtonSize::Sm)
                        .variant(ButtonVariant::Destructive)
                        .icon(Lucide::PhoneOff)
                        .flex_1()
                        .on_click(move |_, _, cx| {
                            st_dec.update(cx, |s, cx| {
                                s.dispatch(Action::DeclineCall(rid_dec.clone()), cx);
                            });
                        }),
                )
                .child(
                    Button::new("incoming-accept-btn", "Join Call")
                        .size(ButtonSize::Sm)
                        .variant(ButtonVariant::Default)
                        .icon(Lucide::Phone)
                        .flex_1()
                        .on_click(move |_, _, cx| {
                            st_acc.update(cx, |s, cx| {
                                s.dispatch(Action::AcceptCall(rid_acc.clone()), cx);
                            });
                        }),
                ),
        )
        .into_any_element()
}
