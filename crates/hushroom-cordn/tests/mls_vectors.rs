//! Automated verification of `yapfast-staircase`'s MLS `0x0001` engine against:
//! 1. RFC 9420 / mls-quartz test vectors (`staircase/mls-quartz/src/commonTest/resources/mls/*.json`)
//! 2. `ts-mls` / Cordn conformance fixtures (`staircase/conformance/fixtures/gen/*`)

use hushroom_cordn::codec::{Envelope, SealedPayload, UnsealedPayload};
use hushroom_cordn::mls::codecs::{
    ClientStateExtras, CordnGroup, ProcessOutcome, decode_key_package_bundle,
    encode_key_package_bundle, export_ts_mls_client_state, import_ts_mls_client_state,
};
use hushroom_cordn::mls::crypto::{self, CIPHERSUITE_ID};
use hushroom_cordn::mls::extensions::GroupMetadata;
use hushroom_cordn::mls::framing::MlsMessage;
use hushroom_cordn::mls::framing::{ContentType, Sender, WireFormat};
use hushroom_cordn::mls::group::{
    GroupError, build_confirmed_transcript_hash_input, compute_confirmation_tag,
};
use hushroom_cordn::mls::messages::{
    Commit, GroupInfo, GroupSecrets, MlsKeyPackage, Proposal, Welcome,
};
use hushroom_cordn::mls::messages::{KeyPackageBundle, UpdatePath};
use hushroom_cordn::mls::schedule::{GroupContext, SecretTree, derive_epoch_secrets, mls_exporter};
use hushroom_cordn::mls::tls::{TlsEncode, TlsReader};
use hushroom_cordn::mls::tree::{LeafNode, LeafNodeSource, RatchetTree, TreeNode};
use hushroom_cordn::mls::treekem;
use hushroom_cordn::mls::{
    MlsGroup, ProposalSummary, generate_cordn_key_package, inspect_key_package, tree_math,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::collections::HashSet;
use std::path::PathBuf;

fn mls_vectors_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mls")
}

fn gen_fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/conformance/gen")
}

fn load_json(name: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(mls_vectors_dir().join(name)).expect(name);
    serde_json::from_str(&text).unwrap()
}

fn unhex(v: &Value) -> Vec<u8> {
    hex::decode(v.as_str().unwrap()).unwrap()
}

fn f_bytes(name: &str) -> Vec<u8> {
    std::fs::read(gen_fixtures_dir().join(name)).expect(name)
}

fn f_text(name: &str) -> String {
    std::fs::read_to_string(gen_fixtures_dir().join(name))
        .expect(name)
        .trim()
        .to_string()
}

fn f_b64(name: &str) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(f_text(name).as_bytes())
        .expect(name)
}

fn f_hex(name: &str) -> Vec<u8> {
    hex::decode(f_text(name)).expect(name)
}

fn f_meta(name: &str) -> GroupMetadata {
    serde_json::from_str(&f_text(name)).expect(name)
}

#[test]
fn vector_crypto_basics() {
    for v in load_json("crypto-basics.json") {
        if v["cipher_suite"].as_u64() != Some(1) {
            continue;
        }
        let rh = &v["ref_hash"];
        assert_eq!(
            crypto::ref_hash(rh["label"].as_str().unwrap(), &unhex(&rh["value"])).to_vec(),
            unhex(&rh["out"])
        );

        let ds = &v["derive_secret"];
        assert_eq!(
            crypto::derive_secret(&unhex(&ds["secret"]), ds["label"].as_str().unwrap()).unwrap(),
            unhex(&ds["out"])
        );

        let dts = &v["derive_tree_secret"];
        assert_eq!(
            crypto::derive_tree_secret(
                &unhex(&dts["secret"]),
                dts["label"].as_str().unwrap(),
                dts["generation"].as_u64().unwrap() as u32,
                dts["length"].as_u64().unwrap() as usize
            )
            .unwrap(),
            unhex(&dts["out"])
        );

        let ewl = &v["expand_with_label"];
        assert_eq!(
            crypto::expand_with_label(
                &unhex(&ewl["secret"]),
                ewl["label"].as_str().unwrap(),
                &unhex(&ewl["context"]),
                ewl["length"].as_u64().unwrap() as usize
            )
            .unwrap(),
            unhex(&ewl["out"])
        );

        let swl = &v["sign_with_label"];
        let priv_bytes = unhex(&swl["priv"]);
        let pub_bytes = unhex(&swl["pub"]);
        let content = unhex(&swl["content"]);
        let sig = unhex(&swl["signature"]);
        let label = swl["label"].as_str().unwrap();
        assert!(crypto::verify_with_label(&pub_bytes, label, &content, &sig));
        let re_signed = crypto::sign_with_label(&priv_bytes, label, &content).unwrap();
        assert!(crypto::verify_with_label(
            &pub_bytes, label, &content, &re_signed
        ));

        let enc = &v["encrypt_with_label"];
        let opened = crypto::decrypt_with_label(
            &unhex(&enc["priv"]),
            enc["label"].as_str().unwrap(),
            &unhex(&enc["context"]),
            &unhex(&enc["kem_output"]),
            &unhex(&enc["ciphertext"]),
        )
        .unwrap();
        assert_eq!(opened, unhex(&enc["plaintext"]));
    }
}

#[test]
fn vector_tree_math() {
    for v in load_json("tree-math.json") {
        let n_leaves = v["n_leaves"].as_u64().unwrap() as usize;
        let n_nodes = v["n_nodes"].as_u64().unwrap() as usize;
        assert_eq!(tree_math::node_count(n_leaves), n_nodes);
        assert_eq!(
            tree_math::root(n_leaves),
            v["root"].as_u64().unwrap() as usize
        );

        for (i, val) in v["left"].as_array().unwrap().iter().enumerate() {
            if let Some(exp) = val.as_u64() {
                assert_eq!(tree_math::left(i), exp as usize);
            }
        }
        for (i, val) in v["right"].as_array().unwrap().iter().enumerate() {
            if let Some(exp) = val.as_u64() {
                assert_eq!(tree_math::right(i), exp as usize);
            }
        }
        for (i, val) in v["parent"].as_array().unwrap().iter().enumerate() {
            assert_eq!(
                tree_math::parent(i, n_nodes),
                val.as_u64().map(|x| x as usize)
            );
        }
        for (i, val) in v["sibling"].as_array().unwrap().iter().enumerate() {
            assert_eq!(
                tree_math::sibling(i, n_nodes),
                val.as_u64().map(|x| x as usize)
            );
        }
    }
}

