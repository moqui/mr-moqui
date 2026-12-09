/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! `LandingProposalV1` (plan 04 §3): the only caller input to a landing. The server owns every other input.

use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The schema name. It also prefixes the proposal hash.
pub const SCHEMA: &str = "LandingProposalV1";
/// The largest proposal, in bytes.
pub const MAX_BYTES: usize = 16 * 1024;

/// The caller fields of a landing proposal.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct LandingProposalV1 {
    pub schema: String,
    pub command_id: String,
    pub work_root_id: String,
    pub checkpoint_id: String,
}

/// Why a proposal was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    TooLarge,
    /// Not JSON, an unknown field or a missing field.
    Shape(String),
    /// A schema other than `LandingProposalV1`.
    Schema(String),
    /// An empty ID.
    Empty(&'static str),
}

/// Parse and check a proposal. Returns the proposal and its schema-prefixed hash.
///
/// # Errors
///
/// The refusal.
pub fn parse(text: &str) -> Result<(LandingProposalV1, String), Refusal> {
    if text.len() > MAX_BYTES {
        return Err(Refusal::TooLarge);
    }
    let proposal: LandingProposalV1 = serde_json::from_str(text).map_err(|err| Refusal::Shape(err.to_string()))?;
    if proposal.schema != SCHEMA {
        return Err(Refusal::Schema(proposal.schema));
    }
    for (name, value) in [
        ("commandId", &proposal.command_id),
        ("workRootId", &proposal.work_root_id),
        ("checkpointId", &proposal.checkpoint_id),
    ] {
        if value.trim().is_empty() {
            return Err(Refusal::Empty(name));
        }
    }
    let hash = hash(&proposal);
    Ok((proposal, hash))
}

/// The schema-prefixed hash of the canonical proposal: keys sorted, no white space.
#[must_use]
pub fn hash(proposal: &LandingProposalV1) -> String {
    // serde_json::Value keeps object keys sorted, so this text is canonical for these string fields.
    let canonical = serde_json::json!({
        "checkpointId": proposal.checkpoint_id,
        "commandId": proposal.command_id,
        "schema": proposal.schema,
        "workRootId": proposal.work_root_id,
    })
    .to_string();
    let mut digest = Sha256::new();
    digest.update(SCHEMA.as_bytes());
    digest.update(b"\n");
    digest.update(canonical.as_bytes());
    format!("{SCHEMA}:{}", moqui_lib::codec::hex_encode(&digest.finalize()))
}
