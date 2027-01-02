//! Tests for Cordn 0.9.0 Phase 1 Security:
//! - Leaf credential continuity (Cordn spec §2.3, RFC 9420 §12.4.2)
//! - Refusal of external commits (Cordn spec §2.4)
//! - Atomic admin removal on member removal
//! - Account identity proofs (0x8009 in LeafNode 0x0006 app_data_dictionary)

use hushroom_cordn::mls::codecs::{CordnGroup, ProcessOutcome};
use hushroom_cordn::mls::extensions::{
    ACCOUNT_IDENTITY_PROOF_COMPONENT_ID, APP_COMPONENTS_COMPONENT_ID, AppDataDictionary,
    CordnAccountIdentityProof, GroupMetadata, decode_app_components,
    verify_leaf_account_identity_proof,
};
use hushroom_cordn::mls::framing::{ContentType, MlsMessage, PublicMessage, Sender, SenderType};
use hushroom_cordn::mls::messages::{Commit, Proposal, ProposalOrRef};
use hushroom_cordn::mls::tls::{TlsEncode, TlsReader};
use hushroom_cordn::mls::tree::Credential;
use hushroom_cordn::mls::{generate_cordn_key_package, generate_cordn_key_package_with_proof};
use hushroom_cordn::nostr::keys::NostrKeys;

#[test]
fn test_account_identity_proof_lifecycle() {
    let alice_keys = NostrKeys::generate();

    // 1. Generate KeyPackage with 0x8009 proof
    let gen_kp = generate_cordn_key_package_with_proof(&alice_keys, false).unwrap();
    let mut r = TlsReader::new(&gen_kp.kp_bytes);
    let kp = hushroom_cordn::mls::messages::MlsKeyPackage::decode_tls(&mut r).unwrap();

    // Verify 0x0006 dictionary in LeafNode
    let dict = AppDataDictionary::from_extensions(&kp.leaf_node.extensions)
        .unwrap()
        .expect("0x0006 app_data_dictionary present");
    assert!(dict.contains(ACCOUNT_IDENTITY_PROOF_COMPONENT_ID));
    assert!(dict.contains(APP_COMPONENTS_COMPONENT_ID));

    let comps_raw = dict.get(APP_COMPONENTS_COMPONENT_ID).unwrap();
    let comps = decode_app_components(comps_raw).unwrap();
    assert!(comps.contains(&ACCOUNT_IDENTITY_PROOF_COMPONENT_ID));

    let proof_raw = dict.get(ACCOUNT_IDENTITY_PROOF_COMPONENT_ID).unwrap();
    assert_eq!(proof_raw.len(), CordnAccountIdentityProof::LEN);
    let proof = CordnAccountIdentityProof::from_bytes(proof_raw).unwrap();
    assert_eq!(&proof.signer_pubkey, alice_keys.public_key_bytes());

    // Verify leaf proof validity
    assert!(verify_leaf_account_identity_proof(&kp.leaf_node));

    // Tampered leaf signature key or proof fails
    let mut tampered_leaf = kp.leaf_node.clone();
    tampered_leaf.signature_key[0] ^= 0xFF;
    assert!(!verify_leaf_account_identity_proof(&tampered_leaf));

    // Tampered credential pubkey fails
    let mut wrong_cred_leaf = kp.leaf_node.clone();
    wrong_cred_leaf.credential = Credential::Basic("00".repeat(32).into_bytes());
    assert!(!verify_leaf_account_identity_proof(&wrong_cred_leaf));
}

