use super::*;

fn sample_registry() -> Vec<McpServerEntry> {
    vec![
        McpServerEntry::new("fractal-studio")
            .transport(McpTransport::Stdio)
            .status(McpServerStatus::Connected)
            .latency_ms(11)
            .enabled(true)
            .tool(McpToolInfo::read_only("fractal_query", "Query graph"))
            .tool(McpToolInfo::write("fractal_transact", "Mutate graph")),
        McpServerEntry::new("postgres-prod")
            .transport(McpTransport::Sse)
            .status(McpServerStatus::Degraded)
            .latency_ms(184)
            .enabled(true)
            .tool(McpToolInfo::read_only("describe_schema", "Inspect tables")),
        McpServerEntry::new("brave-search")
            .transport(McpTransport::StreamableHttp)
            .status(McpServerStatus::AuthRequired)
            .enabled(true)
            .tool(McpToolInfo::read_only("web_search", "Search web")),
        McpServerEntry::new("github-enterprise")
            .transport(McpTransport::StreamableHttp)
            .status(McpServerStatus::Connected)
            .enabled(false)
            .tool(McpToolInfo::read_only("list_prs", "List pull requests"))
            .tool(McpToolInfo::write("merge_pr", "Merge pull request")),
    ]
}

#[test]
fn active_tool_counting_respects_enabled_and_connection_health() {
    let servers = sample_registry();

    // fractal-studio: enabled + Connected => 2 active tools (1 ro, 1 write)
    assert_eq!(servers[0].read_only_tool_count(), 1);
    assert_eq!(servers[0].write_tool_count(), 1);
    assert_eq!(servers[0].active_tool_count(), 2);

    // postgres-prod: enabled + Degraded => still callable (1 active tool)
    assert!(servers[1].is_active());
    assert_eq!(servers[1].active_tool_count(), 1);

    // brave-search: enabled + AuthRequired => 0 active tools
    assert!(!servers[2].is_active());
    assert_eq!(servers[2].active_tool_count(), 0);

    // github-enterprise: Connected + disabled => 0 active tools
    assert!(!servers[3].is_active());
    assert_eq!(servers[3].active_tool_count(), 0);

    assert_eq!(count_active_mcp_tools(&servers), 3);
}

#[test]
fn server_filtering_preserves_original_registry_indices() {
    let servers = sample_registry();

    assert_eq!(filter_mcp_servers(&servers, None, false), vec![0, 1, 2, 3]);
    assert_eq!(filter_mcp_servers(&servers, None, true), vec![0, 1, 2]);
    assert_eq!(
        filter_mcp_servers(&servers, Some(McpServerStatus::Connected), false),
        vec![0, 3]
    );
    assert_eq!(
        filter_mcp_servers(&servers, Some(McpServerStatus::Connected), true),
        vec![0]
    );
    assert_eq!(
        filter_mcp_servers(&servers, Some(McpServerStatus::AuthRequired), false),
        vec![2]
    );
    assert!(filter_mcp_servers(&servers, Some(McpServerStatus::Disconnected), false).is_empty());
}
