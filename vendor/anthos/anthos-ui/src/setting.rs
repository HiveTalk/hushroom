use std::rc::Rc;

use anthos_core::{
    refine_style, ActiveTheme, Disableable, StyledExt as _,
};
use anthos_icons::{Icon, Lucide};
use gpui::{
    div, prelude::*, px, AnyElement, App, Axis, ClickEvent, ElementId, FontWeight, IntoElement,
    RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

use crate::{Button, ButtonSize, ButtonVariant, GroupBox, GroupBoxVariant};

/// Single setting row pairing title + optional description with a control widget.
#[derive(IntoElement)]
pub struct SettingItem {
    style: StyleRefinement,
    title: Option<SharedString>,
    description: Option<SharedString>,
    control: Option<AnyElement>,
    layout: Axis,
    disabled: bool,
}

impl SettingItem {
    /// Creates a horizontal setting item pairing `title` on the left with `control` on the right.
    pub fn new(title: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self {
            style: StyleRefinement::default(),
            title: Some(title.into()),
            description: None,
            control: Some(control.into_any_element()),
            layout: Axis::Horizontal,
            disabled: false,
        }
    }

    /// Creates a custom full-width setting item rendering an arbitrary element.
    pub fn custom(element: impl IntoElement) -> Self {
        Self {
            style: StyleRefinement::default(),
            title: None,
            description: None,
            control: Some(element.into_any_element()),
            layout: Axis::Vertical,
            disabled: false,
        }
    }

    /// Sets explanatory helper text below the setting title.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Arranges title/description and control side-by-side (`Horizontal`) or stacked (`Vertical`).
    pub fn layout(mut self, layout: Axis) -> Self {
        self.layout = layout;
        self
    }

    /// Visually dims the setting row when inactive.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Styled for SettingItem {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Disableable for SettingItem {
    fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for SettingItem {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let is_vertical = self.layout == Axis::Vertical;

        let text_block = self.title.map(|t| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(t),
                )
                .when_some(self.description, |d, desc| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(desc),
                    )
                })
        });

        let root = div()
            .w_full()
            .min_w_0()
            .py_2p5()
            .flex()
            .when(is_vertical, |d| d.flex_col().gap_2p5())
            .when(!is_vertical, |d| {
                d.items_center().justify_between().gap_4()
            })
            .disabled_style(self.disabled)
            .when_some(text_block, |d, tb| d.child(tb))
            .when_some(self.control, |d, ctrl| {
                d.child(
                    div()
                        .min_w_0()
                        .when(is_vertical, |c| c.w_full())
                        .when(!is_vertical, |c| c.flex_shrink_0().max_w(gpui::relative(0.62)))
                        .child(ctrl),
                )
            });

        refine_style(root, &self.style)
    }
}

/// Framed group of related [`SettingItem`] entries inside a [`SettingPage`].
#[derive(IntoElement)]
pub struct SettingGroup {
    style: StyleRefinement,
    title: Option<SharedString>,
    description: Option<SharedString>,
    footer: Option<SharedString>,
    variant: GroupBoxVariant,
    items: Vec<SettingItem>,
}

impl SettingGroup {
    /// Creates an outlined setting group.
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            title: None,
            description: None,
            footer: None,
            variant: GroupBoxVariant::Outline,
            items: Vec::new(),
        }
    }

    /// Sets the group title above the box.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets descriptive text below the group title.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Sets supporting footer copy beneath the group surface.
    pub fn footer(mut self, footer: impl Into<SharedString>) -> Self {
        self.footer = Some(footer.into());
        self
    }

    /// Overrides the container [`GroupBoxVariant`].
    pub fn variant(mut self, variant: GroupBoxVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Appends one [`SettingItem`].
    pub fn item(mut self, item: SettingItem) -> Self {
        self.items.push(item);
        self
    }

    /// Appends multiple [`SettingItem`] entries.
    pub fn items(mut self, items: impl IntoIterator<Item = SettingItem>) -> Self {
        self.items.extend(items);
        self
    }
}

impl Default for SettingGroup {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for SettingGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SettingGroup {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.items.len();

        let mut gbox = GroupBox::new()
            .variant(self.variant)
            .content_style(|s| s.gap_0().py_1());

        if let Some(t) = self.title {
            gbox = gbox.title(t);
        }
        if let Some(d) = self.description {
            gbox = gbox.description(d);
        }
        if let Some(f) = self.footer {
            gbox = gbox.footer(f);
        }

        for (idx, item) in self.items.into_iter().enumerate() {
            let is_last = idx + 1 == count;
            let row = div()
                .w_full()
                .min_w_0()
                .when(!is_last, |d| {
                    let border = theme.effective_border();
                    d.border_b_1().border_color(border.opacity(border.a * 0.65))
                })
                .child(item);
            gbox = gbox.child(row);
        }

        refine_style(div().w_full().min_w_0().child(gbox), &self.style)
    }
}

type ResetHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Complete settings page header and stacked [`SettingGroup`] sections with optional reset action.
#[derive(IntoElement)]
pub struct SettingPage {
    id: ElementId,
    style: StyleRefinement,
    title: SharedString,
    description: Option<SharedString>,
    icon: Option<Lucide>,
    action: Option<AnyElement>,
    reset_label: SharedString,
    on_reset: Option<ResetHandler>,
    groups: Vec<SettingGroup>,
}

impl SettingPage {
    /// Creates a new settings page anchored to `id` with a title heading.
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            title: title.into(),
            description: None,
            icon: None,
            action: None,
            reset_label: SharedString::from("Reset"),
            on_reset: None,
            groups: Vec::new(),
        }
    }

    /// Sets the subtitle copy under the page heading.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Displays an icon beside the page title.
    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Places a custom action element on the trailing side of the header.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }

    /// Adds a reset button to the header that invokes `f`.
    pub fn on_reset<F>(mut self, f: F) -> Self
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        self.on_reset = Some(Rc::new(f));
        self
    }

    /// Overrides the label on the reset button (default `"Reset"`).
    pub fn reset_label(mut self, label: impl Into<SharedString>) -> Self {
        self.reset_label = label.into();
        self
    }

    /// Appends a [`SettingGroup`] section to the page.
    pub fn group(mut self, group: SettingGroup) -> Self {
        self.groups.push(group);
        self
    }

    /// Appends multiple [`SettingGroup`] sections.
    pub fn groups(mut self, groups: impl IntoIterator<Item = SettingGroup>) -> Self {
        self.groups.extend(groups);
        self
    }
}

impl Styled for SettingPage {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SettingPage {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let reset_id = anthos_primitives::slot_id(&self.id, "reset");

        let header = div()
            .w_full()
            .min_w_0()
            .pb_3()
            .border_b_1()
            .border_color(theme.effective_border())
            .flex()
            .items_start()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when_some(self.icon, |d, ic| {
                                d.child(Icon::new(ic).size(px(18.0)).color(theme.foreground))
                            })
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(self.title),
                            ),
                    )
                    .when_some(self.description, |d, desc| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(desc),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .when_some(self.action, |d, act| d.child(act))
                    .when_some(self.on_reset, |d, cb| {
                        d.child(
                            Button::new(reset_id, self.reset_label)
                                .variant(ButtonVariant::Outline)
                                .size(ButtonSize::Sm)
                                .icon(Lucide::RotateCcw)
                                .on_click(move |ev, window, cx| cb(ev, window, cx)),
                        )
                    }),
            );

        let root = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_5()
            .child(header)
            .children(self.groups);

        refine_style(root, &self.style)
    }
}
