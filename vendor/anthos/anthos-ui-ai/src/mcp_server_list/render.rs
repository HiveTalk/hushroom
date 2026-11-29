use std::sync::Arc;

use anthos_core::ActiveTheme;
use anthos_primitives::slot_id;
use gpui::{div, prelude::*, App, ElementId, IntoElement, RenderOnce, Window};

use super::card::render_server_card;
use super::chrome::{render_empty_state, render_summary_bar};
use super::model::{
    count_active_mcp_tools, filter_mcp_servers, McpServerEntry, McpServerStatus,
};

/// Stack of `shadcn/ui` v4 MCP server health & tool registry cards.
#[derive(IntoElement)]
pub struct McpServerList {
    pub(super) id: ElementId,
    pub(super) servers: Vec<McpServerEntry>,
    pub(super) status_filter: Option<McpServerStatus>,
    pub(super) only_enabled: bool,
    pub(super) show_summary_bar: bool,
    pub(super) default_expanded: Vec<usize>,
    pub(super) on_toggle_server: Option<Arc<dyn Fn(usize, bool, &mut Window, &mut App) + 'static>>,
    pub(super) on_reconnect: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}

impl McpServerList {
    pub fn new(
        id: impl Into<ElementId>,
        servers: impl IntoIterator<Item = McpServerEntry>,
    ) -> Self {
        Self {
            id: id.into(),
            servers: servers.into_iter().collect(),
            status_filter: None,
            only_enabled: false,
            show_summary_bar: true,
            default_expanded: Vec::new(),
            on_toggle_server: None,
            on_reconnect: None,
        }
    }

    /// Filter visible cards to a specific [`McpServerStatus`] while preserving original server indices in callbacks.
    pub fn status_filter(mut self, filter: Option<McpServerStatus>) -> Self {
        self.status_filter = filter;
        self
    }

    /// Filter visible cards to enabled servers only.
    pub fn only_enabled(mut self, only_enabled: bool) -> Self {
        self.only_enabled = only_enabled;
        self
    }

    /// Show or hide the compact registry summary strip above the server cards.
    pub fn show_summary_bar(mut self, show: bool) -> Self {
        self.show_summary_bar = show;
        self
    }

    /// Indices of server cards whose tool catalog drawers start expanded.
    pub fn default_expanded(mut self, indices: impl IntoIterator<Item = usize>) -> Self {
        self.default_expanded = indices.into_iter().collect();
        self
    }

    /// Invoked when a server's enable [`Switch`] changes: `(server_index, enabled, window, cx)`.
    pub fn on_toggle_server(
        mut self,
        handler: impl Fn(usize, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle_server = Some(Arc::new(handler));
        self
    }

    /// Invoked when a server's reconnect/refresh button is clicked: `(server_index, window, cx)`.
    pub fn on_reconnect(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_reconnect = Some(Arc::new(handler));
        self
    }
}

impl RenderOnce for McpServerList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let outer_r = theme.radius_xl();

        let default_exp = self.default_expanded;
        let expanded_state = window.use_keyed_state(
            slot_id(&self.id, "expanded_drawers"),
            cx,
            move |_, _| default_exp,
        );
        let expanded = expanded_state.read(cx).clone();

        let total_servers = self.servers.len();
        let online_servers = self.servers.iter().filter(|s| s.is_active()).count();
        let active_tools = count_active_mcp_tools(&self.servers);
        let visible_indices =
            filter_mcp_servers(&self.servers, self.status_filter, self.only_enabled);

        let summary_bar = self
            .show_summary_bar
            .then(|| render_summary_bar(online_servers, total_servers, active_tools, &theme));

        let mut cards: Vec<gpui::AnyElement> = Vec::with_capacity(visible_indices.len().max(1));

        if visible_indices.is_empty() {
            cards.push(render_empty_state(outer_r, &theme));
        } else {
            for orig_idx in visible_indices {
                let srv = &self.servers[orig_idx];
                let is_open = expanded.contains(&orig_idx);
                cards.push(render_server_card(
                    &self.id,
                    orig_idx,
                    srv,
                    is_open,
                    &expanded_state,
                    &self.on_toggle_server,
                    &self.on_reconnect,
                    outer_r,
                    &theme,
                ));
            }
        }

        div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .children(summary_bar)
            .children(cards)
    }
}
