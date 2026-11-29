//! Pure-Rust RFC 6901 JSON Pointer & RFC 6902 JSON Patch engine (`anthos-state::json_patch`).
//!
//! Powers atomic state delta synchronization for both **AG-UI** (`STATE_DELTA` / `ACTIVITY_DELTA`)
//! and **A2UI** (`updateDataModel` / progressive `SurfaceDocument` patching) with zero external
//! patch dependencies.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Single RFC 6902 JSON Patch operation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum JsonPatchOp {
    Add {
        path: String,
        value: Value,
    },
    Remove {
        path: String,
    },
    Replace {
        path: String,
        value: Value,
    },
    Move {
        from: String,
        path: String,
    },
    Copy {
        from: String,
        path: String,
    },
    Test {
        path: String,
        value: Value,
    },
}

/// Decodes an RFC 6901 JSON Pointer (`""` -> empty slice, `"/a~1b/~0c"` -> `["a/b", "~c"]`).
pub fn decode_pointer_tokens(pointer: &str) -> Result<Vec<String>, String> {
    if pointer.is_empty() || pointer == "/" {
        return Ok(Vec::new());
    }
    let rest = pointer
        .strip_prefix('/')
        .ok_or_else(|| format!("JSON Pointer `{pointer}` must be empty or start with `/`"))?;
    Ok(rest
        .split('/')
        .map(|seg| seg.replace("~1", "/").replace("~0", "~"))
        .collect())
}

/// Resolves an immutable reference inside `doc` using an RFC 6901 JSON Pointer.
pub fn resolve_json_pointer<'a>(doc: &'a Value, pointer: &str) -> Result<&'a Value, String> {
    let tokens = decode_pointer_tokens(pointer)?;
    let mut cur = doc;
    for tok in &tokens {
        match cur {
            Value::Object(map) => {
                cur = map
                    .get(tok)
                    .ok_or_else(|| format!("JSON Pointer `{pointer}` missing object key `{tok}`"))?;
            }
            Value::Array(arr) => {
                let idx: usize = tok.parse().map_err(|_| {
                    format!("JSON Pointer `{pointer}` invalid array index `{tok}`")
                })?;
                cur = arr.get(idx).ok_or_else(|| {
                    format!(
                        "JSON Pointer `{pointer}` index {idx} out of bounds (len {})",
                        arr.len()
                    )
                })?;
            }
            _ => {
                return Err(format!(
                    "JSON Pointer `{pointer}` cannot traverse scalar at `{tok}`"
                ));
            }
        }
    }
    Ok(cur)
}

fn navigate_parent_mut<'a>(
    doc: &'a mut Value,
    tokens: &[String],
    full_pointer: &str,
    auto_vivify_objects: bool,
) -> Result<(&'a mut Value, String), String> {
    let Some((last, parents)) = tokens.split_last() else {
        return Err(format!(
            "JSON Pointer `{full_pointer}` refers to root document"
        ));
    };
    let mut cur = doc;
    for tok in parents {
        if auto_vivify_objects
            && let Value::Object(map) = cur
            && !map.contains_key(tok)
        {
            map.insert(tok.clone(), Value::Object(Map::new()));
        }
        match cur {
            Value::Object(map) => {
                cur = map.get_mut(tok).ok_or_else(|| {
                    format!("JSON Pointer `{full_pointer}` missing parent key `{tok}`")
                })?;
            }
            Value::Array(arr) => {
                let idx: usize = tok.parse().map_err(|_| {
                    format!("JSON Pointer `{full_pointer}` invalid parent index `{tok}`")
                })?;
                let len = arr.len();
                cur = arr.get_mut(idx).ok_or_else(|| {
                    format!("JSON Pointer `{full_pointer}` parent index {idx} out of bounds (len {len})")
                })?;
            }
            _ => {
                return Err(format!(
                    "JSON Pointer `{full_pointer}` cannot traverse scalar parent `{tok}`"
                ));
            }
        }
    }
    Ok((cur, last.clone()))
}

