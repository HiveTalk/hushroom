//! Append-only transaction log (`brain.anthoswal`) alongside `brain.anthosdb`.
//!
//! Each commit appends one checksummed `AWL1` frame containing only the touched `(Eid, Option<Node>)`
//! slots so UI edits never re-encode the whole graph on the main thread. Replay tolerates torn
//! trailing frames left by crashes; flush compacts to a full snapshot once the WAL exceeds
//! [`WAL_COMPACT_BYTES`].

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use crate::codec::WireCodec;
use crate::graph::{Graph, GraphDelta};
use crate::model::{Eid, Node};
use crate::persist::{decode_node_v, save_graph, NODE_WIRE_VERSION};

pub const WAL_FILE: &str = "brain.anthoswal";
/// Compact the WAL into `brain.anthosdb` once it reaches 256 KiB.
pub const WAL_COMPACT_BYTES: u64 = 256 * 1024;
const WAL_MAGIC_V1: &[u8; 4] = b"AWL1";
const WAL_MAGIC: &[u8; 4] = b"AWL2";
const FRAME_HEADER_LEN: usize = 16; // 4B magic + 4B payload len + 8B FNV-1a64 checksum

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn encode_frame(delta: &GraphDelta) -> Option<Vec<u8>> {
    if delta.is_empty() {
        return None;
    }
    let mut payload = Vec::with_capacity(delta.len() * 64);
    (delta.len() as u32).encode_to(&mut payload);
    for (eid, _before, after) in delta {
        eid.encode_to(&mut payload);
        after.is_some().encode_to(&mut payload);
        if let Some(node) = after {
            node.encode_to(&mut payload);
        }
    }
    let mut frame = Vec::with_capacity(FRAME_HEADER_LEN + payload.len());
    frame.extend_from_slice(WAL_MAGIC);
    (payload.len() as u32).encode_to(&mut frame);
    fnv1a64(&payload).encode_to(&mut frame);
    frame.extend_from_slice(&payload);
    Some(frame)
}

fn decode_payload(mut cur: &[u8], node_ver: u8) -> Option<Vec<(Eid, Option<Node>)>> {
    let count = u32::decode_from(&mut cur).ok()? as usize;
    let mut out = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let eid = u32::decode_from(&mut cur).ok()?;
        let present = bool::decode_from(&mut cur).ok()?;
        let node = if present { Some(decode_node_v(&mut cur, node_ver).ok()?) } else { None };
        out.push((eid, node));
    }
    cur.is_empty().then_some(out)
}

/// Appends one `AWL1` frame per non-empty [`GraphDelta`] and returns the resulting WAL file size.
pub fn append_wal_deltas(dir: &Path, deltas: &[GraphDelta]) -> io::Result<u64> {
    let mut batch = Vec::new();
    for delta in deltas {
        if let Some(frame) = encode_frame(delta) {
            batch.extend_from_slice(&frame);
        }
    }
    let wal_path = dir.join(WAL_FILE);
    if batch.is_empty() {
        return Ok(fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0));
    }
    fs::create_dir_all(dir)?;
    let mut file = OpenOptions::new().create(true).append(true).open(&wal_path)?;
    file.write_all(&batch)?;
    file.sync_data()?;
    Ok(file.metadata()?.len())
}

/// Replays valid `AWL1` frames from `dir/brain.anthoswal`, ignoring any torn trailing frame.
pub fn replay_graph_wal(dir: &Path, graph: &mut Graph) -> io::Result<usize> {
    let bytes = match fs::read(dir.join(WAL_FILE)) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut rest = bytes.as_slice();
    let mut applied = 0usize;
    while rest.len() >= FRAME_HEADER_LEN {
        let node_ver = if &rest[..4] == WAL_MAGIC {
            NODE_WIRE_VERSION
        } else if &rest[..4] == WAL_MAGIC_V1 {
            2
        } else {
            break;
        };
        let len = u32::from_le_bytes(rest[4..8].try_into().expect("4B len")) as usize;
        let want_hash = u64::from_le_bytes(rest[8..16].try_into().expect("8B checksum"));
        if rest.len() < FRAME_HEADER_LEN + len {
            break;
        }
        let payload = &rest[FRAME_HEADER_LEN..FRAME_HEADER_LEN + len];
        if fnv1a64(payload) != want_hash {
            break;
        }
        let Some(entries) = decode_payload(payload, node_ver) else {
            break;
        };
        for (eid, node) in entries {
            graph.put(eid, node);
        }
        applied += 1;
        rest = &rest[FRAME_HEADER_LEN + len..];
    }
    if applied > 0 {
        graph.ensure_builtins();
    }
    Ok(applied)
}

/// Writes a clean `brain.anthosdb` snapshot and removes `brain.anthoswal`.
pub fn compact_graph_wal(dir: &Path, graph: &Graph) -> io::Result<()> {
    save_graph(dir, graph)
}

pub(crate) fn remove_wal(dir: &Path) -> io::Result<()> {
    match fs::remove_file(dir.join(WAL_FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}
