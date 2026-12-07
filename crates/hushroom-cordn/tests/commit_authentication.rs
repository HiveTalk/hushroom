//! Commits a group must refuse: ones nobody in the group signed.

use hushroom_cordn::mls::codecs::{CordnGroup, ProcessOutcome};
use hushroom_cordn::mls::extensions::GroupMetadata;
use hushroom_cordn::mls::framing::{ContentType, MlsMessage, PublicMessage, Sender, SenderType};
use hushroom_cordn::mls::generate_cordn_key_package;
use hushroom_cordn::mls::messages::{Commit, Proposal, ProposalOrRef};
use hushroom_cordn::mls::tls::TlsEncode;

/// An admin and a member they added, both at epoch 1.
fn admin_and_member() -> (CordnGroup, CordnGroup) {
    let admin_pk = "aa".repeat(32);
    let member_pk = "bb".repeat(32);
    let member_kp = generate_cordn_key_package(&member_pk, false).unwrap();
    let mut admin = CordnGroup::create(
        "forged-commit-gid",
        &admin_pk,
        Some(&GroupMetadata {
            name: "Group".into(),
            admin_pubkeys: vec![admin_pk.clone()],
            ..Default::default()
        }),
    )
    .unwrap();
    let add = admin.commit_add_members(&[&member_kp.kp_bytes]).unwrap();
    let member = CordnGroup::join_from_welcome(
        add.welcome_bytes.as_deref().unwrap(),
        &member_kp.kp_bytes,
        &member_kp.bundle_bytes,
    )
    .unwrap();
    (admin, member)
}

/// A public commit made with nothing but the group's id and epoch, which
/// the coordinator shows to anyone: no key of the group signs or tags it.
fn unsigned_commit(group: &CordnGroup, sender: Sender, proposals: Vec<Proposal>) -> Vec<u8> {
    let commit = Commit {
        proposals: proposals.into_iter().map(ProposalOrRef::Inline).collect(),
        update_path: None,
    };
    let message = PublicMessage {
        group_id: group.gid().into_bytes(),
        epoch: group.epoch(),
        sender,
        authenticated_data: Vec::new(),
        content_type: ContentType::Commit,
        content: commit.to_tls_bytes(),
        signature: vec![7; 64],
        confirmation_tag: Some(vec![7; 32]),
        membership_tag: (sender.sender_type == SenderType::Member).then(|| vec![7; 32]),
    };
    MlsMessage::from_public_message(&message).to_tls_bytes()
}

fn assert_refused(group: &mut CordnGroup, forged: &[u8]) {
    let members = group.members();
    let epoch = group.epoch();
    match group.process_with_admin_policy(forged) {
        ProcessOutcome::Failed(_) => {}
        other => panic!("a forged commit was not refused: {other:?}"),
    }
    assert!(!group.removed_flag, "the forged commit removed this member");
    assert_eq!(group.members(), members);
    assert_eq!(group.epoch(), epoch);
}

#[test]
fn an_outsiders_commit_cannot_remove_a_member() {
    let (mut admin, mut member) = admin_and_member();
    let outsider = Sender {
        sender_type: SenderType::NewMemberCommit,
        leaf_index: 0,
    };
    let external_init = || Proposal::ExternalInit {
        kem_output: vec![7; 32],
    };
    // Claiming to join from outside used to skip the signature and the
    // admin policy, and removing the reader skipped the confirmation tag.
    let remove_member = unsigned_commit(
        &member,
        outsider,
        vec![
            external_init(),
            Proposal::Remove {
                removed_leaf_index: member.own_leaf_index(),
            },
        ],
    );
    assert_refused(&mut member, &remove_member);
    let remove_admin = unsigned_commit(
        &admin,
        outsider,
        vec![
            external_init(),
            Proposal::Remove {
                removed_leaf_index: admin.own_leaf_index(),
            },
        ],
    );
    assert_refused(&mut admin, &remove_admin);
    // Nor does it get further without the removal.
    let join_only = unsigned_commit(&member, outsider, vec![external_init()]);
    assert_refused(&mut member, &join_only);
}

#[test]
fn a_commit_naming_a_member_needs_that_members_tag_and_signature() {
    let (admin, mut member) = admin_and_member();
    let as_admin = Sender {
        sender_type: SenderType::Member,
        leaf_index: admin.own_leaf_index(),
    };
    let forged = unsigned_commit(
        &member,
        as_admin,
        vec![
            Proposal::ExternalInit {
                kem_output: vec![7; 32],
            },
            Proposal::Remove {
                removed_leaf_index: member.own_leaf_index(),
            },
        ],
    );
    assert_refused(&mut member, &forged);
}

#[test]
fn the_group_still_follows_its_admins_commits() {
    let (mut admin, mut member) = admin_and_member();
    // One that keeps the member, whose confirmation tag it checks.
    let third = generate_cordn_key_package(&"cc".repeat(32), false).unwrap();
    let add = admin.commit_add_members(&[&third.kp_bytes]).unwrap();
    match member.process_with_admin_policy(&add.framed_commit_bytes) {
        ProcessOutcome::CommitApplied { removed_self, .. } => assert!(!removed_self),
        other => panic!("the admin's add was not applied: {other:?}"),
    }
    assert_eq!(member.epoch(), admin.epoch());
    assert_eq!(member.members().len(), 3);
    // And one that removes it.
    let removal = admin.commit_remove_member(member.own_leaf_index()).unwrap();
    match member.process_with_admin_policy(&removal.framed_commit_bytes) {
        ProcessOutcome::CommitApplied { removed_self, .. } => assert!(removed_self),
        other => panic!("the admin's removal was not applied: {other:?}"),
    }
    assert!(member.removed_flag);
}

/// What the other members refuse, this member does not make: the coordinator
/// would store such a commit all the same, and its maker alone would follow
/// it, into an epoch whose messages nobody else can open.
#[test]
fn a_member_who_is_no_admin_makes_no_change_only_an_admin_may() {
    let (mut admin, mut member) = admin_and_member();
    let third = generate_cordn_key_package(&"cc".repeat(32), false).unwrap();
    let before = member.snapshot().unwrap();

    assert!(member.commit_add_members(&[&third.kp_bytes]).is_err());
    assert!(member.commit_remove_member(admin.own_leaf_index()).is_err());
    assert!(
        member
            .commit_replace_members(&[admin.own_leaf_index()], &[&third.kp_bytes])
            .is_err()
    );
    assert!(
        member
            .commit_metadata(&GroupMetadata {
                name: "Mine now".into(),
                admin_pubkeys: vec!["bb".repeat(32)],
                ..Default::default()
            })
            .is_err()
    );
    // Nothing was staged by the attempts.
    assert_eq!(member.snapshot().unwrap(), before);
    assert_eq!(member.epoch(), admin.epoch());

    // A commit that changes only the member's own keys is anyone's to make.
    let update = member.commit_self_update().unwrap();
    match admin.process_with_admin_policy(&update.framed_commit_bytes) {
        ProcessOutcome::CommitApplied { .. } => {}
        other => panic!("a member's own update was not applied: {other:?}"),
    }
    assert_eq!(admin.epoch(), member.epoch());
}
