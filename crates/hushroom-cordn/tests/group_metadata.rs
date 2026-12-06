//! The group metadata extension as current Cordn clients write it, with
//! fields after `image_url` (Cordn spec/01 section 4).

use hushroom_cordn::mls::codecs::CordnGroup;
use hushroom_cordn::mls::extensions::{Extension, GROUP_METADATA_EXTENSION_TYPE, GroupMetadata};

fn field(bytes: &[u8]) -> Vec<u8> {
    let mut out = (bytes.len() as u16).to_be_bytes().to_vec();
    out.extend_from_slice(bytes);
    out
}

/// Metadata as the reference encoder writes it: the five fields of version
/// 1, then `trailing`.
fn reference_bytes(name: &str, admins: &[[u8; 32]], trailing: &[u8]) -> Vec<u8> {
    let mut out = 1u16.to_be_bytes().to_vec();
    out.extend(field(name.as_bytes()));
    out.extend(field(b"about"));
    out.extend(field(&admins.concat()));
    out.extend(field(b""));
    out.extend(field(b""));
    out.extend_from_slice(trailing);
    out
}

/// A group of one whose metadata extension holds exactly `raw`.
fn group_with_raw_metadata(own: &str, raw: Vec<u8>) -> CordnGroup {
    let mut group = CordnGroup::create("metadata-gid", own, None).unwrap();
    group
        .inner
        .propose_group_context_extensions(vec![Extension {
            extension_type: GROUP_METADATA_EXTENSION_TYPE,
            extension_data: raw,
        }]);
    group.inner.commit(None).unwrap();
    group
}

#[test]
fn metadata_with_the_reference_clients_routing_field_decodes_and_round_trips() {
    let admin = [0xaa; 32];
    // The reference always appends coordinator_routing, empty when unset.
    let empty_routing = reference_bytes("Reference group", &[admin], &field(b""));
    let decoded = GroupMetadata::decode(&empty_routing).unwrap();
    assert_eq!(decoded.name, "Reference group");
    assert_eq!(decoded.description.as_deref(), Some("about"));
    assert_eq!(decoded.admin_pubkeys, vec!["aa".repeat(32)]);
    assert_eq!(decoded.encode().unwrap(), empty_routing);

    // A routing value and a field of some later version are kept unread.
    let mut later = field(b"routing-state");
    later.extend(field(b"a later version's field"));
    let with_later = reference_bytes("Reference group", &[admin], &later);
    let decoded = GroupMetadata::decode(&with_later).unwrap();
    assert_eq!(decoded.trailing, later);
    assert_eq!(decoded.encode().unwrap(), with_later);

    // Metadata this client writes has no such fields and gains none.
    let own = GroupMetadata {
        name: "Own".into(),
        ..Default::default()
    };
    let own_bytes = own.encode().unwrap();
    assert_eq!(GroupMetadata::decode(&own_bytes).unwrap(), own);
    // Five empty-or-set fields after the version, and nothing after them.
    assert_eq!(own_bytes, [&[0, 1, 0, 3][..], b"Own", &[0; 8]].concat());
}

#[test]
fn malformed_metadata_is_still_refused() {
    // A trailing field cut short.
    let cut = reference_bytes("Group", &[], &[0x00, 0x09, b'x']);
    assert!(GroupMetadata::decode(&cut).is_err());
    let cut = reference_bytes("Group", &[], &[0x00]);
    assert!(GroupMetadata::decode(&cut).is_err());
    // Version 0 is reserved, and admin keys come in whole 32-byte keys.
    let mut version_zero = reference_bytes("Group", &[], &[]);
    version_zero[1] = 0;
    assert!(GroupMetadata::decode(&version_zero).is_err());
    let mut odd_admins = 1u16.to_be_bytes().to_vec();
    odd_admins.extend(field(b"Group"));
    odd_admins.extend(field(b""));
    odd_admins.extend(field(&[1; 31]));
    odd_admins.extend(field(b""));
    odd_admins.extend(field(b""));
    assert!(GroupMetadata::decode(&odd_admins).is_err());
}

#[test]
fn renaming_a_group_keeps_its_admins_and_its_routing_field() {
    let own = "aa".repeat(32);
    let other_admin = [0xbb; 32];
    let routing = field(b"routing-state");
    let mut group = group_with_raw_metadata(
        &own,
        reference_bytes("Before", &[[0xaa; 32], other_admin], &routing),
    );
    assert!(group.is_admin(&own));

    let mut edit = group.editable_metadata().unwrap();
    edit.name = "After".into();
    group.commit_metadata(&edit).unwrap();

    let after = group.metadata().unwrap();
    assert_eq!(after.name, "After");
    assert_eq!(after.admin_pubkeys, vec![own.clone(), "bb".repeat(32)]);
    assert_eq!(after.trailing, routing);
}

#[test]
fn settings_this_version_cannot_read_are_not_replaced() {
    let own = "aa".repeat(32);
    // A later version of the extension, with someone else as its admin.
    let mut unreadable = reference_bytes("Theirs", &[[0xbb; 32]], &[]);
    unreadable[1] = 2;
    let group = group_with_raw_metadata(&own, unreadable);
    assert!(group.metadata().is_none());
    assert!(matches!(group.read_metadata(), Some(Err(_))));
    let refused = group.editable_metadata().unwrap_err().to_string();
    assert!(refused.contains("cannot be read"), "{refused}");
}

#[test]
fn naming_a_group_without_metadata_keeps_every_member_equal() {
    let own = "aa".repeat(32);
    let mut group = CordnGroup::create("no-metadata-gid", &own, None).unwrap();
    assert!(group.read_metadata().is_none());
    let mut edit = group.editable_metadata().unwrap();
    assert!(edit.admin_pubkeys.is_empty());
    edit.name = "Named".into();
    group.commit_metadata(&edit).unwrap();
    let after = group.metadata().unwrap();
    assert_eq!(after.name, "Named");
    assert!(after.admin_pubkeys.is_empty());
    assert!(after.is_admin(&"cc".repeat(32)));
}