#[test]
fn vector_key_schedule() {
    for v in load_json("key-schedule.json") {
        if v["cipher_suite"].as_u64() != Some(1) {
            continue;
        }
        let mut init_secret = unhex(&v["initial_init_secret"]);
        for ep in v["epochs"].as_array().unwrap() {
            let cs = unhex(&ep["commit_secret"]);
            let psk = unhex(&ep["psk_secret"]);
            let gc = unhex(&ep["group_context"]);
            let derived = derive_epoch_secrets(&gc, &cs, &init_secret, &psk).unwrap();
            assert_eq!(derived.joiner_secret, unhex(&ep["joiner_secret"]));
            assert_eq!(derived.welcome_secret, unhex(&ep["welcome_secret"]));
            assert_eq!(derived.sender_data_secret, unhex(&ep["sender_data_secret"]));
            assert_eq!(derived.encryption_secret, unhex(&ep["encryption_secret"]));
            assert_eq!(derived.exporter_secret, unhex(&ep["exporter_secret"]));
            assert_eq!(
                derived.epoch_authenticator,
                unhex(&ep["epoch_authenticator"])
            );
            assert_eq!(derived.external_secret, unhex(&ep["external_secret"]));
            assert_eq!(derived.confirmation_key, unhex(&ep["confirmation_key"]));
            assert_eq!(derived.membership_key, unhex(&ep["membership_key"]));
            assert_eq!(derived.resumption_psk, unhex(&ep["resumption_psk"]));
            assert_eq!(derived.init_secret, unhex(&ep["init_secret"]));

            let exp = &ep["exporter"];
            let out = mls_exporter(
                &derived.exporter_secret,
                std::str::from_utf8(&unhex(&exp["label"])).unwrap_or(""),
                &unhex(&exp["context"]),
                exp["length"].as_u64().unwrap() as usize,
            );
            if let Ok(lbl) = std::str::from_utf8(&unhex(&exp["label"])) {
                assert_eq!(out.unwrap(), unhex(&exp["secret"]), "exporter label {lbl}");
            }
            init_secret = derived.init_secret.clone();
        }
    }
}

#[test]
fn vector_secret_tree_and_transcript_hashes() {
    for v in load_json("secret-tree.json") {
        if v["cipher_suite"].as_u64() != Some(1) {
            continue;
        }
        let enc_sec = unhex(&v["encryption_secret"]);
        let leaves = v["leaves"].as_array().unwrap();
        let mut st = SecretTree::new(&enc_sec, leaves.len());
        for (leaf_idx, gens) in leaves.iter().enumerate() {
            for entry in gens.as_array().unwrap() {
                let g = entry["generation"].as_u64().unwrap() as u32;
                let app = st
                    .application_key_nonce_for_generation(leaf_idx as u32, g)
                    .unwrap();
                assert_eq!(app.key, unhex(&entry["application_key"]));
                assert_eq!(app.nonce, unhex(&entry["application_nonce"]));
                let hs = st
                    .handshake_key_nonce_for_generation(leaf_idx as u32, g)
                    .unwrap();
                assert_eq!(hs.key, unhex(&entry["handshake_key"]));
                assert_eq!(hs.nonce, unhex(&entry["handshake_nonce"]));
            }
        }
    }

    let mut transcripts = 0usize;
    for v in load_json("transcript-hashes.json") {
        if v["cipher_suite"].as_u64() != Some(1) {
            continue;
        }
        transcripts += 1;
        // AuthenticatedContent: wire_format, FramedContent, then the
        // signature and confirmation tag of FramedContentAuthData.
        let ac = unhex(&v["authenticated_content"]);
        let mut r = TlsReader::new(&ac);
        let wire_format = WireFormat::from_u16(r.read_u16().unwrap()).unwrap();
        let group_id = r.read_opaque_varint().unwrap();
        let epoch = r.read_u64().unwrap();
        let sender = Sender::decode_tls(&mut r).unwrap();
        let authenticated_data = r.read_opaque_varint().unwrap();
        assert!(authenticated_data.is_empty());
        assert_eq!(r.read_u8().unwrap(), ContentType::Commit as u8);
        let commit = Commit::decode_tls(&mut r).unwrap();
        let signature = r.read_opaque_varint().unwrap();
        let confirmation_tag = r.read_opaque_varint().unwrap();
        assert!(!r.has_remaining());

        let mut confirmed_in = unhex(&v["interim_transcript_hash_before"]);
        confirmed_in.extend(build_confirmed_transcript_hash_input(
            &commit,
            sender.leaf_index,
            &group_id,
            epoch,
            &signature,
            wire_format,
        ));
        let confirmed = crypto::sha256(&confirmed_in).to_vec();
        assert_eq!(confirmed, unhex(&v["confirmed_transcript_hash_after"]));
        assert_eq!(
            compute_confirmation_tag(&unhex(&v["confirmation_key"]), &confirmed),
            confirmation_tag
        );

        let mut interim_in = confirmed;
        interim_in.push(confirmation_tag.len() as u8);
        interim_in.extend(&confirmation_tag);
        assert_eq!(
            crypto::sha256(&interim_in).to_vec(),
            unhex(&v["interim_transcript_hash_after"])
        );
    }
    assert!(transcripts > 0);
}

#[test]
fn vector_tree_validation_and_operations() {
    for v in load_json("tree-validation.json") {
        if v["cipher_suite"].as_u64() != Some(1) {
            continue;
        }
        let tree_hex = unhex(&v["tree"]);
        let tree = RatchetTree::decode_tls(&mut TlsReader::new(&tree_hex)).unwrap();
        assert_eq!(treekem::parent_hash_fault(&tree), None);
        let group_id = unhex(&v["group_id"]);
        for leaf in 0..tree.leaf_count {
            if let Some(node) = tree.get_leaf(leaf) {
                assert!(
                    node.verify_signature(Some(&group_id), Some(leaf as u32)),
                    "leaf {leaf} signature"
                );
            }
        }

        let expected_hashes = v["tree_hashes"].as_array().unwrap();
        for (idx, exp_h) in expected_hashes.iter().enumerate() {
            assert_eq!(
                tree.tree_hash_node(idx).to_vec(),
                unhex(exp_h),
                "node {idx}"
            );
        }
        let expected_res = v["resolutions"].as_array().unwrap();
        for (idx, exp_r) in expected_res.iter().enumerate() {
            let exp_vec: Vec<usize> = exp_r
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_u64().unwrap() as usize)
                .collect();
            assert_eq!(tree.resolution(idx), exp_vec, "resolution node {idx}");
        }
    }

    for v in load_json("tree-operations.json") {
        if v["cipher_suite"].as_u64() != Some(1) {
            continue;
        }
        let wrap_tree = |raw: &[u8]| RatchetTree::decode_tls(&mut TlsReader::new(raw)).unwrap();
        let mut tree = wrap_tree(&unhex(&v["tree_before"]));
        assert_eq!(tree.tree_hash().to_vec(), unhex(&v["tree_hash_before"]));
        let prop = Proposal::decode_tls(&mut TlsReader::new(&unhex(&v["proposal"]))).unwrap();
        match prop {
            Proposal::Add { key_package } => {
                tree.add_leaf(key_package.leaf_node).unwrap();
            }
            Proposal::Update { leaf_node } => {
                let sender = v["proposal_sender"].as_u64().unwrap() as usize;
                tree.update_leaf(sender, leaf_node);
            }
            Proposal::Remove { removed_leaf_index } => {
                tree.remove_leaf(removed_leaf_index as usize);
            }
            other => panic!("unexpected proposal in tree-operations: {other:?}"),
        }
        assert_eq!(tree.tree_hash().to_vec(), unhex(&v["tree_hash_after"]));
    }
}

