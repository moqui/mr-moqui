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

//! Document selections and citation details for the Assist pane (plans/archive/Document-Reading.md).
//! Only the server resolves a reference and checks its current visibility and version.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{shell, MenuAct, MenuEntry, Session};
use crate::assist::Act;

fn valid(s: &str) -> bool {
    !s.is_empty() && s.len() <= 2048 && !s.contains(char::is_control)
}

type Source = BTreeMap<String, String>;

fn drive_source(drive_id: &str, path: &str) -> Source {
    BTreeMap::from([
        ("kind".into(), "drive".into()),
        ("driveId".into(), drive_id.into()),
        ("path".into(), path.into()),
    ])
}

// Keep only public selection keys in the composer. The server checks each identifier and access.
fn selection(source: &Source) -> bool {
    let Some(kind) = source.get("kind") else {
        return false;
    };
    let fields: &[&str] = match kind.as_str() {
        "drive" => &["driveId", "path", "versionName"],
        "git" => &["repositoryId", "path", "revision"],
        "wiki" => &["wikiPageId", "versionName", "attachment"],
        "board" => &["wikiPageId"],
        "media" => &["mediaItemId"],
        "mail" => &["store", "attachmentId"],
        "record" => &["providerId", "recordId", "recordContentId"],
        "statement" => &["driveId", "path", "paymentMethodId", "formatEnumId"],
        "sheet" => &["documentId", "roomId"],
        "transcript" => &["callSessionId", "callRecordingId", "fileTranscriptId"],
        "dev" => &["rootId", "path"],
        _ => return false,
    };
    let has = |index: usize| source.contains_key(fields[index]);
    let complete = match kind.as_str() {
        "drive" | "git" => has(0) && has(1),
        "wiki" => has(0),
        "sheet" | "transcript" => source.len() == 2,
        _ => fields.iter().all(|key| source.contains_key(*key)),
    };
    complete
        && source
            .iter()
            .all(|(key, value)| (key == "kind" || fields.contains(&key.as_str())) && valid(value))
}

fn label(source: &Source) -> String {
    let mut parts = vec![source["kind"].clone()];
    parts.extend(
        source
            .iter()
            .filter(|(key, _)| *key != "kind")
            .map(|(key, value)| format!("{key}={value}")),
    );
    parts.join(" · ")
}

fn file_entry(label: String, source: Source) -> MenuEntry {
    MenuEntry {
        label,
        act: MenuAct::Assist(Act::Document(source)),
    }
}

impl Session {
    pub(super) fn attach_document(&mut self, argument: &str) {
        // A pasted command is local input. Never pass its JSON as pasted message text.
        self.assist.pasted.clear();
        let Ok(source) = serde_json::from_str::<Source>(argument) else {
            self.set_message("Use /document with a JSON object of source keys".to_string(), true);
            return;
        };
        self.toggle_document(source);
    }

    pub(super) fn attach_path(&mut self, argument: &str) {
        self.assist.pasted.clear();
        let Some((drive_id, path)) = argument.split_once(char::is_whitespace) else {
            self.set_message("Use /file DRIVE PATH or /files SEARCH".to_string(), true);
            return;
        };
        self.toggle_document(drive_source(drive_id, path.trim()));
    }

    pub(super) fn toggle_document(&mut self, selected: Source) {
        if !selection(&selected) {
            self.set_message("Invalid document source keys".to_string(), true);
            return;
        }
        let description = label(&selected);
        let message = if let Some(at) = self.assist.documents.iter().position(|f| f == &selected) {
            self.assist.documents.remove(at);
            format!("Removed {description}")
        } else {
            if let Some(limit) = self.assist.bootstrap.as_ref().and_then(|boot| boot.max_attachments) {
                if self.assist.documents.len() >= limit {
                    self.set_message(
                        format!("A message holds at most {limit} files. Use /files to remove one."),
                        true,
                    );
                    return;
                }
            }
            let message = format!("Attached {description} to the next message");
            self.assist.documents.push(selected);
            message
        };
        self.set_message(message, false);
    }

    pub(super) fn pick_document(&mut self, search: &str) {
        self.assist.pasted.clear();
        if !search.is_empty() {
            self.asked("documentFiles", None);
            self.assist_call(
                "documentFiles",
                "documentFiles",
                "post",
                BTreeMap::from([("text".into(), search.into())]),
            );
        } else if self.assist.documents.is_empty() {
            self.set_message(
                "No files attached. Use /files SEARCH or /file DRIVE PATH".to_string(),
                false,
            );
        } else {
            let entries = self
                .assist
                .documents
                .iter()
                .map(|source| file_entry(label(source), source.clone()))
                .collect();
            self.open_menu("Remove file", entries);
        }
    }

    pub(super) fn show_citation(&mut self, citation: &str) {
        self.assist.pasted.clear();
        // The part locator is local to the citation. Only its parent reference can be re-opened.
        let reference = citation.split('.').next().unwrap_or_default();
        let conversation = self.assist.thread.conversation_id.clone();
        if conversation.is_empty() || !crate::assist::document_reference(reference) {
            self.set_message(
                "Use /cite with a document reference in this conversation".to_string(),
                true,
            );
            return;
        }
        self.asked("document", None);
        self.assist_call(
            "document",
            "document",
            "get",
            BTreeMap::from([
                ("conversationId".into(), conversation),
                ("ref".into(), reference.into()),
            ]),
        );
    }

    pub(super) fn document_reply(&mut self, lane: &str, value: &Value) {
        if self.asked_here(lane).is_none() {
            return;
        }
        if lane == "documentFiles" {
            let entries: Vec<MenuEntry> = value["files"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|file| {
                    let drive = shell::json_text(file, "driveId");
                    let path = shell::json_text(file, "path");
                    let title = shell::json_text(file, "driveName");
                    if !valid(&drive) || !valid(&path) {
                        return None;
                    }
                    let name = if valid(&title) { &title } else { &drive };
                    let source = drive_source(&drive, &path);
                    let mark = if self.assist.documents.contains(&source) {
                        "✓ "
                    } else {
                        ""
                    };
                    Some(file_entry(format!("{mark}{name} · {path}"), source))
                })
                .collect();
            if entries.is_empty() {
                self.set_message("No matching files".to_string(), false);
            } else {
                self.open_menu("Attach or remove file", entries);
            }
        } else {
            let source = &value["source"];
            let fields = [
                &value["ref"],
                &value["fileName"],
                &source["kind"],
                &source["driveId"],
                &source["path"],
                &value["version"],
            ];
            let detail = fields
                .into_iter()
                .filter_map(Value::as_str)
                .filter(|s| valid(s))
                .collect::<Vec<_>>()
                .join(" · ");
            self.assist.thread.note(detail);
        }
    }
}