fn parse_array_index(tok: &str, len: usize, allow_end: bool, pointer: &str) -> Result<usize, String> {
    if allow_end && tok == "-" {
        return Ok(len);
    }
    if tok.len() > 1 && tok.starts_with('0') {
        return Err(format!(
            "JSON Pointer `{pointer}` disallow leading zero in index `{tok}`"
        ));
    }
    let idx: usize = tok
        .parse()
        .map_err(|_| format!("JSON Pointer `{pointer}` invalid array index `{tok}`"))?;
    let max = if allow_end { len } else { len.saturating_sub(1) };
    if (!allow_end && len == 0) || idx > max {
        return Err(format!(
            "JSON Pointer `{pointer}` array index {idx} out of bounds (len {len})"
        ));
    }
    Ok(idx)
}

fn apply_add(doc: &mut Value, path: &str, value: Value) -> Result<(), String> {
    if path.is_empty() {
        *doc = value;
        return Ok(());
    }
    let tokens = decode_pointer_tokens(path)?;
    if tokens.is_empty() {
        *doc = value;
        return Ok(());
    }
    let (parent, key) = navigate_parent_mut(doc, &tokens, path, false)?;
    match parent {
        Value::Object(map) => {
            map.insert(key, value);
            Ok(())
        }
        Value::Array(arr) => {
            let idx = parse_array_index(&key, arr.len(), true, path)?;
            arr.insert(idx, value);
            Ok(())
        }
        _ => Err(format!("Cannot `add` into scalar target at `{path}`")),
    }
}

fn apply_remove(doc: &mut Value, path: &str) -> Result<Value, String> {
    let tokens = decode_pointer_tokens(path)?;
    if tokens.is_empty() {
        return Err("RFC 6902 `remove` cannot remove the root document".into());
    }
    let (parent, key) = navigate_parent_mut(doc, &tokens, path, false)?;
    match parent {
        Value::Object(map) => map
            .remove(&key)
            .ok_or_else(|| format!("Cannot `remove` missing key `{key}` at `{path}`")),
        Value::Array(arr) => {
            let idx = parse_array_index(&key, arr.len(), false, path)?;
            Ok(arr.remove(idx))
        }
        _ => Err(format!("Cannot `remove` from scalar target at `{path}`")),
    }
}

fn apply_replace(doc: &mut Value, path: &str, value: Value) -> Result<(), String> {
    if path.is_empty() {
        *doc = value;
        return Ok(());
    }
    let tokens = decode_pointer_tokens(path)?;
    if tokens.is_empty() {
        *doc = value;
        return Ok(());
    }
    let (parent, key) = navigate_parent_mut(doc, &tokens, path, false)?;
    match parent {
        Value::Object(map) => {
            if !map.contains_key(&key) {
                return Err(format!("Cannot `replace` missing key `{key}` at `{path}`"));
            }
            map.insert(key, value);
            Ok(())
        }
        Value::Array(arr) => {
            let idx = parse_array_index(&key, arr.len(), false, path)?;
            arr[idx] = value;
            Ok(())
        }
        _ => Err(format!("Cannot `replace` inside scalar target at `{path}`")),
    }
}

/// Sets or deletes (`value == Value::Null` when `delete_on_null` is true, matching A2UI v1.0
/// `updateDataModel`) a value at `pointer`, auto-vivifying missing intermediate object maps.
pub fn set_data_model_pointer(
    doc: &mut Value,
    pointer: &str,
    value: Value,
    delete_on_null: bool,
) -> Result<(), String> {
    let tokens = decode_pointer_tokens(pointer)?;
    if tokens.is_empty() {
        *doc = value;
        return Ok(());
    }
    if !doc.is_object() && !doc.is_array() {
        *doc = Value::Object(Map::new());
    }
    let (parent, key) = navigate_parent_mut(doc, &tokens, pointer, true)?;
    match parent {
        Value::Object(map) => {
            if delete_on_null && value.is_null() {
                map.remove(&key);
            } else {
                map.insert(key, value);
            }
            Ok(())
        }
        Value::Array(arr) => {
            let idx = parse_array_index(&key, arr.len(), true, pointer)?;
            if idx == arr.len() {
                arr.push(value);
            } else {
                arr[idx] = value;
            }
            Ok(())
        }
        _ => Err(format!("Cannot set pointer `{pointer}` on scalar value")),
    }
}

