use super::*;

#[test]
fn derives_clean_uppercase_initials_for_humans_and_agent_handles() {
    assert_eq!(derive_peer_initials("Maya Lin"), "ML");
    assert_eq!(derive_peer_initials("@claude-worker-2"), "CW");
    assert_eq!(derive_peer_initials("goose"), "GO");
    assert_eq!(derive_peer_initials("   "), "?");
}

#[test]
fn partitions_visible_peers_and_overflow_count_accurately() {
    let peers = vec![
        PresencePeer::human("1", "Maya Lin"),
        PresencePeer::agent("2", "Claude Worker"),
        PresencePeer::human("3", "Devon Park"),
        PresencePeer::agent("4", "Audit Subagent"),
        PresencePeer::human("5", "Sora Chen"),
    ];
    let (vis3, over3) = partition_presence_peers(&peers, 3);
    assert_eq!(vis3.len(), 3);
    assert_eq!(over3, 2);

    let (vis10, over10) = partition_presence_peers(&peers, 10);
    assert_eq!(vis10.len(), 5);
    assert_eq!(over10, 0);
}
