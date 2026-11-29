use anthos_icons::Lucide;
use anthos_ui::BadgeVariant;
use gpui::SharedString;

/// Wire transport protocol used to communicate with an MCP server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum McpTransport {
    /// Local child process communicating over JSON-RPC `stdin`/`stdout`.
    #[default]
    Stdio,
    /// Legacy HTTP + Server-Sent Events transport.
    Sse,
    /// Modern bidirectional Streamable HTTP MCP transport.
    StreamableHttp,
}

impl McpTransport {
    pub const ALL: [McpTransport; 3] = [Self::Stdio, Self::Sse, Self::StreamableHttp];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Sse => "SSE",
            Self::StreamableHttp => "Streamable HTTP",
        }
    }

    pub const fn icon(self) -> Lucide {
        match self {
            Self::Stdio => Lucide::Terminal,
            Self::Sse => Lucide::Activity,
            Self::StreamableHttp => Lucide::Globe,
        }
    }
}

/// Live connection & authentication health of an MCP server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum McpServerStatus {
    /// Handshake complete and tools ready for invocation.
    #[default]
    Connected,
    /// Reachable but experiencing elevated latency or partial capability restrictions.
    Degraded,
    /// Transport closed, process exited, or endpoint unreachable.
    Disconnected,
    /// OAuth token or API key missing/expired (`HTTP 401/403`).
    AuthRequired,
}

impl McpServerStatus {
    pub const ALL: [McpServerStatus; 4] = [
        Self::Connected,
        Self::Degraded,
        Self::Disconnected,
        Self::AuthRequired,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Connected => "Connected",
            Self::Degraded => "Degraded",
            Self::Disconnected => "Disconnected",
            Self::AuthRequired => "Auth Required",
        }
    }

    pub const fn is_healthy(self) -> bool {
        matches!(self, Self::Connected)
    }

    /// True when the server can currently dispatch tool calls (`Connected` or `Degraded`).
    pub const fn can_invoke_tools(self) -> bool {
        matches!(self, Self::Connected | Self::Degraded)
    }

    pub const fn badge_variant(self) -> BadgeVariant {
        match self {
            Self::Connected => BadgeVariant::Success,
            Self::Degraded => BadgeVariant::Warning,
            Self::Disconnected => BadgeVariant::Outline,
            Self::AuthRequired => BadgeVariant::Destructive,
        }
    }

    pub const fn icon(self) -> Lucide {
        match self {
            Self::Connected => Lucide::CheckCircle2,
            Self::Degraded => Lucide::AlertTriangle,
            Self::Disconnected => Lucide::WifiOff,
            Self::AuthRequired => Lucide::Key,
        }
    }
}

/// Metadata for an individual tool exposed by an MCP server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpToolInfo {
    pub name: SharedString,
    pub description: SharedString,
    pub read_only: bool,
}

impl McpToolInfo {
    pub fn new(
        name: impl Into<SharedString>,
        description: impl Into<SharedString>,
        read_only: bool,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            read_only,
        }
    }

    pub fn read_only(
        name: impl Into<SharedString>,
        description: impl Into<SharedString>,
    ) -> Self {
        Self::new(name, description, true)
    }

    pub fn write(
        name: impl Into<SharedString>,
        description: impl Into<SharedString>,
    ) -> Self {
        Self::new(name, description, false)
    }
}

/// Configuration, health telemetry, and exposed tool list for a single MCP server.
#[derive(Clone, Debug)]
pub struct McpServerEntry {
    pub name: SharedString,
    pub endpoint: Option<SharedString>,
    pub transport: McpTransport,
    pub status: McpServerStatus,
    pub latency_ms: Option<u32>,
    pub enabled: bool,
    pub status_note: Option<SharedString>,
    pub tools: Vec<McpToolInfo>,
}

impl McpServerEntry {
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            endpoint: None,
            transport: McpTransport::Stdio,
            status: McpServerStatus::Connected,
            latency_ms: None,
            enabled: true,
            status_note: None,
            tools: Vec::new(),
        }
    }

    pub fn endpoint(mut self, endpoint: impl Into<SharedString>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }

    pub fn transport(mut self, transport: McpTransport) -> Self {
        self.transport = transport;
        self
    }

    pub fn status(mut self, status: McpServerStatus) -> Self {
        self.status = status;
        self
    }

    pub fn latency_ms(mut self, ms: u32) -> Self {
        self.latency_ms = Some(ms);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn status_note(mut self, note: impl Into<SharedString>) -> Self {
        self.status_note = Some(note.into());
        self
    }

    pub fn tool(mut self, tool: McpToolInfo) -> Self {
        self.tools.push(tool);
        self
    }

    pub fn tools(mut self, tools: impl IntoIterator<Item = McpToolInfo>) -> Self {
        self.tools.extend(tools);
        self
    }

    /// Total tools registered on this server regardless of enabled/connection state.
    pub fn tool_count(&self) -> usize {
        self.tools.len()
    }

    /// Number of tools marked `read_only: true`.
    pub fn read_only_tool_count(&self) -> usize {
        self.tools.iter().filter(|t| t.read_only).count()
    }

    /// Number of mutating tools (`read_only: false`).
    pub fn write_tool_count(&self) -> usize {
        self.tools.iter().filter(|t| !t.read_only).count()
    }

    /// True when the server is enabled AND in a tool-invocable status (`Connected` or `Degraded`).
    pub fn is_active(&self) -> bool {
        self.enabled && self.status.can_invoke_tools()
    }

    /// Number of tools currently callable by an agent (`0` when disabled or disconnected/unauthenticated).
    pub fn active_tool_count(&self) -> usize {
        if self.is_active() {
            self.tools.len()
        } else {
            0
        }
    }
}

/// Returns original indices of servers matching `status_filter` and `only_enabled`.
pub fn filter_mcp_servers(
    servers: &[McpServerEntry],
    status_filter: Option<McpServerStatus>,
    only_enabled: bool,
) -> Vec<usize> {
    servers
        .iter()
        .enumerate()
        .filter(|(_, srv)| {
            let status_ok = status_filter.is_none_or(|st| srv.status == st);
            let enabled_ok = !only_enabled || srv.enabled;
            status_ok && enabled_ok
        })
        .map(|(idx, _)| idx)
        .collect()
}

/// Counts total callable tools across all enabled, reachable (`Connected`/`Degraded`) servers.
pub fn count_active_mcp_tools(servers: &[McpServerEntry]) -> usize {
    servers.iter().map(McpServerEntry::active_tool_count).sum()
}