#[test]
fn vector_messages_round_trip() {
    let msgs = load_json("messages.json");
    assert!(!msgs.is_empty());
    let mut tested_suite_1 = 0usize;
    for (idx, v) in msgs.iter().enumerate() {
        let rt_raw = unhex(&v["ratchet_tree"]);
        let tree = RatchetTree::decode_tls(&mut TlsReader::new(&rt_raw)).unwrap();
        assert_eq!(tree.to_tls_bytes(), rt_raw, "ratchet_tree {idx}");

        let w_raw = unhex(&v["mls_welcome"]);
        let wm = MlsMessage::decode_tls(&mut TlsReader::new(&w_raw)).unwrap();
        assert_eq!(wm.to_tls_bytes(), w_raw, "welcome {idx}");
        let w = Welcome::decode_tls(&mut TlsReader::new(&wm.payload)).unwrap();
        assert_eq!(w.to_tls_bytes(), wm.payload);

        let gi_raw = unhex(&v["mls_group_info"]);
        let gim = MlsMessage::decode_tls(&mut TlsReader::new(&gi_raw)).unwrap();
        let gi = GroupInfo::decode_tls(&mut TlsReader::new(&gim.payload)).unwrap();
        assert_eq!(gi.to_tls_bytes(), gim.payload);

        let kp_raw = unhex(&v["mls_key_package"]);
        let kpm = MlsMessage::decode_tls(&mut TlsReader::new(&kp_raw)).unwrap();
        if kpm.payload.len() >= 4
            && u16::from_be_bytes([kpm.payload[2], kpm.payload[3]]) == CIPHERSUITE_ID
        {
            tested_suite_1 += 1;
            let kp = MlsKeyPackage::decode_tls(&mut TlsReader::new(&kpm.payload)).unwrap();
            assert_eq!(kp.to_tls_bytes(), kpm.payload);
        }

        let gs_raw = unhex(&v["group_secrets"]);
        let gs = GroupSecrets::decode_tls(&mut TlsReader::new(&gs_raw)).unwrap();
        assert_eq!(gs.to_tls_bytes(), gs_raw);

        let c_raw = unhex(&v["commit"]);
        let c = Commit::decode_tls(&mut TlsReader::new(&c_raw)).unwrap();
        assert_eq!(c.to_tls_bytes(), c_raw);
    }
    assert!(tested_suite_1 > 0);
}

#[test]
fn vector_passive_client_welcome() {
    let mut joined = 0usize;
    for (i, v) in load_json("passive-client-welcome.json")
        .into_iter()
        .enumerate()
    {
        if v["cipher_suite"].as_u64() != Some(1) {
            continue;
        }
        if !v["external_psks"].as_array().unwrap().is_empty() {
            continue;
        }
        let kp_msg =
            MlsMessage::decode_tls(&mut TlsReader::new(&unhex(&v["key_package"]))).unwrap();
        let kp = MlsKeyPackage::decode_tls(&mut TlsReader::new(&kp_msg.payload)).unwrap();
        let sig_seed: [u8; 32] = unhex(&v["signature_priv"]).try_into().unwrap();
        let sig_kp = crypto::ed25519_keypair_from_seed(&sig_seed);
        let bundle = hushroom_cordn::mls::messages::KeyPackageBundle {
            key_package: kp,
            init_private_key: unhex(&v["init_priv"]),
            encryption_private_key: unhex(&v["encryption_priv"]),
            signature_private_key: sig_kp.private_key.clone(),
        };
        let ext_tree = v.get("ratchet_tree").and_then(Value::as_str).map(|s| {
            let raw = hex::decode(s).unwrap();
            RatchetTree::decode_tls(&mut TlsReader::new(&raw)).unwrap()
        });
        let g = MlsGroup::process_welcome(
            &unhex(&v["welcome"]),
            &bundle,
            ext_tree.as_ref(),
            Default::default(),
        )
        .unwrap_or_else(|e| panic!("passive welcome case {i} failed: {e}"));
        assert_eq!(
            g.epoch_secrets.epoch_authenticator,
            unhex(&v["initial_epoch_authenticator"])
        );
        joined += 1;
    }
    // Half of the suite's eight cases need a pre-shared key.
    assert_eq!(joined, 4);
}

fn bundle_of(v: &Value) -> KeyPackageBundle {
    let kp_msg = MlsMessage::decode_tls(&mut TlsReader::new(&unhex(&v["key_package"]))).unwrap();
    let kp = MlsKeyPackage::decode_tls(&mut TlsReader::new(&kp_msg.payload)).unwrap();
    let sig_seed: [u8; 32] = unhex(&v["signature_priv"]).try_into().unwrap();
    KeyPackageBundle {
        key_package: kp,
        init_private_key: unhex(&v["init_priv"]),
        encryption_private_key: unhex(&v["encryption_priv"]),
        signature_private_key: crypto::ed25519_keypair_from_seed(&sig_seed)
            .private_key
            .clone(),
    }
}

