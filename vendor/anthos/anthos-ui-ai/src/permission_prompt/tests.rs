use super::*;

#[test]
fn risk_severity_ordering_and_labels_are_monotonic() {
    assert!(PermissionRisk::Low < PermissionRisk::Medium);
    assert!(PermissionRisk::Medium < PermissionRisk::High);
    assert!(PermissionRisk::High < PermissionRisk::Critical);

    for window in PermissionRisk::ALL.windows(2) {
        assert!(window[0].severity() < window[1].severity());
        assert!(window[0] < window[1]);
    }

    assert_eq!(PermissionRisk::Low.label(), "Low Risk");
    assert_eq!(PermissionRisk::Medium.label(), "Medium Risk");
    assert_eq!(PermissionRisk::High.label(), "High Risk");
    assert_eq!(PermissionRisk::Critical.label(), "Critical Risk");

    assert!(!PermissionRisk::Low.requires_explicit_review());
    assert!(!PermissionRisk::Medium.requires_explicit_review());
    assert!(PermissionRisk::High.requires_explicit_review());
    assert!(PermissionRisk::Critical.requires_explicit_review());
}

#[test]
fn decision_states_and_summary_formatting_match_spec() {
    assert!(PermissionDecision::AllowOnce.is_approved());
    assert!(PermissionDecision::AllowSession.is_approved());
    assert!(!PermissionDecision::Deny.is_approved());

    assert_eq!(PermissionDecision::AllowOnce.banner_label(), "Approved once");
    assert_eq!(
        PermissionDecision::AllowSession.banner_label(),
        "Approved for session"
    );
    assert_eq!(PermissionDecision::Deny.banner_label(), "Denied");

    let audit = PermissionDecision::AllowOnce.format_audit_summary(
        "Workspace Executor",
        "bash.exec",
        PermissionRisk::High,
    );
    assert_eq!(
        audit,
        "[High Risk] Workspace Executor -> bash.exec — Approved once"
    );

    let scoped = PermissionPrompt::format_summary(
        "Schema Migrator",
        "mcp.postgres.query",
        PermissionRisk::Critical,
        Some("tcp://postgres-prod:5432"),
    );
    assert_eq!(
        scoped,
        "[Critical] Schema Migrator requested mcp.postgres.query on tcp://postgres-prod:5432"
    );

    let unscoped = PermissionPrompt::format_summary(
        "Reader",
        "fs.read_file",
        PermissionRisk::Low,
        None,
    );
    assert_eq!(unscoped, "[Low] Reader requested fs.read_file");
}
