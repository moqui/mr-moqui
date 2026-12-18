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

//! The candidate schema (plan 16 §6.3 rule 9). A proposal is data: a closed artifact kind, UTF-8 text in a byte
//! limit, no unknown fields, and a current base digest. Routing names only registered task, model and effort IDs. A
//! skill is text only: no shebang and no executable file name. Candidate text is scanned before it is saved.

use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use crate::egress::intake::{scan_text, Bounds, Matcher};

/// The artifact schema version.
pub const SCHEMA: u32 = 1;
/// The largest candidate body.
pub const MAX_BODY: usize = 32 * 1024;
/// Proposals per project per day (§6.3 rule 5).
pub const DAILY_PROPOSALS: usize = 5;

/// What a proposal may change (§6.1). Everything else has no kind, so the schema refuses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactKind {
    Skill,
    PromptPart,
    Memory,
    ToolDescription,
    Routing,
}

impl ArtifactKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Skill => "skill",
            Self::PromptPart => "prompt",
            Self::Memory => "memory",
            Self::ToolDescription => "toolDescription",
            Self::Routing => "routing",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::Skill,
            Self::PromptPart,
            Self::Memory,
            Self::ToolDescription,
            Self::Routing,
        ]
        .into_iter()
        .find(|k| k.as_str() == text)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CandidateDoc {
    schema: u32,
    kind: String,
    scope: String,
    artifact_id: String,
    base_digest: String,
    body: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RouteDoc {
    task: String,
    model: String,
    effort: String,
}

/// A checked candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub kind: ArtifactKind,
    pub scope: String,
    pub artifact_id: String,
    pub base_digest: String,
    pub body: String,
    pub digest: String,
}

/// Why a candidate is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Bad JSON, an unknown field or another schema version.
    Schema(String),
    /// A kind outside §6.1, such as egress policy or a kill switch.
    UnknownKind,
    TooLarge,
    /// A control character other than tab and newline.
    NotText,
    /// A shebang or an executable file name in a skill.
    Executable,
    /// The scan found a held value or a token shape.
    Secret,
    /// A routing ID that is not registered.
    Unregistered,
    /// The base digest is not the active digest.
    StaleBase,
    DailyLimit,
}

/// The registered routing IDs.
#[derive(Debug, Clone, Copy, Default)]
pub struct Registry<'a> {
    pub tasks: &'a [&'a str],
    pub models: &'a [&'a str],
    pub efforts: &'a [&'a str],
}

/// The digest of an artifact version: SHA-256 over the length-prefixed kind, scope, ID and body.
#[must_use]
pub fn digest(kind: ArtifactKind, scope: &str, artifact_id: &str, body: &str) -> String {
    let mut hash = Sha256::new();
    for part in [kind.as_str(), scope, artifact_id, body] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    format!("sha256:{}", moqui_lib::codec::hex_encode(&hash.finalize()))
}

const TEXT_FILES: [&str; 2] = [".md", ".txt"];

/// Parse and check a candidate. `held` are the held secret values for the scan.
///
/// # Errors
///
/// The [`Refusal`].
pub fn parse(json: &str, registry: &Registry, held: &[String]) -> Result<Candidate, Refusal> {
    if json.len() > MAX_BODY * 2 {
        return Err(Refusal::TooLarge);
    }
    let doc: CandidateDoc = serde_json::from_str(json).map_err(|err| Refusal::Schema(err.to_string()))?;
    if doc.schema != SCHEMA {
        return Err(Refusal::Schema(format!("schema {}", doc.schema)));
    }
    let kind = ArtifactKind::parse(&doc.kind).ok_or(Refusal::UnknownKind)?;
    if doc.body.len() > MAX_BODY {
        return Err(Refusal::TooLarge);
    }
    if doc.body.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(Refusal::NotText);
    }
    match kind {
        ArtifactKind::Skill => {
            let named_text = TEXT_FILES.iter().any(|ext| doc.artifact_id.ends_with(ext));
            if doc.body.starts_with("#!") || !named_text {
                return Err(Refusal::Executable);
            }
        }
        ArtifactKind::Routing => {
            let route: RouteDoc = serde_json::from_str(&doc.body).map_err(|err| Refusal::Schema(err.to_string()))?;
            if !registry.tasks.contains(&route.task.as_str())
                || !registry.models.contains(&route.model.as_str())
                || !registry.efforts.contains(&route.effort.as_str())
            {
                return Err(Refusal::Unregistered);
            }
        }
        ArtifactKind::PromptPart | ArtifactKind::Memory | ArtifactKind::ToolDescription => {}
    }
    let bounds = Bounds {
        max_bytes: MAX_BODY * 2,
        ..Bounds::default()
    };
    scan_text(
        &Matcher::new(held),
        &format!("{}\n{}", doc.artifact_id, doc.body),
        &bounds,
    )
    .map_err(|_| Refusal::Secret)?;
    let digest = digest(kind, &doc.scope, &doc.artifact_id, &doc.body);
    Ok(Candidate {
        kind,
        scope: doc.scope,
        artifact_id: doc.artifact_id,
        base_digest: doc.base_digest,
        body: doc.body,
        digest,
    })
}
