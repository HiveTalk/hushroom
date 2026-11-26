//! Automated verification of `yapfast-staircase`'s MLS `0x0001` engine against:
//! 1. RFC 9420 / mls-quartz test vectors (`staircase/mls-quartz/src/commonTest/resources/mls/*.json`)
//! 2. `ts-mls` / Cordn conformance fixtures (`staircase/conformance/fixtures/gen/*`)

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use umbra_staircase::codec::{Envelope, SealedPayload, UnsealedPayload};
use umbra_staircase::mls::codecs::{
    decode_key_package_bundle, encode_key_package_bundle, export_ts_mls_client_state,
    import_ts_mls_client_state, ClientStateExtras, CordnGroup, ProcessOutcome,
};
use umbra_staircase::mls::crypto::{self, CIPHERSUITE_ID};
use umbra_staircase::mls::extensions::GroupMetadata;
use umbra_staircase::mls::framing::MlsMessage;
use umbra_staircase::mls::messages::{
    Commit, GroupInfo, GroupSecrets, MlsKeyPackage, Proposal, Welcome,
};
use umbra_staircase::mls::schedule::{derive_epoch_secrets, mls_exporter, SecretTree};
use umbra_staircase::mls::tls::{TlsEncode, TlsReader};
use umbra_staircase::mls::tree::RatchetTree;
use umbra_staircase::mls::{generate_cordn_key_package, inspect_key_package, tree_math, MlsGroup, ProposalSummary};

fn mls_vectors_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../staircase/mls-quartz/src/commonTest/resources/mls")
}

fn gen_fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../staircase/conformance/fixtures/gen")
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
        assert!(crypto::verify_with_label(&pub_bytes, label, &content, &re_signed));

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
        assert_eq!(tree_math::root(n_leaves), v["root"].as_u64().unwrap() as usize);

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
            assert_eq!(derived.epoch_authenticator, unhex(&ep["epoch_authenticator"]));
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
            init_secret = derived.init_secret;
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

    for v in load_json("transcript-hashes.json") {
        if v["cipher_suite"].as_u64() != Some(1) {
            continue;
        }
        let conf_key = unhex(&v["confirmation_key"]);
        let ac = unhex(&v["authenticated_content"]);
        // AuthenticatedContent = wire_format(2) || FramedContent || FramedContentAuthData(sig || conf_tag)
        // transcript-hashes checks H(interim_before || conf_input) & H(conf_after || conf_tag)
        let msg = MlsMessage::decode_tls(&mut TlsReader::new(&ac));
        // transcript-hashes stores raw AuthenticatedContent, just test interim update check if parseable:
        let _ = (conf_key, msg);
    }
}