#[test]
fn test_group_account_confirmation_and_preservation() {
    let alice_keys = NostrKeys::generate();
    let alice_pk = alice_keys.public_key_hex();

    let bob_keys = NostrKeys::generate();
    let bob_pk = bob_keys.public_key_hex();

    let charlie_pk = "cc".repeat(32); // Charlie without proof

    // Create group with Alice carrying proof
    let mut group = CordnGroup::create_with_proof(
        "proof-test-gid",
        &alice_keys,
        Some(&GroupMetadata {
            name: "Proof Group".into(),
            admin_pubkeys: vec![alice_pk.to_string()],
            ..Default::default()
        }),
    )
    .unwrap();

    assert!(group.is_leaf_confirmed(0));
    assert!(group.is_account_confirmed(alice_pk));
    assert!(group.confirmed_accounts().contains(alice_pk));

    // Add Bob with proof
    let bob_kp = generate_cordn_key_package_with_proof(&bob_keys, false).unwrap();
    let add_bob = group.commit_add_members(&[&bob_kp.kp_bytes]).unwrap();
    let mut bob_group = CordnGroup::join_from_welcome(
        add_bob.welcome_bytes.as_deref().unwrap(),
        &bob_kp.kp_bytes,
        &bob_kp.bundle_bytes,
    )
    .unwrap();

    assert!(group.is_account_confirmed(bob_pk));
    assert!(bob_group.is_account_confirmed(alice_pk));
    assert!(bob_group.is_account_confirmed(bob_pk));

    // Add Charlie WITHOUT proof
    let charlie_kp = generate_cordn_key_package(&charlie_pk, false).unwrap();
    let add_charlie = group.commit_add_members(&[&charlie_kp.kp_bytes]).unwrap();
    let out_charlie = bob_group.process(&add_charlie.framed_commit_bytes);
    assert!(matches!(out_charlie, ProcessOutcome::CommitApplied { .. }));

    // Alice and Bob remain confirmed, Charlie is not confirmed
    assert!(group.is_account_confirmed(alice_pk));
    assert!(group.is_account_confirmed(bob_pk));
    assert!(!group.is_account_confirmed(&charlie_pk));

    // Refuse nothing: Charlie's membership is still active and valid
    assert!(group.members().iter().any(|(_, pk)| pk == &charlie_pk));

    // Alice does a self-update commit: Alice's proof is preserved in the new epoch
    let self_up = group.commit_self_update().unwrap();
    let out_self = bob_group.process(&self_up.framed_commit_bytes);
    assert!(matches!(out_self, ProcessOutcome::CommitApplied { .. }));

    assert!(group.is_account_confirmed(alice_pk));
    assert!(bob_group.is_account_confirmed(alice_pk));
}

#[test]
fn test_atomic_admin_removal_on_member_removal() {
    let admin_a_pk = "aa".repeat(32);
    let admin_b_pk = "bb".repeat(32);
    let member_c_pk = "cc".repeat(32);

    let mut admin_a = CordnGroup::create(
        "admin-rm-gid",
        &admin_a_pk,
        Some(&GroupMetadata {
            name: "Admins Group".into(),
            admin_pubkeys: vec![admin_a_pk.clone(), admin_b_pk.clone()],
            ..Default::default()
        }),
    )
    .unwrap();

    let kp_b = generate_cordn_key_package(&admin_b_pk, false).unwrap();
    let kp_c = generate_cordn_key_package(&member_c_pk, false).unwrap();

    let add_res = admin_a
        .commit_add_members(&[&kp_b.kp_bytes, &kp_c.kp_bytes])
        .unwrap();

    let mut member_c = CordnGroup::join_from_welcome(
        add_res.welcome_bytes.as_deref().unwrap(),
        &kp_c.kp_bytes,
        &kp_c.bundle_bytes,
    )
    .unwrap();

    assert!(admin_a.is_admin(&admin_a_pk));
    assert!(admin_a.is_admin(&admin_b_pk));
    assert!(!admin_a.is_admin(&member_c_pk));

    let b_leaf = admin_a
        .members()
        .into_iter()
        .find(|(_, pk)| pk == &admin_b_pk)
        .map(|(l, _)| l)
        .unwrap();

    // Admin A removes Admin B
    let rm_res = admin_a.commit_remove_member(b_leaf).unwrap();

    // Check on Admin A: Admin B is removed and stripped from admin_pubkeys
    assert!(!admin_a.members().iter().any(|(_, pk)| pk == &admin_b_pk));
    let meta_a = admin_a.metadata().unwrap();
    assert_eq!(meta_a.admin_pubkeys, vec![admin_a_pk.clone()]);
    assert!(!admin_a.is_admin(&admin_b_pk));

    // Member C processes the removal commit
    let outcome = member_c.process(&rm_res.framed_commit_bytes);
    assert!(matches!(outcome, ProcessOutcome::CommitApplied { .. }));

    // Check on Member C: Admin B is removed and stripped from admin_pubkeys in the same epoch
    assert!(!member_c.members().iter().any(|(_, pk)| pk == &admin_b_pk));
    let meta_c = member_c.metadata().unwrap();
    assert_eq!(meta_c.admin_pubkeys, vec![admin_a_pk.clone()]);
    assert!(!member_c.is_admin(&admin_b_pk));
}

