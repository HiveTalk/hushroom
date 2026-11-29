//! Conversation turn layout & structured rich-text renderer matching `shadcn/ui` v4 (`registry/new-york-v4/ui/message.tsx`).

mod markdown;

pub use markdown::{parse_inline_markdown, ChatMarkdown};

use anthos_core::{refine_style, ActiveTheme};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, FontWeight, IntoElement, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

use crate::avatar::Avatar;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MessageAlign {
    #[default]
    Start,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerPresence {
    Online,
    Idle,
    Offline,
}

/// Avatar badge with optional live peer presence indicator dot.
#[derive(IntoElement)]
pub struct MessageAvatar {
    initials: SharedString,
    presence: Option<PeerPresence>,
    style: StyleRefinement,
}

impl MessageAvatar {
    pub fn new(initials: impl Into<SharedString>) -> Self {
        Self {
            initials: initials.into(),
            presence: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn presence(mut self, status: PeerPresence) -> Self {
        self.presence = Some(status);
        self
    }
}

impl Styled for MessageAvatar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for MessageAvatar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let dot = self.presence.map(|p| {
            let c = match p {
                PeerPresence::Online => theme.chart[1],
                PeerPresence::Idle => theme.chart[2],
                PeerPresence::Offline => theme.muted_foreground,
            };
            div()
                .absolute()
                .bottom(px(-1.0))
                .right(px(-1.0))
                .size(px(9.0))
                .rounded(theme.radius_full())
                .border_2()
                .border_color(theme.background)
                .bg(c)
        });

        let root = div()
            .relative()
            .flex_shrink_0()
            .size_9()
            .child(Avatar::new(self.initials))
            .children(dot);

        refine_style(root, &self.style)
    }
}

#[derive(IntoElement)]
pub struct Message {
    id: ElementId,
    align: MessageAlign,
    avatar: Option<AnyElement>,
    author: Option<SharedString>,
    timestamp: Option<SharedString>,
    badge: Option<AnyElement>,
    children: Vec<AnyElement>,
    footer: Option<AnyElement>,
    style: StyleRefinement,
}

impl Message {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            align: MessageAlign::Start,
            avatar: None,
            author: None,
            timestamp: None,
            badge: None,
            children: Vec::new(),
            footer: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn align(mut self, align: MessageAlign) -> Self {
        self.align = align;
        self
    }

    pub fn avatar(mut self, avatar: impl IntoElement) -> Self {
        self.avatar = Some(avatar.into_any_element());
        self
    }

    pub fn header(
        mut self,
        author: impl Into<SharedString>,
        timestamp: impl Into<SharedString>,
    ) -> Self {
        self.author = Some(author.into());
        let ts = timestamp.into();
        if !ts.is_empty() {
            self.timestamp = Some(ts);
        }
        self
    }

    pub fn badge(mut self, badge: impl IntoElement) -> Self {
        self.badge = Some(badge.into_any_element());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }
}

impl ParentElement for Message {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for Message {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Message {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let is_end = self.align == MessageAlign::End;

        let header_row = (self.author.is_some() || self.timestamp.is_some() || self.badge.is_some())
            .then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .children(self.author.map(|a| {
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(a)
                    }))
                    .children(self.badge)
                    .children(self.timestamp.map(|ts| {
                        div().text_color(theme.muted_foreground).child(ts)
                    }))
            });

        let content_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1p5()
            .when(is_end, |d| d.items_end())
            .when(!is_end, |d| d.items_start())
            .children(header_row)
            .children(self.children)
            .children(self.footer);

        let mut row = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .items_start()
            .gap_3();

        if is_end {
            row = row.justify_end().child(content_col).children(self.avatar);
        } else {
            row = row.children(self.avatar).child(content_col);
        }

        refine_style(row, &self.style)
    }
}

#[derive(IntoElement, Default)]
pub struct MessageGroup {
    messages: Vec<AnyElement>,
    style: StyleRefinement,
}

impl MessageGroup {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn message(mut self, msg: impl IntoElement) -> Self {
        self.messages.push(msg.into_any_element());
        self
    }

    pub fn messages(mut self, msgs: impl IntoIterator<Item = impl IntoElement>) -> Self {
        for m in msgs {
            self.messages.push(m.into_any_element());
        }
        self
    }
}

impl ParentElement for MessageGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.messages.extend(elements);
    }
}

impl Styled for MessageGroup {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for MessageGroup {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let root = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_5()
            .children(self.messages);

        refine_style(root, &self.style)
    }
}