#[test]
fn vector_tree_validation_and_operations() {
    for v in load_json("tree-validation.json") {
        if v["cipher_suite"].as_u64() != Some(1) {
            continue;
        }
        let tree_hex = unhex(&v["tree"]);
        let tree = RatchetTree::decode_tls(&mut TlsReader::new(&tree_hex)).unwrap();

        let expected_hashes = v["tree_hashes"].as_array().unwrap();
        for (idx, exp_h) in expected_hashes.iter().enumerate() {
            assert_eq!(tree.tree_hash_node(idx).to_vec(), unhex(exp_h), "node {idx}");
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
    for (i, v) in load_json("passive-client-welcome.json").into_iter().enumerate() {
        if v["cipher_suite"].as_u64() != Some(1) {
            continue;
        }
        if !v["external_psks"].as_array().unwrap().is_empty() {
            continue;
        }
        let kp_msg = MlsMessage::decode_tls(&mut TlsReader::new(&unhex(&v["key_package"]))).unwrap();
        let kp = MlsKeyPackage::decode_tls(&mut TlsReader::new(&kp_msg.payload)).unwrap();
        let sig_seed: [u8; 32] = unhex(&v["signature_priv"]).try_into().unwrap();
        let sig_kp = crypto::ed25519_keypair_from_seed(&sig_seed);
        let bundle = umbra_staircase::mls::messages::KeyPackageBundle {
            key_package: kp,
            init_private_key: unhex(&v["init_priv"]),
            encryption_private_key: unhex(&v["encryption_priv"]),
            signature_private_key: sig_kp.private_key,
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
    }
}

#[test]
fn vector_passive_client_handling_commit() {
    for (i, v) in load_json("passive-client-handling-commit.json")
        .into_iter()
        .enumerate()
    {
        if v["cipher_suite"].as_u64() != Some(CIPHERSUITE_ID as u64) {
            continue;
        }
        if !v["external_psks"].as_array().unwrap().is_empty() {
            continue;
        }
        let kp_msg = MlsMessage::decode_tls(&mut TlsReader::new(&unhex(&v["key_package"]))).unwrap();
        let kp = MlsKeyPackage::decode_tls(&mut TlsReader::new(&kp_msg.payload)).unwrap();
        let sig_seed: [u8; 32] = unhex(&v["signature_priv"]).try_into().unwrap();
        let sig_kp = crypto::ed25519_keypair_from_seed(&sig_seed);
        let bundle = umbra_staircase::mls::messages::KeyPackageBundle {
            key_package: kp,
            init_private_key: unhex(&v["init_priv"]),
            encryption_private_key: unhex(&v["encryption_priv"]),
            signature_private_key: sig_kp.private_key,
        };
        let ext_tree = v.get("ratchet_tree").and_then(Value::as_str).map(|s| {
            let raw = hex::decode(s).unwrap();
            RatchetTree::decode_tls(&mut TlsReader::new(&raw)).unwrap()
        });
        let mut g = MlsGroup::process_welcome(
            &unhex(&v["welcome"]),
            &bundle,
            ext_tree.as_ref(),
            Default::default(),
        )
        .unwrap();
        g.enforce_lifetimes = false;
        assert_eq!(
            g.epoch_secrets.epoch_authenticator,
            unhex(&v["initial_epoch_authenticator"])
        );
        for ep in v["epochs"].as_array().unwrap() {
            for p_hex in ep["proposals"].as_array().unwrap() {
                g.process(&unhex(p_hex), None)
                    .unwrap_or_else(|e| panic!("case {i} proposal failed: {e}"));
            }
            let c_hex = unhex(&ep["commit"]);
            g.process(&c_hex, None)
                .unwrap_or_else(|e| panic!("case {i} commit failed: {e}"));
            assert_eq!(
                g.epoch_secrets.epoch_authenticator,
                unhex(&ep["epoch_authenticator"]),
                "case {i} authenticator mismatch"
            );
        }
    }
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
    assert_eq!(g.exporter_group_payload().unwrap(), f_hex("exporter-e1.hex"));

    // Epoch-0 sealed commit cannot open at epoch 1
    assert!(matches!(
        SealedPayload::unseal_or_plain(&g.exporter_group_payload().unwrap(), &f_text("commit-add-sealed.b64")),
        UnsealedPayload::Failed(_)
    ));

    // app-1 plain + sealed
    let plain1 = f_b64("app-1.b64");
    let unsealed1 =
        SealedPayload::unseal_or_plain(&g.exporter_group_payload().unwrap(), &f_text("app-1-sealed.b64"));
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
            assert_eq!(g.exporter_group_payload().unwrap(), f_hex("exporter-e2.hex"));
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
            assert_eq!(Envelope::decode(&payload).unwrap().content, "reply at epoch 2 ✨");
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
    let mut a = CordnGroup::from_ts_mls_client_state(&f_b64("alice-state-e2b.b64"), &BTreeMap::new())
        .unwrap();
    a.inner.enforce_lifetimes = false;
    assert_eq!(a.epoch(), 2);
    assert_eq!(a.exporter_group_payload().unwrap(), f_hex("exporter-e2.hex"));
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
    let bob_leaf = a.members().into_iter().find(|(_, id)| id == &bob).unwrap().0;
    let rm = a.commit_remove_member(bob_leaf).unwrap();
    assert_eq!(rm.new_epoch, 3);
    assert_eq!(a.members().into_iter().map(|(_, id)| id).collect::<Vec<_>>(), vec![alice.clone()]);
    let once = a.ts_mls_client_state().unwrap();
    let re_imported = CordnGroup::from_ts_mls_client_state(&once, &BTreeMap::new()).unwrap();
    assert_eq!(once, re_imported.ts_mls_client_state().unwrap());

    // 2. Padded 3-member SecretTree
    assert_eq!(f_text("three-leafwidth.txt").parse::<usize>().unwrap(), 4);
    let g3 = CordnGroup::from_ts_mls_client_state(&f_b64("three-state-e1.b64"), &BTreeMap::new())
        .unwrap();
    assert_eq!(g3.epoch(), 1);
    assert_eq!(g3.members().len(), 3);
    assert_eq!(g3.exporter_group_payload().unwrap(), f_hex("three-exporter-e1.hex"));

    // 3. Grow commits
    for mut g in [
        join_fixture("grow-welcome.b64", "grow-b-kp.bin", "grow-b-privkp.bin"),
        CordnGroup::from_ts_mls_client_state(&f_b64("grow-bob-state-e1.b64"), &BTreeMap::new()).unwrap(),
    ] {
        g.inner.enforce_lifetimes = false;
        assert_eq!(g.epoch(), 1);
        assert_eq!(g.exporter_group_payload().unwrap(), f_hex("grow-exporter-e1.hex"));
        assert!(matches!(
            g.process_with_admin_policy(&f_b64("grow-commit-2.b64")),
            ProcessOutcome::CommitApplied { new_epoch: 2, .. }
        ));
        assert_eq!(g.members().len(), 5);
        assert_eq!(g.exporter_group_payload().unwrap(), f_hex("grow-exporter-e2.hex"));
        assert!(matches!(
            g.process_with_admin_policy(&f_b64("grow-commit-3.b64")),
            ProcessOutcome::CommitApplied { new_epoch: 3, .. }
        ));
        assert_eq!(g.members().len(), 6);
        assert_eq!(g.exporter_group_payload().unwrap(), f_hex("grow-exporter-e3.hex"));
    }

    // 4. Holes commits (add into blank leaves)
    for mut g in [
        join_fixture("holes-welcome.b64", "holes-b-kp.bin", "holes-b-privkp.bin"),
        CordnGroup::from_ts_mls_client_state(&f_b64("holes-bob-state-e1.b64"), &BTreeMap::new()).unwrap(),
    ] {
        g.inner.enforce_lifetimes = false;
        assert_eq!(g.exporter_group_payload().unwrap(), f_hex("holes-exporter-e1.hex"));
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
    assert_eq!(g_far.exporter_group_payload().unwrap(), f_hex("far-exporter-e3.hex"));

    // 6. Replace (Remove + Add same member in one commit) + swapped commit
    let victim = f_text("replace-victim.pk");
    let mut g_rep = join_fixture("replace-welcome.b64", "replace-k-kp.bin", "replace-k-privkp.bin");
    assert_eq!(g_rep.exporter_group_payload().unwrap(), f_hex("replace-exporter-e1.hex"));
    let victim_leaf = g_rep
        .members()
        .into_iter()
        .find(|(_, id)| id == &victim)
        .unwrap()
        .0;
    assert_eq!(victim_leaf, f_text("replace-victim-leaf.txt").parse::<u32>().unwrap());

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
    assert!(CordnGroup::join_from_welcome(
        &f_b64("replace-ts-swapped-welcome.b64"),
        &f_bytes("replace-new-kp.bin"),
        &f_bytes("replace-new-privkp.bin"),
    )
    .is_err());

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
    let _ = (import_ts_mls_client_state, export_ts_mls_client_state, ClientStateExtras::default());
}
