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

//! Java's authored agent content (12 #52; plans/archive/data-model-review/Framework-Comms.md 7): an `LlmSkill` a person wrote
//! in Java (no source file) becomes an `AgentSkill` under its id, and each `LlmLesson` an `AgentLesson`; the other
//! `moqui.a2a` and `moqui.llm` tables are left behind. A skill with a source file is its component's: MR syncs its own
//! files into `AgentSkill` at startup, so one the target has under the same name, unowned and with the same body, is
//! taken as that row, one whose body differs is the file's (`skill-file-in-target`), and one the target has not is left
//! for its component (`skill-source-file`). The statuses and the provenance become MR's (Active is published, Proposed a
//! draft, Superseded, Deprecated and Rejected retired; a person's skill is the site's `admin` one, any other
//! `learned`), the risk goes to the front matter, the world success count is the success count, and the summary is the
//! description where Java had none. Java's speaker, warrant, superseding skill and simulated count have no MR field.
//! Only a Java with the agent tools has these tables: a source without them has no mappings, and nothing to import.

use std::collections::BTreeMap;

use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::{params, OptionalExtension};

use super::{
    db, encode,
    overlap::Installed,
    shared::{primary, table, Pages},
    Journal, Mapper, Mapping, Outcome, SnapshotSource,
};

const SKILL: &str = "moqui.agent.AgentSkill";
const LESSON: &str = "moqui.agent.AgentLesson";
const SKILLS: &str = "llm_skill";
const LESSONS: &str = "llm_lesson";

pub(super) fn mappings() -> Vec<Mapping> {
    vec![
        primary(
            SKILL,
            table(
                SKILLS,
                "skill_id",
                "name title description summary body risk_id status_id provenance_id source_location kind version
                 world_success_count last_used_date last_updated_stamp",
            ),
        ),
        primary(
            LESSON,
            table(
                LESSONS,
                "lesson_id",
                "skill_id title body status_id created_date last_updated_stamp",
            ),
        ),
    ]
}

pub(super) fn prepare<'a>(
    source: &mut dyn SnapshotSource,
    installed: &'a dyn Installed,
) -> Result<(Vec<Mapping>, impl Mapper + 'a), Error> {
    let mut present = Vec::new();
    for mapping in mappings() {
        if source.has_table(&mapping.table.schema, &mapping.table.name)? {
            present.push(mapping);
        }
    }
    Ok((
        present,
        Agents {
            installed,
            names: BTreeMap::new(),
        },
    ))
}

struct Agents<'a> {
    installed: &'a dyn Installed,
    /// Each Java skill's name by its id, which a lesson is anchored by in MR.
    names: BTreeMap<String, String>,
}

fn text<'r>(row: &'r ValueMap, name: &str) -> Option<&'r str> {
    row.get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

fn or_null(value: Option<&str>) -> Value {
    value.map_or(Value::Null, Value::string)
}

