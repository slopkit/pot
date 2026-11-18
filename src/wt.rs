//! The worktrunk JSON contract `pot` reads.
//!
//! `wt list --format=json` emits an envelope with a `schema` field. pot only
//! understands schema 2; a later schema may keep `items` while changing a
//! field's meaning, so pot checks the version before reading any item.

use anyhow::{bail, Context, Result};

/// The `wt list --format=json` schema pot parses. Schema 1 is the bare array
/// worktrunk emitted before the envelope, and has no `schema` field.
pub const LIST_SCHEMA: u64 = 2;

/// Reject a `wt list` payload pot cannot read, naming the version and the fix.
///
/// `context` names the repo (and thread) the payload belongs to, so a failure
/// in `pot status` says which row stopped the command.
pub fn require_list_schema(stdout: &str, context: &str) -> Result<()> {
    let value: serde_json::Value = serde_json::from_str(stdout)
        .with_context(|| format!("cannot parse `wt list` output for {context}"))?;
    let found = match &value {
        serde_json::Value::Array(_) => Some(1),
        serde_json::Value::Object(object) => object.get("schema").and_then(|value| value.as_u64()),
        _ => None,
    };

    match found {
        Some(LIST_SCHEMA) => Ok(()),
        Some(1) => bail!(
            "`wt list` for {context} emitted JSON schema 1; pot reads schema {LIST_SCHEMA}\n\
             hint: remove `[list] json-schema = 1` from the file `WORKTRUNK_CONFIG_PATH` names, \
             or set it to {LIST_SCHEMA}"
        ),
        Some(found) => bail!(
            "`wt list` for {context} emitted JSON schema {found}; pot reads schema {LIST_SCHEMA}\n\
             hint: `wt` is newer than pot; upgrade pot, or pin an older worktrunk"
        ),
        None => bail!(
            "`wt list` for {context} has no `schema` field; pot reads schema {LIST_SCHEMA}\n\
             hint: `wt` did not emit the schema-2 envelope; check the worktrunk version and \
             `WORKTRUNK_CONFIG_PATH`"
        ),
    }
}