/// Joins by the Welcome of each suite-1 case and follows every epoch after
/// it. Returns how many cases and how many commits were followed.
fn follow_passive_client(file: &str) -> (usize, usize) {
    let (mut cases, mut commits) = (0usize, 0usize);
    for (i, v) in load_json(file).into_iter().enumerate() {
        if v["cipher_suite"].as_u64() != Some(CIPHERSUITE_ID as u64) {
            continue;
        }
        if !v["external_psks"].as_array().unwrap().is_empty() {
            continue;
        }
        cases += 1;
        let ext_tree = v.get("ratchet_tree").and_then(Value::as_str).map(|s| {
            let raw = hex::decode(s).unwrap();
            RatchetTree::decode_tls(&mut TlsReader::new(&raw)).unwrap()
        });
        let mut g = MlsGroup::process_welcome(
            &unhex(&v["welcome"]),
            &bundle_of(&v),
            ext_tree.as_ref(),
            Default::default(),
        )
        .unwrap_or_else(|e| panic!("{file} case {i} welcome failed: {e}"));
        g.enforce_lifetimes = false;
        assert_eq!(
            g.epoch_secrets.epoch_authenticator,
            unhex(&v["initial_epoch_authenticator"])
        );
        for (n, ep) in v["epochs"].as_array().unwrap().iter().enumerate() {
            for p_hex in ep["proposals"].as_array().unwrap() {
                g.process(&unhex(p_hex), None)
                    .unwrap_or_else(|e| panic!("{file} case {i} epoch {n} proposal failed: {e}"));
            }
            g.process(&unhex(&ep["commit"]), None)
                .unwrap_or_else(|e| panic!("{file} case {i} epoch {n} commit failed: {e}"));
            assert_eq!(
                g.epoch_secrets.epoch_authenticator,
                unhex(&ep["epoch_authenticator"]),
                "{file} case {i} epoch {n} authenticator mismatch"
            );
            commits += 1;
        }
    }
    (cases, commits)
}

/// Every case of this file for our suite joins with a pre-shared key
/// (RFC 9420 section 8.4), which this client does not have, so none of them
/// can be followed. The test stays, ignored, as the record of that: it used
/// to pass by skipping all of them.
#[test]
#[ignore = "needs pre-shared keys, which this client does not support"]
fn vector_passive_client_handling_commit() {
    let cases: Vec<Value> = load_json("passive-client-handling-commit.json")
        .into_iter()
        .filter(|v| v["cipher_suite"].as_u64() == Some(CIPHERSUITE_ID as u64))
        .collect();
    assert!(!cases.is_empty());
    for v in &cases {
        MlsGroup::process_welcome(
            &unhex(&v["welcome"]),
            &bundle_of(v),
            None,
            Default::default(),
        )
        .expect("a Welcome that needs a pre-shared key");
    }
}

/// Two hundred epochs of adds, updates and removes in one group: the tree
/// gains and loses whole branches, which the short cases never do.
#[test]
fn vector_passive_client_random() {
    let (cases, commits) = follow_passive_client("passive-client-random.json");
    assert_eq!((cases, commits), (1, 200));
}

// =========================================================================
// TreeKEM (RFC 9420 section 7) against treekem.json
// =========================================================================

struct TreeMember {
    index: usize,
    encryption_priv: Vec<u8>,
    signature_priv: Vec<u8>,
    path_keys: BTreeMap<usize, Vec<u8>>,
}

fn parent_key(tree: &RatchetTree, node: usize) -> Vec<u8> {
    match tree.get_node(node) {
        Some(TreeNode::Parent(parent)) => parent.encryption_key.clone(),
        other => panic!("node {node} is not a parent: {other:?}"),
    }
}

#[test]
fn vector_treekem() {
    let (mut cases, mut paths, mut skipped_nodes) = (0usize, 0usize, 0usize);
    for (i, v) in load_json("treekem.json").into_iter().enumerate() {
        if v["cipher_suite"].as_u64() != Some(CIPHERSUITE_ID as u64) {
            continue;
        }
        cases += 1;
        let group_id = unhex(&v["group_id"]);
        let tree =
            RatchetTree::decode_tls(&mut TlsReader::new(&unhex(&v["ratchet_tree"]))).unwrap();
        assert_eq!(treekem::parent_hash_fault(&tree), None, "case {i}");
        let context = |tree_hash: Vec<u8>| {
            GroupContext {
                version: 1,
                cipher_suite: CIPHERSUITE_ID,
                group_id: group_id.clone(),
                epoch: v["epoch"].as_u64().unwrap(),
                tree_hash,
                confirmed_transcript_hash: unhex(&v["confirmed_transcript_hash"]),
                extensions: Vec::new(),
            }
            .to_tls_bytes()
        };

        // Each member's private state fits the public tree.
        let members: Vec<TreeMember> = v["leaves_private"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                let index = m["index"].as_u64().unwrap() as usize;
                let encryption_priv = unhex(&m["encryption_priv"]);
                assert_eq!(
                    crypto::x25519_public_from_private(&encryption_priv).unwrap(),
                    tree.get_leaf(index).unwrap().encryption_key
                );
                let mut path_keys = BTreeMap::new();
                for held in m["path_secrets"].as_array().unwrap() {
                    let node = held["node"].as_u64().unwrap() as usize;
                    let node_secret =
                        crypto::derive_secret(&unhex(&held["path_secret"]), "node").unwrap();
                    let pair = crypto::hpke_derive_key_pair(&node_secret).unwrap();
                    assert_eq!(
                        pair.public_key,
                        parent_key(&tree, node),
                        "case {i} node {node}"
                    );
                    path_keys.insert(node, pair.private_key.clone());
                }
                TreeMember {
                    index,
                    encryption_priv,
                    signature_priv: unhex(&m["signature_priv"]),
                    path_keys,
                }
            })
            .collect();

        for u in v["update_paths"].as_array().unwrap() {
            paths += 1;
            let sender = u["sender"].as_u64().unwrap() as usize;
            let path =
                UpdatePath::decode_tls(&mut TlsReader::new(&unhex(&u["update_path"]))).unwrap();
            let full = tree_math::direct_path(sender, tree.leaf_count).len();

            // Somebody else's path, taken in by every other member.
            let mut after = tree.clone();
            treekem::merge_update_path(&mut after, sender, &path)
                .unwrap_or_else(|e| panic!("case {i} sender {sender} merge: {e}"));
            assert_eq!(after.tree_hash().to_vec(), unhex(&u["tree_hash_after"]));
            assert_eq!(treekem::parent_hash_fault(&after), None);
            skipped_nodes += full - path.nodes.len();
            let ctx = context(after.tree_hash().to_vec());
            let expected = u["path_secrets"].as_array().unwrap();
            for m in members.iter().filter(|m| m.index != sender) {
                let opened = treekem::open_update_path(
                    &after,
                    sender,
                    m.index,
                    &path.nodes,
                    &ctx,
                    &HashSet::new(),
                    &m.encryption_priv,
                    &m.path_keys,
                )
                .unwrap_or_else(|e| panic!("case {i} sender {sender} leaf {}: {e}", m.index));
                assert_eq!(opened.steps[0].path_secret, unhex(&expected[m.index]));
                assert_eq!(
                    opened.commit_secret,
                    unhex(&u["commit_secret"]),
                    "case {i} sender {sender} leaf {}",
                    m.index
                );
            }

            // A path of our own from the same place, taken in by the rest.
            let me = members.iter().find(|m| m.index == sender).unwrap();
            let mut ours = tree.clone();
            let old_leaf = tree.get_leaf(sender).unwrap().clone();
            let sealed = treekem::seal_update_path(
                &mut ours,
                sender,
                &crypto::random_bytes(32),
                &HashSet::new(),
                |parent_hash| {
                    let mut leaf = LeafNode {
                        encryption_key: crypto::x25519_generate().public_key.clone(),
                        leaf_node_source: LeafNodeSource::Commit,
                        lifetime: None,
                        parent_hash: Some(parent_hash),
                        signature: Vec::new(),
                        ..old_leaf
                    };
                    let tbs = leaf.encode_tbs(Some(&group_id), Some(sender as u32));
                    leaf.signature =
                        crypto::sign_with_label(&me.signature_priv, "LeafNodeTBS", &tbs).unwrap();
                    Ok(leaf)
                },
                |tree| context(tree.tree_hash().to_vec()),
            )
            .unwrap();
            assert_eq!(treekem::parent_hash_fault(&ours), None);
            let mut merged = tree.clone();
            treekem::merge_update_path(&mut merged, sender, &sealed.update_path).unwrap();
            assert_eq!(merged.tree_hash(), ours.tree_hash());
            let ctx = context(ours.tree_hash().to_vec());
            for m in members.iter().filter(|m| m.index != sender) {
                let opened = treekem::open_update_path(
                    &merged,
                    sender,
                    m.index,
                    &sealed.update_path.nodes,
                    &ctx,
                    &HashSet::new(),
                    &m.encryption_priv,
                    &m.path_keys,
                )
                .unwrap();
                assert_eq!(opened.commit_secret, sealed.secrets.commit_secret);
            }
        }
    }
    assert!(cases > 0 && paths > 0);
    // The cases only say something about gaps if some paths skip a node.
    assert!(skipped_nodes > 0, "no case has a filtered direct path");
}

