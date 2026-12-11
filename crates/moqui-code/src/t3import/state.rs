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

//! The T3 state reader (plan 21 §12 steps 2, 3, 7 and 8): take a consistent copy of `statev2.sqlite`, refuse before
//! any write unless its migration list matches the tested converter exactly, then read threads and their visible
//! messages. V2 projections come first; a V1 thread is read only when V2 does not already hold it.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

/// The migration list of the T3 build this converter was tested against (`persistence/Migrations.ts`).
pub const MIGRATIONS: [(i64, &str); 62] = [
    (1, "OrchestrationEvents"),
    (2, "OrchestrationCommandReceipts"),
    (3, "CheckpointDiffBlobs"),
    (4, "ProviderSessionRuntime"),
    (5, "Projections"),
    (6, "ProjectionThreadSessionRuntimeModeColumns"),
    (7, "ProjectionThreadMessageAttachments"),
    (8, "ProjectionThreadActivitySequence"),
    (9, "ProviderSessionRuntimeMode"),
    (10, "ProjectionThreadsRuntimeMode"),
    (11, "OrchestrationThreadCreatedRuntimeMode"),
    (12, "ProjectionThreadsInteractionMode"),
    (13, "ProjectionThreadProposedPlans"),
    (14, "ProjectionThreadProposedPlanImplementation"),
    (15, "ProjectionTurnsSourceProposedPlan"),
    (16, "CanonicalizeModelSelections"),
    (17, "ProjectionThreadsArchivedAt"),
    (18, "ProjectionThreadsArchivedAtIndex"),
    (19, "ProjectionSnapshotLookupIndexes"),
    (20, "AuthAccessManagement"),
    (21, "AuthSessionClientMetadata"),
    (22, "AuthSessionLastConnectedAt"),
    (23, "ProjectionThreadShellSummary"),
    (24, "BackfillProjectionThreadShellSummary"),
    (25, "CleanupInvalidProjectionPendingApprovals"),
    (26, "CanonicalizeModelSelectionOptions"),
    (27, "ProviderSessionRuntimeInstanceId"),
    (28, "ProjectionThreadSessionInstanceId"),
    (29, "ProjectionThreadDetailOrderingIndexes"),
    (30, "ProjectionThreadShellArchiveIndexes"),
    (31, "AuthAuthorizationScopes"),
    (32, "AuthPairingProofKeyThumbprint"),
    (33, "ProjectionThreadsSettled"),
    (34, "ProjectionThreadsSnoozed"),
    (35, "ProjectionThreadTitleRegeneration"),
    (36, "ProjectionThreadsPinned"),
    (37, "ProjectionTurnsKeysetIndex"),
    (38, "ProjectionThreadsPinOrderKey"),
    (39, "ProjectionProjectsDefaultThreadEnvMode"),
    (40, "ProjectionProjectFaviconPath"),
    (41, "AuthSessionClientConnection"),
    (42, "ProjectionThreadLinkedPullRequest"),
    (43, "ProjectionThreadsUnsettledAt"),
    (44, "ClearAutomaticProjectModelDefaults"),
    (45, "ProjectionProjectsAutoPull"),
    (46, "RepairAutomaticSettlementTimestamps"),
    (47, "ProjectionProjectIcon"),
    (48, "ProjectionThreadBranchPullRequest"),
    (49, "ProjectionThreadsActiveOrderKey"),
    (50, "ProjectionThreadPullRequests"),
    (51, "ProjectionThreadMessageContext"),
    (52, "ProjectionThreadTitleState"),
    (53, "PullRequestFilesViewed"),
    (54, "ProjectionThreadsAutoSettleDisabledAt"),
    (55, "OrchestrationV2"),
    (56, "RemoveRedundantProjectionIndexes"),
    (57, "ScheduledTaskWebhooks"),
    (58, "WebhookRelayDeliveries"),
    (59, "McpAppModelContext"),
    (60, "ThreadSnapshotWindowIndexes"),
    (61, "PullRequestReviewGuides"),
    (62, "ThreadFailureLookupIndex"),
];

/// The tables the reader needs.
pub const TABLES: [&str; 5] = [
    "effect_sql_migrations",
    "orchestration_v2_projection_threads",
    "orchestration_v2_projection_messages",
    "projection_threads",
    "projection_thread_messages",
];