/// Atomically applies a slice of RFC 6902 [`JsonPatchOp`] operations to `original`, returning a
/// new [`Value`] without mutating `original` if any operation fails.
pub fn apply_json_patch(original: &Value, ops: &[JsonPatchOp]) -> Result<Value, String> {
    let mut working = original.clone();
    for (idx, op) in ops.iter().enumerate() {
        let step_res = match op {
            JsonPatchOp::Add { path, value } => apply_add(&mut working, path, value.clone()),
            JsonPatchOp::Remove { path } => apply_remove(&mut working, path).map(|_| ()),
            JsonPatchOp::Replace { path, value } => {
                apply_replace(&mut working, path, value.clone())
            }
            JsonPatchOp::Move { from, path } => {
                if from == path {
                    Ok(())
                } else if path.starts_with(&format!("{from}/")) && !from.is_empty() {
                    Err(format!(
                        "RFC 6902 `move` cannot move `{from}` into its own child `{path}`"
                    ))
                } else {
                    let taken = apply_remove(&mut working, from)?;
                    apply_add(&mut working, path, taken)
                }
            }
            JsonPatchOp::Copy { from, path } => {
                let cloned = resolve_json_pointer(&working, from)?.clone();
                apply_add(&mut working, path, cloned)
            }
            JsonPatchOp::Test { path, value } => {
                let actual = resolve_json_pointer(&working, path)?;
                if actual == value {
                    Ok(())
                } else {
                    Err(format!(
                        "RFC 6902 `test` failed at `{path}`: expected {value}, got {actual}"
                    ))
                }
            }
        };
        if let Err(err) = step_res {
            return Err(format!("patch[{idx}]: {err}"));
        }
    }
    Ok(working)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rfc6902_patch_is_atomic_and_handles_add_replace_move_copy_test() {
        let base = json!({
            "title": "Telemetry Stage",
            "metrics": { "rpm": 1200, "temp": 74.5 },
            "queue": ["ingest", "verify"]
        });

        let ops: Vec<JsonPatchOp> = serde_json::from_value(json!([
            { "op": "test", "path": "/metrics/rpm", "value": 1200 },
            { "op": "replace", "path": "/metrics/rpm", "value": 1480 },
            { "op": "add", "path": "/queue/-", "value": "publish" },
            { "op": "copy", "from": "/metrics/temp", "path": "/peak_temp" },
            { "op": "move", "from": "/queue/0", "path": "/completed" }
        ]))
        .expect("valid patch json");

        let updated = apply_json_patch(&base, &ops).expect("apply patch");
        assert_eq!(updated["metrics"]["rpm"], 1480);
        assert_eq!(updated["peak_temp"], 74.5);
        assert_eq!(updated["completed"], "ingest");
        assert_eq!(updated["queue"], json!(["verify", "publish"]));

        // Failing `test` leaves `base` untouched (atomicity)
        let bad_ops = vec![
            JsonPatchOp::Replace {
                path: "/title".into(),
                value: json!("Corrupted"),
            },
            JsonPatchOp::Test {
                path: "/metrics/rpm".into(),
                value: json!(9999),
            },
        ];
        assert!(apply_json_patch(&base, &bad_ops).is_err());
        assert_eq!(base["title"], "Telemetry Stage");
    }

    #[test]
    fn a2ui_data_model_pointer_auto_vivifies_and_deletes_on_null() {
        let mut model = json!({});
        set_data_model_pointer(&mut model, "/turbine/rpm", json!(14200), true).unwrap();
        set_data_model_pointer(&mut model, "/turbine/status", json!("nominal"), true).unwrap();
        assert_eq!(
            resolve_json_pointer(&model, "/turbine/rpm").unwrap(),
            &json!(14200)
        );
        set_data_model_pointer(&mut model, "/turbine/status", Value::Null, true).unwrap();
        assert!(resolve_json_pointer(&model, "/turbine/status").is_err());
    }
}