/// A gap in the middle of a committer's path. Leaves 2 and 3 are gone, so
/// for leaf 0 the node above them is skipped and the path is nodes 1 and 7.
/// RFC 9420 section 7.4: the secret of node 7 comes straight from that of
/// node 1, with no step spent on the skipped node between them.
#[test]
fn a_gap_in_the_path_costs_no_derivation_step() {
    let v = load_json("treekem.json")
        .into_iter()
        .find(|v| {
            v["cipher_suite"].as_u64() == Some(CIPHERSUITE_ID as u64)
                && v["leaves_private"].as_array().unwrap().len() == 8
        })
        .expect("a full tree of eight");
    let group_id = unhex(&v["group_id"]);
    let mut tree =
        RatchetTree::decode_tls(&mut TlsReader::new(&unhex(&v["ratchet_tree"]))).unwrap();
    assert_eq!(tree.leaf_count, 8);
    tree.remove_leaf(2);
    tree.remove_leaf(3);
    assert_eq!(tree.filtered_direct_path(0).0, vec![1, 7]);
    assert_eq!(tree_math::direct_path(0, 8), vec![1, 3, 7]);

    let members = v["leaves_private"].as_array().unwrap();
    let signature_priv = unhex(&members[0]["signature_priv"]);
    let old_leaf = tree.get_leaf(0).unwrap().clone();
    let before = tree.clone();
    let context = |tree: &RatchetTree| tree.tree_hash().to_vec();
    let sealed = treekem::seal_update_path(
        &mut tree,
        0,
        &[9u8; 32],
        &HashSet::new(),
        |parent_hash| {
            let mut leaf = LeafNode {
                encryption_key: crypto::x25519_generate().public_key.clone(),
                leaf_node_source: LeafNodeSource::Commit,
                lifetime: None,
                parent_hash: Some(parent_hash),
                signature: Vec::new(),
                ..old_leaf
            };
            let tbs = leaf.encode_tbs(Some(&group_id), Some(0));
            leaf.signature = crypto::sign_with_label(&signature_priv, "LeafNodeTBS", &tbs).unwrap();
            Ok(leaf)
        },
        context,
    )
    .unwrap();

    let steps = &sealed.secrets.steps;
    assert_eq!(steps.iter().map(|s| s.node).collect::<Vec<_>>(), vec![1, 7]);
    assert_eq!(steps[0].path_secret, vec![9u8; 32]);
    assert_eq!(
        steps[1].path_secret,
        crypto::derive_secret(&steps[0].path_secret, "path").unwrap()
    );
    assert_eq!(
        sealed.secrets.commit_secret,
        crypto::derive_secret(&steps[1].path_secret, "path").unwrap()
    );
    assert!(tree.get_node(3).is_none());

    // The neighbour at leaf 1 and a member across the tree both follow it.
    let mut merged = before;
    treekem::merge_update_path(&mut merged, 0, &sealed.update_path).unwrap();
    assert_eq!(merged.tree_hash(), tree.tree_hash());
    for reader in [1usize, 6] {
        let m = &members[reader];
        assert_eq!(m["index"].as_u64(), Some(reader as u64));
        let mut path_keys = BTreeMap::new();
        for held in m["path_secrets"].as_array().unwrap() {
            let node_secret = crypto::derive_secret(&unhex(&held["path_secret"]), "node").unwrap();
            path_keys.insert(
                held["node"].as_u64().unwrap() as usize,
                crypto::hpke_derive_key_pair(&node_secret)
                    .unwrap()
                    .private_key
                    .clone(),
            );
        }
        let opened = treekem::open_update_path(
            &merged,
            0,
            reader,
            &sealed.update_path.nodes,
            &context(&merged),
            &HashSet::new(),
            &unhex(&m["encryption_priv"]),
            &path_keys,
        )
        .unwrap();
        assert_eq!(
            opened.commit_secret, sealed.secrets.commit_secret,
            "leaf {reader}"
        );
    }
}

// =========================================================================
// Message protection (RFC 9420 section 6) against message-protection.json
// =========================================================================