/// The most bytes of a state database copy.
pub const MAX_STATE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateRefusal {
    Unreadable(String),
    TooLarge,
    /// The migration list is not the tested one: IDs missing, unknown, or renamed.
    Migrations {
        missing: Vec<i64>,
        unknown: Vec<i64>,
    },
    MissingTable(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceMessage {
    pub source_id: String,
    pub role: String,
    pub text: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceThread {
    /// `v2_thread` or `v1_thread`.
    pub kind: &'static str,
    pub source_id: String,
    pub project_id: String,
    pub title: String,
    pub created_at: String,
    pub archived: bool,
    pub messages: Vec<SourceMessage>,
}

fn unreadable(err: &rusqlite::Error) -> StateRefusal {
    StateRefusal::Unreadable(err.to_string())
}

/// Copy a live or closed state database into `scratch` as one consistent snapshot (`VACUUM INTO`). The source is
/// opened read-only.
///
/// # Errors
///
/// The source is missing, too large, or not a database.
pub fn snapshot(source: &Path, scratch: &Path) -> Result<PathBuf, StateRefusal> {
    let meta = std::fs::metadata(source).map_err(|e| StateRefusal::Unreadable(e.to_string()))?;
    if !meta.is_file() {
        return Err(StateRefusal::Unreadable("not a file".into()));
    }
    if meta.len() > MAX_STATE_BYTES {
        return Err(StateRefusal::TooLarge);
    }
    let target = scratch.join("statev2-snapshot.sqlite");
    if target.exists() {
        std::fs::remove_file(&target).map_err(|e| StateRefusal::Unreadable(e.to_string()))?;
    }
    let conn = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| unreadable(&e))?;
    let target_text = target.to_string_lossy().to_string();
    conn.execute("VACUUM INTO ?1", [target_text])
        .map_err(|e| unreadable(&e))?;
    Ok(target)
}

/// Check the migration list and the tables. Nothing is written before this passes.
///
/// # Errors
///
/// The reason the database is refused.
pub fn check(conn: &Connection) -> Result<(), StateRefusal> {
    for table in TABLES {
        let found: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [table],
                |r| r.get(0),
            )
            .map_err(|e| unreadable(&e))?;
        if found == 0 {
            return Err(StateRefusal::MissingTable(table));
        }
    }
    let mut stmt = conn
        .prepare("SELECT migration_id, name FROM effect_sql_migrations")
        .map_err(|e| unreadable(&e))?;
    let rows: Vec<(i64, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| unreadable(&e))?
        .collect::<Result<_, _>>()
        .map_err(|e| unreadable(&e))?;
    let missing: Vec<i64> = MIGRATIONS
        .iter()
        .filter(|(id, name)| !rows.iter().any(|(rid, rname)| rid == id && rname == name))
        .map(|(id, _)| *id)
        .collect();
    let unknown: Vec<i64> = rows
        .iter()
        .filter(|(rid, rname)| !MIGRATIONS.iter().any(|(id, name)| rid == id && rname == name))
        .map(|(id, _)| *id)
        .collect();
    if missing.is_empty() && unknown.is_empty() {
        Ok(())
    } else {
        Err(StateRefusal::Migrations { missing, unknown })
    }
}

fn v2_text(payload: &str) -> String {
    serde_json::from_str::<serde_json::Value>(payload)
        .ok()
        .and_then(|v| v["text"].as_str().map(str::to_string))
        .unwrap_or_default()
}

fn query<T>(
    conn: &Connection,
    sql: &str,
    params: &[&dyn rusqlite::ToSql],
    map: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>, StateRefusal> {
    let mut stmt = conn.prepare(sql).map_err(|e| unreadable(&e))?;
    let rows = stmt.query_map(params, map).map_err(|e| unreadable(&e))?;
    rows.collect::<Result<_, _>>().map_err(|e| unreadable(&e))
}

/// Read the threads of a checked snapshot, in creation order. Deleted threads and streaming partial messages are
/// left out; empty messages are dropped.
///
/// # Errors
///
/// The database fails [`check`] or a read fails.
pub fn read(snapshot: &Path) -> Result<Vec<SourceThread>, StateRefusal> {
    let conn = Connection::open_with_flags(snapshot, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| unreadable(&e))?;
    check(&conn)?;
    type Head = (String, String, String, String, Option<String>);
    let v2: Vec<Head> = query(
        &conn,
        "SELECT thread_id, project_id, title, created_at, archived_at FROM orchestration_v2_projection_threads \
         WHERE deleted_at IS NULL ORDER BY created_at, thread_id",
        &[],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    let mut out = Vec::new();
    for (id, project, title, created, archived) in v2 {
        let messages = query(
            &conn,
            "SELECT message_id, role, payload_json, created_at FROM orchestration_v2_projection_messages \
             WHERE thread_id = ?1 AND streaming = 0 ORDER BY created_at, message_id",
            &[&id],
            |r| {
                Ok(SourceMessage {
                    source_id: r.get(0)?,
                    role: r.get(1)?,
                    text: v2_text(&r.get::<_, String>(2)?),
                    created_at: r.get(3)?,
                })
            },
        )?;
        out.push(SourceThread {
            kind: "v2_thread",
            source_id: id,
            project_id: project,
            title,
            created_at: created,
            archived: archived.is_some(),
            messages: messages.into_iter().filter(|m| !m.text.trim().is_empty()).collect(),
        });
    }
    let v1: Vec<(String, String, String, String)> = query(
        &conn,
        "SELECT thread_id, project_id, title, created_at FROM projection_threads WHERE deleted_at IS NULL \
         AND thread_id NOT IN (SELECT thread_id FROM orchestration_v2_projection_threads) \
         ORDER BY created_at, thread_id",
        &[],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    for (id, project, title, created) in v1 {
        let messages = query(
            &conn,
            "SELECT message_id, role, text, created_at FROM projection_thread_messages \
             WHERE thread_id = ?1 AND is_streaming = 0 ORDER BY created_at, message_id",
            &[&id],
            |r| {
                Ok(SourceMessage {
                    source_id: r.get(0)?,
                    role: r.get(1)?,
                    text: r.get(2)?,
                    created_at: r.get(3)?,
                })
            },
        )?;
        out.push(SourceThread {
            kind: "v1_thread",
            source_id: id,
            project_id: project,
            title,
            created_at: created,
            archived: false,
            messages: messages.into_iter().filter(|m| !m.text.trim().is_empty()).collect(),
        });
    }
    Ok(out)
}