#[test]
fn test_credential_continuity_enforced_on_update() {
    let admin_pk = "aa".repeat(32);
    let member_pk = "bb".repeat(32);
    let attacker_pk = "ee".repeat(32);

    let mut admin = CordnGroup::create(
        "continuity-gid",
        &admin_pk,
        Some(&GroupMetadata {
            name: "Continuity Group".into(),
            admin_pubkeys: vec![admin_pk.clone()],
            ..Default::default()
        }),
    )
    .unwrap();

    let kp = generate_cordn_key_package(&member_pk, false).unwrap();
    let add_res = admin.commit_add_members(&[&kp.kp_bytes]).unwrap();
    let mut member = CordnGroup::join_from_welcome(
        add_res.welcome_bytes.as_deref().unwrap(),
        &kp.kp_bytes,
        &kp.bundle_bytes,
    )
    .unwrap();

    let pre_epoch = admin.epoch();
    let pre_members = admin.members();

    // Member creates an update commit, but tampers with LeafNode credential to attacker_pk
    let self_update = member.commit_self_update().unwrap();

    // Tamper the commit message payload: replace member_pk with attacker_pk in the update path
    let mut r = TlsReader::new(&self_update.framed_commit_bytes);
    let mls_msg = MlsMessage::decode_tls(&mut r).unwrap();
    let mut pm = PublicMessage::decode_tls(&mut TlsReader::new(&mls_msg.payload)).unwrap();
    let mut commit = Commit::decode_tls(&mut TlsReader::new(&pm.content)).unwrap();

    if let Some(ref mut up) = commit.update_path {
        up.leaf_node.credential = Credential::Basic(attacker_pk.into_bytes());
    }
    pm.content = commit.to_tls_bytes();
    let forged_bytes = MlsMessage::from_public_message(&pm).to_tls_bytes();

    // Admin processes the forged commit
    let outcome = admin.process(&forged_bytes);
    assert!(matches!(outcome, ProcessOutcome::Failed(_)));

    // Verification: state and epoch must be preserved on rollback
    assert_eq!(admin.epoch(), pre_epoch);
    assert_eq!(admin.members(), pre_members);
}

#[test]
fn test_external_commit_refusal() {
    let admin_pk = "aa".repeat(32);
    let admin = CordnGroup::create(
        "external-commit-gid",
        &admin_pk,
        Some(&GroupMetadata {
            name: "Ext Commit Group".into(),
            admin_pubkeys: vec![admin_pk.clone()],
            ..Default::default()
        }),
    )
    .unwrap();

    let commit = Commit {
        proposals: vec![ProposalOrRef::Inline(Proposal::ExternalInit {
            kem_output: vec![1; 32],
        })],
        update_path: None,
    };
    let message = PublicMessage {
        group_id: admin.gid().into_bytes(),
        epoch: admin.epoch(),
        sender: Sender {
            sender_type: SenderType::Member,
            leaf_index: 0,
        },
        authenticated_data: Vec::new(),
        content_type: ContentType::Commit,
        content: commit.to_tls_bytes(),
        signature: vec![7; 64],
        confirmation_tag: Some(vec![7; 32]),
        membership_tag: Some(vec![7; 32]),
    };
    let framed = MlsMessage::from_public_message(&message).to_tls_bytes();

    let mut admin_copy = admin.clone();
    let res = admin_copy.process(&framed);
    assert!(matches!(res, ProcessOutcome::Failed(_)));

    // Message from non-member sender
    let message_ext = PublicMessage {
        group_id: admin.gid().into_bytes(),
        epoch: admin.epoch(),
        sender: Sender {
            sender_type: SenderType::NewMemberCommit,
            leaf_index: 0,
        },
        authenticated_data: Vec::new(),
        content_type: ContentType::Commit,
        content: commit.to_tls_bytes(),
        signature: vec![7; 64],
        confirmation_tag: Some(vec![7; 32]),
        membership_tag: None,
    };
    let framed_ext = MlsMessage::from_public_message(&message_ext).to_tls_bytes();
    let mut admin_copy2 = admin.clone();
    let res2 = admin_copy2.process(&framed_ext);
    assert!(matches!(res2, ProcessOutcome::Failed(_)));
}