/// A receiver at leaf 0 of a two-member group whose other member, at leaf 1,
/// is the sender the vector's messages come from.
fn receiver_of(v: &Value) -> MlsGroup {
    let mut g = MlsGroup::create(
        b"receiver".to_vec(),
        unhex(&v["group_id"]),
        Vec::new(),
        Default::default(),
        Default::default(),
    )
    .unwrap();
    let mut sender = g.tree.get_leaf(0).unwrap().clone();
    sender.signature_key = unhex(&v["signature_pub"]);
    sender.encryption_key = crypto::x25519_generate().public_key.clone();
    g.tree.add_leaf(sender).unwrap();
    g.group_context.epoch = v["epoch"].as_u64().unwrap();
    g.group_context.tree_hash = unhex(&v["tree_hash"]);
    g.group_context.confirmed_transcript_hash = unhex(&v["confirmed_transcript_hash"]);
    g.group_context.extensions = Vec::new();
    g.epoch_secrets.sender_data_secret = unhex(&v["sender_data_secret"]);
    g.epoch_secrets.membership_key = unhex(&v["membership_key"]);
    g.epoch_secrets.encryption_secret = unhex(&v["encryption_secret"]);
    g.secret_tree = SecretTree::new(&g.epoch_secrets.encryption_secret, 2);
    g
}

fn tampered(bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let last = out.len() - 1;
    out[last] ^= 0x01;
    out
}

#[test]
fn vector_message_protection() {
    let mut cases = 0usize;
    for v in load_json("message-protection.json") {
        if v["cipher_suite"].as_u64() != Some(CIPHERSUITE_ID as u64) {
            continue;
        }
        cases += 1;

        // An application message opens to the plaintext, signature and all.
        let opened = receiver_of(&v)
            .process(&unhex(&v["application_priv"]), None)
            .unwrap();
        assert_eq!(opened.sender_leaf_index, 1);
        assert_eq!(opened.content, unhex(&v["application"]));
        assert!(
            receiver_of(&v)
                .process(&tampered(&unhex(&v["application_priv"])), None)
                .is_err()
        );

        // A public proposal passes its signature and membership tag.
        let mut g = receiver_of(&v);
        let opened = g.process(&unhex(&v["proposal_pub"]), None).unwrap();
        assert_eq!(opened.content, unhex(&v["proposal"]));
        assert_eq!(g.pending_proposals.len(), 1);
        assert!(matches!(
            receiver_of(&v).process(&tampered(&unhex(&v["proposal_pub"])), None),
            Err(GroupError::Undecryptable(_))
        ));

        // The commit is not one of this made-up group, so it cannot be
        // applied. It is refused at the last check there is, the confirmation
        // tag, which is past the membership tag, the decryption and the
        // signature; a changed copy is refused before it gets that far.
        for form in ["commit_pub", "commit_priv"] {
            match receiver_of(&v).process(&unhex(&v[form]), None) {
                Err(GroupError::Invalid(why)) => {
                    assert!(why.contains("Confirmation tag"), "{form}: {why}")
                }
                other => panic!("{form}: {other:?}"),
            }
            assert!(matches!(
                receiver_of(&v).process(&tampered(&unhex(&v[form])), None),
                Err(GroupError::Undecryptable(_))
            ));
        }

        // A private proposal decrypts and decodes. Only a member's own
        // leaving is taken that way here, so this one is then turned down.
        match receiver_of(&v).process(&unhex(&v["proposal_priv"]), None) {
            Err(GroupError::Invalid(why)) => assert!(why.contains("SelfRemove"), "{why}"),
            other => panic!("proposal_priv: {other:?}"),
        }
    }
    assert!(cases > 0);
}

// =========================================================================
// Welcomes and messages made by other MLS libraries
// =========================================================================

/// Joins by a Welcome another library made, then reads what its sender wrote.
fn join_and_read(file: &str, exporter: fn(&Value) -> Value, known: HashSet<u16>) {
    let text = std::fs::read_to_string(mls_vectors_dir().join(file)).expect(file);
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["cipher_suite"].as_u64(), Some(CIPHERSUITE_ID as u64));
    let mut g =
        MlsGroup::process_welcome(&unhex(&v["welcome"]), &bundle_of(&v["joiner"]), None, known)
            .unwrap_or_else(|e| panic!("{file}: welcome failed: {e}"));
    g.enforce_lifetimes = false;

    let exporter = exporter(&v);
    let secret = g
        .exporter_secret(
            exporter["label"].as_str().unwrap(),
            &unhex(&exporter["context"]),
            exporter["length"].as_u64().unwrap() as usize,
        )
        .unwrap();
    assert_eq!(secret, unhex(&exporter["secret"]), "{file}: exporter");

    let messages = v["app_messages_alice_to_bob"].as_array().unwrap();
    assert!(!messages.is_empty());
    for (n, m) in messages.iter().enumerate() {
        let opened = g
            .process(&unhex(&m["private_message"]), None)
            .unwrap_or_else(|e| panic!("{file}: message {n} failed: {e}"));
        assert_eq!(
            opened.content,
            unhex(&m["plaintext"]),
            "{file}: message {n}"
        );
    }
}

#[test]
fn welcome_from_openmls_is_joined_and_read() {
    join_and_read(
        "mdk-welcome.json",
        |v| v["exporter"].clone(),
        Default::default(),
    );
}

#[test]
fn welcome_from_ts_mls_is_joined_and_read() {
    join_and_read(
        "tsmls-welcome.json",
        |v| v["exporter"].clone(),
        Default::default(),
    );
}

/// A group in Marmot's current profile: an application data dictionary in the
/// group context and required capabilities this client has to meet.
#[test]
fn welcome_in_the_marmot_profile_is_joined_and_read() {
    join_and_read(
        "marmot-current-profile.json",
        |v| v["exporters"]["group_event"].clone(),
        hushroom_cordn::mls::cordn_known_extensions(),
    );
}

// =========================================================================
// TsMlsInteropTest parity against staircase/conformance/fixtures/gen/*
// =========================================================================

fn join_fixture(welcome_b64: &str, kp_bin: &str, privkp_bin: &str) -> CordnGroup {
    let mut g =
        CordnGroup::join_from_welcome(&f_b64(welcome_b64), &f_bytes(kp_bin), &f_bytes(privkp_bin))
            .expect("join fixture");
    g.inner.enforce_lifetimes = false;
    g
}

#[test]
fn tsmls_key_packages_decode_and_refs_match() {
    let info = inspect_key_package(&f_bytes("bob-kp.bin")).unwrap();
    assert_eq!(info.identity_hex, f_text("bob.pk"));
    assert_eq!(info.kp_ref_hex, f_text("bob-kpref.hex"));
    assert!(!info.is_last_resort);
    assert!(info.advertised_extensions.contains(&0xC04D));

    let lr = inspect_key_package(&f_bytes("bob-lastresort-kp.bin")).unwrap();
    assert!(lr.is_last_resort);
    assert_eq!(lr.kp_ref_hex, f_text("bob-lastresort-kpref.hex"));

    // KeyPackageBundleCodec encode/decode round trip
    let orig_kp = f_bytes("bob-kp.bin");
    let orig_priv = f_bytes("bob-privkp.bin");
    let decoded = decode_key_package_bundle(&orig_kp, &orig_priv).unwrap();
    assert_eq!(encode_key_package_bundle(&decoded).unwrap(), orig_priv);
}