impl Agents<'_> {
    /// The target's unowned skill of `name`: its id and body.
    fn site_skill(&self, name: &str) -> Result<Option<(Value, String)>, Error> {
        let fields = ["skillId", "skillName", "ownerUserId", "body"].map(String::from);
        let mut found = None;
        self.installed.rows(
            SKILL,
            &fields,
            Some(("skillName", &Value::string(name))),
            &mut |saved| {
                if text(&saved, "ownerUserId").is_none() {
                    found = Some((
                        saved["skillId"].clone(),
                        text(&saved, "body").unwrap_or_default().to_string(),
                    ));
                }
                Ok(())
            },
        )?;
        Ok(found)
    }

    /// The target's row of this id: the same in `fields`, or not.
    fn installed(&self, entity: &str, id_field: &str, row: &ValueMap, fields: &[&str]) -> Result<Option<bool>, Error> {
        let named: Vec<String> = fields.iter().map(|f| (*f).to_string()).collect();
        let mut found = None;
        self.installed
            .rows(entity, &named, Some((id_field, &row[id_field])), &mut |saved| {
                found = Some(fields.iter().all(|f| text(&saved, f) == text(row, f)));
                Ok(())
            })?;
        Ok(found)
    }

    fn skill(&self, source: &ValueMap) -> Result<Outcome, Error> {
        let Some(name) = text(source, "name") else {
            return Ok(Outcome::Failed("skill-name-missing"));
        };
        let body = text(source, "body").unwrap_or_default();
        if text(source, "source_location").is_some() {
            return Ok(match self.site_skill(name)? {
                Some((id, saved)) if saved == body => Outcome::Reconciled(vec![id]),
                Some(_) => Outcome::Excluded("skill-file-in-target"),
                None => Outcome::Excluded("skill-source-file"),
            });
        }
        let status = match text(source, "status_id") {
            Some("LsksActive") => "AgskPublished",
            None | Some("LsksProposed") => "AgskDraft",
            Some("LsksSuperseded" | "LsksDeprecated" | "LsksRejected") => "AgskRetired",
            Some(_) => return Ok(Outcome::Failed("skill-status-unmapped")),
        };
        // only a skill a person wrote may lower a risk
        let provenance = match text(source, "provenance_id") {
            Some("LskpHuman") => "admin",
            _ => "learned",
        };
        let risk = match text(source, "risk_id") {
            None => None,
            Some("LskReversible") => Some("reversible"),
            Some("LskConfirm") => Some("confirm"),
            Some("LskIrreversible") => Some("irreversible"),
            Some(_) => return Ok(Outcome::Failed("skill-risk-unmapped")),
        };
        let id = source["skill_id"].clone();
        let row: ValueMap = [
            ("skillId", id.clone()),
            ("skillName", Value::string(name)),
            ("title", or_null(text(source, "title"))),
            (
                "description",
                or_null(text(source, "description").or_else(|| text(source, "summary"))),
            ),
            ("skillKind", or_null(text(source, "kind"))),
            ("body", or_null(Some(body).filter(|b| !b.is_empty()))),
            (
                "frontMatterJson",
                risk.map_or(Value::Null, |risk| {
                    Value::string(serde_json::json!({ "risk": risk }).to_string())
                }),
            ),
            ("statusId", Value::string(status)),
            ("provenance", Value::string(provenance)),
            ("versionNum", source["version"].clone()),
            ("successCount", source["world_success_count"].clone()),
            ("lastUsedDate", source["last_used_date"].clone()),
            ("lastUpdatedDate", source["last_updated_stamp"].clone()),
            ("lastUpdatedStamp", source["last_updated_stamp"].clone()),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect();
        match self.installed(SKILL, "skillId", &row, &["skillName", "body"])? {
            Some(true) => return Ok(Outcome::Reconciled(vec![id])),
            Some(false) => return Ok(Outcome::Failed("installed-skill-differs")),
            None => {}
        }
        // two site skills of one name: which an agent loads would be a guess
        if self.site_skill(name)?.is_some() {
            return Ok(Outcome::Failed("skill-name-in-target"));
        }
        Ok(Outcome::Write { key: vec![id], row })
    }

    fn lesson(&self, source: &ValueMap, journal: &Journal) -> Result<Outcome, Error> {
        let text_of = [text(source, "title"), text(source, "body")];
        let lesson = text_of.into_iter().flatten().collect::<Vec<_>>().join("\n\n");
        if lesson.is_empty() {
            return Ok(Outcome::Failed("lesson-empty"));
        }
        let status = match text(source, "status_id") {
            Some("LsksActive") => "AglApproved",
            None | Some("LsksProposed") => "AglProposed",
            Some("LsksSuperseded" | "LsksDeprecated" | "LsksRejected") => "AglRejected",
            Some(_) => return Ok(Outcome::Failed("lesson-status-unmapped")),
        };
        let (mut skill_id, mut skill_name) = (Value::Null, Value::Null);
        if let Some(skill) = text(source, "skill_id") {
            let Some(name) = self.names.get(skill) else {
                return Ok(Outcome::Failed("lesson-skill-unknown"));
            };
            skill_name = Value::string(name);
            let key = vec![Value::string(skill)];
            let state: Option<String> = journal
                .conn
                .query_row(
                    "SELECT state FROM outcome WHERE target=?1 AND mapping=?2 AND source_key=?3",
                    params![journal.target, SKILLS, encode(&key)?],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db)?;
            match state.as_deref() {
                // the skill's own row, or the target's that a file-backed skill was taken as
                Some("written") => {
                    skill_id = journal
                        .resolve(SKILLS, &key)?
                        .and_then(|mut id| id.pop())
                        .unwrap_or(Value::Null);
                }
                // a component's skill: the lesson is anchored by its name alone
                Some("excluded") => {}
                _ => {
                    return Ok(Outcome::Blocked {
                        mapping: SKILLS.into(),
                        key,
                    })
                }
            }
        }
        let id = source["lesson_id"].clone();
        let row: ValueMap = [
            ("lessonId", id.clone()),
            ("lessonText", Value::string(lesson)),
            ("skillId", skill_id),
            ("skillName", skill_name),
            ("statusId", Value::string(status)),
            ("createdDate", source["created_date"].clone()),
            ("lastUpdatedStamp", source["last_updated_stamp"].clone()),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect();
        Ok(match self.installed(LESSON, "lessonId", &row, &["lessonText"])? {
            Some(true) => Outcome::Reconciled(vec![id]),
            Some(false) => Outcome::Failed("installed-lesson-differs"),
            None => Outcome::Write { key: vec![id], row },
        })
    }
}

impl Mapper for Agents<'_> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        _: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        self.names.clear();
        let Some(skills) = mappings.iter().find(|m| m.name == SKILLS) else {
            return Ok(());
        };
        let mut pages = Pages::new(&skills.table, limit);
        while let Some(page) = pages.next(source)? {
            for row in page {
                if let (Some(id), Some(name)) = (text(&row, "skill_id"), text(&row, "name")) {
                    self.names.insert(id.to_string(), name.to_string());
                }
            }
        }
        Ok(())
    }

    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        _: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        if text(source, m.table.key[0].as_str()).is_none() {
            return Ok(Outcome::Failed("invalid-agent-key"));
        }
        match m.name.as_str() {
            SKILLS => self.skill(source),
            LESSONS => self.lesson(source, journal),
            _ => Err(Error::new("Unexpected agent mapping")),
        }
    }
}
