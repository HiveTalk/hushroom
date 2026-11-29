use anthos_core::{refine_style, ActiveTheme, Sizable, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, Controllable};
use anthos_text::{Input, InputState};
use gpui::{
    div, prelude::*, px, App, FontWeight, IntoElement, MouseButton, RenderOnce, SharedString,
    Window,
};

use crate::button::{Button, ButtonVariant};

use super::{remove_tag_at, try_append_tag, TagInput};

impl RenderOnce for TagInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let max_tags = self.max_tags;
        let disabled = self.disabled;
        let on_add = self.on_add.clone();
        let on_remove = self.on_remove.clone();

        let tags_ctrl = Controllable::new(
            slot_id(&self.id, "tags"),
            self.on_change.is_some().then(|| self.tags.clone()),
            self.tags,
            window,
            cx,
        );
        let current_tags = tags_ctrl.get();
        let emit_change = tags_ctrl.emitter(self.on_change);
        let at_limit = max_tags.is_some_and(|m| current_tags.len() >= m);

        let draft_state =
            window.use_keyed_state(slot_id(&self.id, "draft"), cx, |_, cx| InputState::new(cx));

        let chips = current_tags
            .iter()
            .enumerate()
            .map(|(idx, tag)| {
                let tags_snapshot = current_tags.clone();
                let emit_rm = emit_change.clone();
                let on_rm = on_remove.clone();
                div()
                    .id(child_id(&self.id, "chip", idx))
                    .h(px(24.0))
                    .pl_2p5()
                    .pr_1()
                    .rounded(theme.radius_sm())
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.secondary_foreground)
                    .child(tag.clone())
                    .child(
                        div()
                            .id(child_id(&self.id, "rm", idx))
                            .size(px(16.0))
                            .rounded(theme.radius_xs())
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!disabled, |d| {
                                d
                                    .hover(|s| s.bg(theme.accent).text_color(theme.foreground))
                                    .on_mouse_down(MouseButton::Left, move |_, win, app| {
                                        app.stop_propagation();
                                        if let Some((removed, next)) =
                                            remove_tag_at(&tags_snapshot, idx)
                                        {
                                            if let Some(cb) = on_rm.as_ref() {
                                                cb(removed, win, app);
                                            }
                                            emit_rm(next, win, app);
                                        }
                                    })
                            })
                            .child(
                                Icon::new(Lucide::X)
                                    .size(px(11.0))
                                    .color(theme.muted_foreground),
                            ),
                    )
            })
            .collect::<Vec<_>>();

        let tags_for_submit = current_tags.clone();
        let emit_submit = emit_change.clone();
        let add_submit = on_add.clone();
        let draft_submit = draft_state.clone();

        let tags_for_btn = current_tags.clone();
        let emit_btn = emit_change.clone();
        let add_btn = on_add.clone();
        let draft_btn = draft_state.clone();

        let available_suggestions: Vec<SharedString> = self
            .suggestions
            .into_iter()
            .filter(|cand| {
                !current_tags
                    .iter()
                    .any(|t| t.as_ref().eq_ignore_ascii_case(cand.as_ref()))
            })
            .collect();

        let suggestion_pills = available_suggestions
            .iter()
            .enumerate()
            .map(|(idx, sug)| {
                let cand = sug.clone();
                let tags_snap = current_tags.clone();
                let emit_sug = emit_change.clone();
                let add_sug = on_add.clone();
                let can_pick = !disabled && !at_limit;
                div()
                    .id(child_id(&self.id, "sug", idx))
                    .h(px(22.0))
                    .px_2()
                    .rounded(theme.radius_sm())
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.muted.opacity(0.45))
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .when(can_pick, |d| {
                        d
                            .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                            .on_mouse_down(MouseButton::Left, move |_, win, app| {
                                app.stop_propagation();
                                if let Some((added, next)) =
                                    try_append_tag(&tags_snap, cand.as_ref(), max_tags)
                                {
                                    if let Some(cb) = add_sug.as_ref() {
                                        cb(added, win, app);
                                    }
                                    emit_sug(next, win, app);
                                }
                            })
                    })
                    .when(!can_pick, |d| d.opacity(0.45).cursor_not_allowed())
                    .child(
                        Icon::new(Lucide::Plus)
                            .size(px(10.0))
                            .color(theme.muted_foreground),
                    )
                    .child(sug.clone())
            })
            .collect::<Vec<_>>();

        let root = div()
            .id(self.id.clone())
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .disabled_style(disabled)
            .child(
                div()
                    .w_full()
                    .p_2p5()
                    .rounded(theme.radius_md())
                    .border_1()
                    .border_color(theme.input)
                    .bg(theme.background)
                    .elevation_xs()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(!current_tags.is_empty(), |d| {
                        d.child(div().flex().flex_wrap().items_center().gap_1p5().children(chips))
                    })
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div().flex_1().min_w(px(120.0)).child(
                                    Input::new(slot_id(&self.id, "input"))
                                        .state(&draft_state)
                                        .with_control_size(self.size)
                                        .placeholder(self.placeholder)
                                        .disabled(disabled || at_limit)
                                        .on_submit(move |raw, win, app| {
                                            if let Some((added, next)) =
                                                try_append_tag(&tags_for_submit, &raw, max_tags)
                                            {
                                                draft_submit
                                                    .update(app, |s, cx| s.set_content("", cx));
                                                if let Some(cb) = add_submit.as_ref() {
                                                    cb(added, win, app);
                                                }
                                                emit_submit(next, win, app);
                                            }
                                        }),
                                ),
                            )
                            .child(
                                Button::new(slot_id(&self.id, "add"), "Add")
                                    .icon(Lucide::Plus)
                                    .variant(ButtonVariant::Secondary)
                                    .with_control_size(self.size)
                                    .disabled(disabled || at_limit)
                                    .on_click(move |_, win, app| {
                                        let raw = draft_btn.read(app).content.to_string();
                                        if let Some((added, next)) =
                                            try_append_tag(&tags_for_btn, &raw, max_tags)
                                        {
                                            draft_btn.update(app, |s, cx| s.set_content("", cx));
                                            if let Some(cb) = add_btn.as_ref() {
                                                cb(added, win, app);
                                            }
                                            emit_btn(next, win, app);
                                        }
                                    }),
                            ),
                    )
                    .when_some(max_tags, |d, limit| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!("{} / {} tags", current_tags.len(), limit)),
                        )
                    }),
            )
            .when(!available_suggestions.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .children(suggestion_pills),
                )
            });

        refine_style(root, &self.style)
    }
}