#[test]
fn tsmls_join_and_follow_history() {
    let alice = f_text("alice.pk");
    let bob = f_text("bob.pk");
    let mut g = join_fixture("welcome.b64", "bob-kp.bin", "bob-privkp.bin");
    assert_eq!(g.gid(), f_text("gid"));
    assert_eq!(g.epoch(), 1);
    assert_eq!(g.metadata().unwrap(), f_meta("meta-1.json"));
    assert_eq!(
        g.exporter_group_payload().unwrap(),
        f_hex("exporter-e1.hex")
    );

    // Epoch-0 sealed commit cannot open at epoch 1
    assert!(matches!(
        SealedPayload::unseal_or_plain(
            &g.exporter_group_payload().unwrap(),
            &f_text("commit-add-sealed.b64")
        ),
        UnsealedPayload::Failed(_)
    ));

    // app-1 plain + sealed
    let plain1 = f_b64("app-1.b64");
    let unsealed1 = SealedPayload::unseal_or_plain(
        &g.exporter_group_payload().unwrap(),
        &f_text("app-1-sealed.b64"),
    );
    assert_eq!(unsealed1, UnsealedPayload::Sealed(plain1.clone()));
    let r1 = g.process_with_admin_policy(&plain1);
    match r1 {
        ProcessOutcome::Application {
            sender_identity_hex,
            authenticated_data,
            payload,
            ..
        } => {
            assert_eq!(sender_identity_hex, alice);
            assert_eq!(authenticated_data, alice.as_bytes());
            let env1 = Envelope::decode(&payload).unwrap();
            let exp1: Value = serde_json::from_str(&f_text("envelope-1.json")).unwrap();
            assert_eq!(env1.id, exp1["id"].as_str().unwrap());
            assert_eq!(env1.content, "hello from ts-mls");
            assert_eq!(env1.kind, 9);
        }
        other => panic!("unexpected app-1 outcome: {other:?}"),
    }

    // metadata commit -> epoch 2
    let meta_commit = match SealedPayload::unseal_or_plain(
        &g.exporter_group_payload().unwrap(),
        &f_text("commit-meta-sealed.b64"),
    ) {
        UnsealedPayload::Sealed(m) => m,
        other => panic!("unseal meta commit: {other:?}"),
    };
    match g.process_with_admin_policy(&meta_commit) {
        ProcessOutcome::CommitApplied { proposals, .. } => {
            assert_eq!(g.epoch(), 2);
            let meta2 = f_meta("meta-2.json");
            assert_eq!(g.metadata().unwrap(), meta2);
            assert!(proposals.iter().any(|p| matches!(
                p,
                ProposalSummary::GroupContextExtensions { new_metadata: Some(m) } if m == &meta2
            )));
            assert_eq!(
                g.exporter_group_payload().unwrap(),
                f_hex("exporter-e2.hex")
            );
        }
        other => panic!("unexpected meta commit outcome: {other:?}"),
    }

    // app-2 sealed at epoch 2
    let app2 = match SealedPayload::unseal_or_plain(
        &g.exporter_group_payload().unwrap(),
        &f_text("app-2-sealed.b64"),
    ) {
        UnsealedPayload::Sealed(m) => m,
        other => panic!("unseal app-2: {other:?}"),
    };
    match g.process_with_admin_policy(&app2) {
        ProcessOutcome::Application { payload, .. } => {
            assert_eq!(
                Envelope::decode(&payload).unwrap().content,
                "reply at epoch 2 ✨"
            );
        }
        other => panic!("unexpected app-2: {other:?}"),
    }

    // bob's sibling message from ts-mls (own_leaf_index allowed!)
    match g.process_with_admin_policy(&f_b64("app-bob.b64")) {
        ProcessOutcome::Application {
            sender_identity_hex,
            payload,
            ..
        } => {
            assert_eq!(sender_identity_hex, bob);
            assert_eq!(Envelope::decode(&payload).unwrap().content, "🔥");
        }
        other => panic!("unexpected app-bob: {other:?}"),
    }

    // remove commit -> removed_self
    match g.process_with_admin_policy(&f_b64("commit-remove.b64")) {
        ProcessOutcome::CommitApplied {
            removed_self,
            new_epoch,
            proposals,
            ..
        } => {
            assert!(removed_self);
            assert_eq!(new_epoch, 3);
            assert!(proposals.iter().any(|p| matches!(
                p,
                ProposalSummary::Remove { identity_hex: Some(id), .. } if id == &bob
            )));
        }
        other => panic!("unexpected commit-remove: {other:?}"),
    }
}

#[test]
fn tsmls_import_client_states_grow_holes_far_and_replace() {
    let alice = f_text("alice.pk");
    let bob = f_text("bob.pk");

    // 1. Alice & Bob ClientState import + continue
    let mut a =
        CordnGroup::from_ts_mls_client_state(&f_b64("alice-state-e2b.b64"), &BTreeMap::new())
            .unwrap();
    a.inner.enforce_lifetimes = false;
    assert_eq!(a.epoch(), 2);
    assert_eq!(
        a.exporter_group_payload().unwrap(),
        f_hex("exporter-e2.hex")
    );
    match a.process_with_admin_policy(&f_b64("app-bob.b64")) {
        ProcessOutcome::Application {
            sender_identity_hex,
            payload,
            ..
        } => {
            assert_eq!(sender_identity_hex, bob);
            assert_eq!(Envelope::decode(&payload).unwrap().content, "🔥");
        }
        other => panic!("app-bob on imported state: {other:?}"),
    }
    let bob_leaf = a
        .members()
        .into_iter()
        .find(|(_, id)| id == &bob)
        .unwrap()
        .0;
    let rm = a.commit_remove_member(bob_leaf).unwrap();
    assert_eq!(rm.new_epoch, 3);
    assert_eq!(
        a.members()
            .into_iter()
            .map(|(_, id)| id)
            .collect::<Vec<_>>(),
        vec![alice.clone()]
    );
    let once = a.ts_mls_client_state().unwrap();
    let re_imported = CordnGroup::from_ts_mls_client_state(&once, &BTreeMap::new()).unwrap();
    assert_eq!(once, re_imported.ts_mls_client_state().unwrap());

    // 2. Padded 3-member SecretTree
    assert_eq!(f_text("three-leafwidth.txt").parse::<usize>().unwrap(), 4);
    let g3 = CordnGroup::from_ts_mls_client_state(&f_b64("three-state-e1.b64"), &BTreeMap::new())
        .unwrap();
    assert_eq!(g3.epoch(), 1);
    assert_eq!(g3.members().len(), 3);
    assert_eq!(
        g3.exporter_group_payload().unwrap(),
        f_hex("three-exporter-e1.hex")
    );

    // 3. Grow commits
    for mut g in [
        join_fixture("grow-welcome.b64", "grow-b-kp.bin", "grow-b-privkp.bin"),
        CordnGroup::from_ts_mls_client_state(&f_b64("grow-bob-state-e1.b64"), &BTreeMap::new())
            .unwrap(),
    ] {
        g.inner.enforce_lifetimes = false;
        assert_eq!(g.epoch(), 1);
        assert_eq!(
            g.exporter_group_payload().unwrap(),
            f_hex("grow-exporter-e1.hex")
        );
        assert!(matches!(
            g.process_with_admin_policy(&f_b64("grow-commit-2.b64")),
            ProcessOutcome::CommitApplied { new_epoch: 2, .. }
        ));
        assert_eq!(g.members().len(), 5);
        assert_eq!(
            g.exporter_group_payload().unwrap(),
            f_hex("grow-exporter-e2.hex")
        );
        assert!(matches!(
            g.process_with_admin_policy(&f_b64("grow-commit-3.b64")),
            ProcessOutcome::CommitApplied { new_epoch: 3, .. }
        ));
        assert_eq!(g.members().len(), 6);
        assert_eq!(
            g.exporter_group_payload().unwrap(),
            f_hex("grow-exporter-e3.hex")
        );
    }

    // 4. Holes commits (add into blank leaves)
    for mut g in [
        join_fixture("holes-welcome.b64", "holes-b-kp.bin", "holes-b-privkp.bin"),
        CordnGroup::from_ts_mls_client_state(&f_b64("holes-bob-state-e1.b64"), &BTreeMap::new())
            .unwrap(),
    ] {
        g.inner.enforce_lifetimes = false;
        assert_eq!(
            g.exporter_group_payload().unwrap(),
            f_hex("holes-exporter-e1.hex")
        );
        for n in 2..=4 {
            assert!(matches!(
                g.process_with_admin_policy(&f_b64(&format!("holes-commit-{n}.b64"))),
                ProcessOutcome::CommitApplied { .. }
            ));
            assert_eq!(g.epoch(), n as u64);
            assert_eq!(
                g.exporter_group_payload().unwrap(),
                f_hex(&format!("holes-exporter-e{n}.hex"))
            );
        }
        assert_eq!(
            g.members().len(),
            f_text("holes-final-members.txt").parse::<usize>().unwrap()
        );
    }

    // 5. Far ancestor add
    let mut g_far = join_fixture("far-welcome.b64", "far-b-kp.bin", "far-b-privkp.bin");
    for n in 2..=3 {
        assert!(matches!(
            g_far.process_with_admin_policy(&f_b64(&format!("far-commit-{n}.b64"))),
            ProcessOutcome::CommitApplied { .. }
        ));
    }
    assert_eq!(
        g_far.exporter_group_payload().unwrap(),
        f_hex("far-exporter-e3.hex")
    );

    // 6. Replace (Remove + Add same member in one commit) + swapped commit
    let victim = f_text("replace-victim.pk");
    let mut g_rep = join_fixture(
        "replace-welcome.b64",
        "replace-k-kp.bin",
        "replace-k-privkp.bin",
    );
    assert_eq!(
        g_rep.exporter_group_payload().unwrap(),
        f_hex("replace-exporter-e1.hex")
    );
    let victim_leaf = g_rep
        .members()
        .into_iter()
        .find(|(_, id)| id == &victim)
        .unwrap()
        .0;
    assert_eq!(
        victim_leaf,
        f_text("replace-victim-leaf.txt").parse::<u32>().unwrap()
    );

    match g_rep.process_with_admin_policy(&f_b64("replace-ts-commit.b64")) {
        ProcessOutcome::CommitApplied { new_epoch: 2, .. } => {}
        other => panic!("replace commit failed: {other:?}"),
    }
    assert_eq!(
        g_rep.exporter_group_payload().unwrap(),
        f_hex("replace-ts-exporter-e2.hex")
    );
    let mut c_rep = join_fixture(
        "replace-ts-welcome.b64",
        "replace-new-kp.bin",
        "replace-new-privkp.bin",
    );
    assert_eq!(c_rep.epoch(), 2);
    assert_eq!(
        c_rep.exporter_group_payload().unwrap(),
        f_hex("replace-ts-exporter-e2.hex")
    );
    let _ = &mut c_rep;

    // Swapped Welcome must fail for victim's new KP
    assert!(
        CordnGroup::join_from_welcome(
            &f_b64("replace-ts-swapped-welcome.b64"),
            &f_bytes("replace-new-kp.bin"),
            &f_bytes("replace-new-privkp.bin"),
        )
        .is_err()
    );

    // Self create -> add -> snapshot -> restore -> encrypt/decrypt round-trip
    let a_pk = "aa".repeat(32);
    let b_pk = "bb".repeat(32);
    let b_gen = generate_cordn_key_package(&b_pk, false).unwrap();
    let mut creator = CordnGroup::create(
        "rust-gid",
        &a_pk,
        Some(&GroupMetadata {
            name: "Rust Group".into(),
            admin_pubkeys: vec![a_pk.clone()],
            ..Default::default()
        }),
    )
    .unwrap();
    let add = creator.commit_add_members(&[&b_gen.kp_bytes]).unwrap();
    let mut joiner = CordnGroup::join_from_welcome(
        add.welcome_bytes.as_deref().unwrap(),
        &b_gen.kp_bytes,
        &b_gen.bundle_bytes,
    )
    .unwrap();
    assert_eq!(
        creator.exporter_group_payload().unwrap(),
        joiner.exporter_group_payload().unwrap()
    );
    let ct = creator
        .encrypt_application(b"hello from rust mls", a_pk.as_bytes())
        .unwrap();
    match joiner.process_with_admin_policy(&ct) {
        ProcessOutcome::Application { payload, .. } => assert_eq!(payload, b"hello from rust mls"),
        other => panic!("joiner decrypt failed: {other:?}"),
    }
    let snap = creator.snapshot().unwrap();
    let restored = CordnGroup::restore_snapshot(&snap).unwrap();
    assert_eq!(restored.epoch(), 1);
    assert_eq!(
        restored.exporter_group_payload().unwrap(),
        joiner.exporter_group_payload().unwrap()
    );
    let _ = (
        import_ts_mls_client_state,
        export_ts_mls_client_state,
        ClientStateExtras::default(),
    );
}
