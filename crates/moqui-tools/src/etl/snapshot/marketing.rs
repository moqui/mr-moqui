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

//! Java lists have individual template bindings. Materialize the policy in force after each
//! change, including a template ending while another stays active. Each source has at most
//! two boundaries. Exactly one input owns each emitted period. Keep every contributing key.

use super::{
    db, encode, periods, proof::project_columns, Journal, Mapper, Mapping, Outcome, Set, SnapshotSource, Table,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::params;
use std::collections::{BTreeMap, BTreeSet};

const EMAIL: &str = "contact_list_email";
const END: &str = "contact_list_email_end";
const VISIT: &str = "tracking_code_visit";
const MEMBER: &str = "market_segment_party";
const POLICY: &str = "mantle.marketing.contact.ContactListPolicy";

pub fn prepare(snapshot: &str) -> (Set, impl Mapper) {
    let (mut set, links) = periods::marketing(snapshot);
    for (name, entity, keys, fields) in [
        (
            MEMBER,
            "mantle.marketing.segment.MarketSegmentParty",
            "market_segment_id party_id role_type_id",
            "",
        ),
        (
            VISIT,
            "mantle.marketing.tracking.TrackingCodeVisit",
            "tracking_code_id visit_id from_date",
            "source_enum_id",
        ),
        (
            EMAIL,
            POLICY,
            "contact_list_id email_type_enum_id from_date",
            "thru_date email_template_id wiki_page_category_id",
        ),
        (
            END,
            POLICY,
            "contact_list_id email_type_enum_id from_date",
            "thru_date email_template_id wiki_page_category_id",
        ),
    ] {
        let key: Vec<_> = keys.split_whitespace().map(String::from).collect();
        let columns = key
            .iter()
            .cloned()
            .chain(
                fields
                    .split_whitespace()
                    .chain(["last_updated_stamp"])
                    .map(String::from),
            )
            .collect();
        let table = Table {
            name: if name == END { EMAIL } else { name }.into(),
            schema: "public".into(),
            key,
            columns,
        };
        set.mappings.push(Mapping {
            name: name.into(),
            entity: entity.into(),
            role: if name == END { "end" } else { "primary" }.into(),
            table,
        });
    }
    (set, Marketing { links })
}

struct Marketing<P> {
    links: P,
}

fn slot(code: &Value) -> Option<&'static str> {
    match code.as_str()? {
        "CONT_SUB_NOT" => Some("noticeEmailTemplateId"),
        "CONT_UNSUB_VER" => Some("unsubscribeVerifyEmailTemplateId"),
        "CONT_UNSUB_NOT" => Some("unsubscribeNoticeEmailTemplateId"),
        "CONT_EMAIL_TEMPLATE" => Some("outgoingEmailTemplateId"),
        _ => None,
    }
}

fn valid(id: &Value) -> bool {
    id.as_str().is_some_and(|s| !s.trim().is_empty())
}

struct Binding {
    key: String,
    start: jiff::Timestamp,
    end: Option<jiff::Timestamp>,
    field: &'static str,
    template: Value,
    category: Value,
    stamp: Value,
}

fn binding(table: &Table, row: &ValueMap) -> Result<Option<Binding>, Error> {
    let Some(field) = slot(&row["email_type_enum_id"]) else {
        return Ok(None);
    };
    let Value::Timestamp(start) = row["from_date"] else {
        return Ok(None);
    };
    let end = match row["thru_date"] {
        // a binding added and removed at one instant is kept as an empty period, which calendar skips
        Value::Timestamp(t) if t >= start => Some(t),
        Value::Null => None,
        _ => return Ok(None),
    };
    Ok(Some(Binding {
        key: encode(&table.key(row)?)?,
        start,
        end,
        field,
        template: row["email_template_id"].clone(),
        category: row["wiki_page_category_id"].clone(),
        stamp: row["last_updated_stamp"].clone(),
    }))
}

// A calendar belongs to just one list, even when its ordered rows span several source pages.
fn calendar(tx: &rusqlite::Transaction<'_>, list: &str, table: &Table, rows: &[ValueMap]) -> Result<(), Error> {
    let mut bindings = Vec::new();
    let mut reason = None;
    for row in rows {
        let Some(b) = binding(table, row)? else {
            reason = Some("invalid-template-period");
            break;
        };
        // an empty binding changed nothing; its row is excluded at its boundary, and the list's other bindings stand
        if b.end != Some(b.start) {
            bindings.push(b);
        }
    }
    // Process ends before starts. Adjacent templates of the same type may meet.
    let mut boundaries: BTreeMap<_, (Vec<_>, Vec<_>)> = BTreeMap::new();
    for b in &bindings {
        boundaries.entry(b.start).or_default().0.push(b);
        if let Some(end) = b.end {
            boundaries.entry(end).or_default().1.push(b);
        }
    }
    let mut changes = Vec::new();
    let mut active = BTreeMap::new();
    let mut points = boundaries.into_iter().peekable();
    while let Some((start, (starts, ends))) = points.next() {
        for b in &ends {
            active.remove(b.field);
        }
        if starts.iter().any(|b| active.insert(b.field, *b).is_some()) {
            reason = Some("overlapping-template-bindings");
            break;
        }
        if active.is_empty() {
            continue;
        }
        let live = active.values().copied().collect::<Vec<_>>();
        let categories = live
            .iter()
            .filter_map(|b| b.category.as_str())
            .filter(|s| !s.trim().is_empty())
            .collect::<BTreeSet<_>>();
        if categories.len() > 1 {
            reason = Some("conflicting-template-categories");
            break;
        }
        // A start wins a tie with an end. Java key order breaks ties between starts.
        let (owner, mapping) = if let Some(binding) = starts.first() {
            (*binding, EMAIL)
        } else {
            (ends[0], END)
        };
        let end = points.peek().map_or(Value::Null, |(t, _)| Value::Timestamp(*t));
        let mut row = ValueMap::default();
        row.insert("contactListId".into(), Value::string(list));
        row.insert("fromDate".into(), Value::Timestamp(start));
        row.insert("thruDate".into(), end);
        row.insert("lastUpdatedStamp".into(), owner.stamp.clone());
        row.insert(
            "unsubscribeConfirmationRequired".into(),
            Value::string(if active.contains_key("unsubscribeVerifyEmailTemplateId") {
                "Y"
            } else {
                "N"
            }),
        );
        for b in &live {
            row.insert(b.field.into(), b.template.clone());
            if valid(&b.category) {
                row.insert("wikiPageCategoryId".into(), b.category.clone());
            }
        }
        changes.push((start, mapping, owner, row, live));
    }
    if let Some(reason) = reason {
        tx.execute("INSERT INTO bad_lists VALUES(?,?)", params![list, reason])
            .map_err(db)?;
        return Ok(());
    }
    for (start, mapping, owner, row, live) in changes {
        let id = encode(&[Value::string(list), Value::Timestamp(start)])?;
        // Only exact non-null scalars go through the journal key codec.
        let names = row
            .keys()
            .map(|name| {
                if row[name].is_null() {
                    format!("-{name}")
                } else {
                    name.clone()
                }
            })
            .collect::<Vec<_>>();
        let values = encode(&row.values().filter(|v| !v.is_null()).cloned().collect::<Vec<_>>())?;
        tx.execute(
            "INSERT INTO policy_changes VALUES(?,?,?,?,?)",
            params![mapping, owner.key, id, names.join(" "), values],
        )
        .map_err(db)?;
        for b in live {
            tx.execute(
                "INSERT OR IGNORE INTO contact_policy_source VALUES(?,?,?)",
                params![b.key, mapping, owner.key],
            )
            .map_err(db)?;
        }
    }
    Ok(())
}

impl<P: Mapper> Mapper for Marketing<P> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        let dated = mappings
            .iter()
            .filter(|m| matches!(m.name.as_str(), "marketing_campaign_party" | "contact_list_party"))
            .cloned()
            .collect::<Vec<_>>();
        self.links.preflight(&dated, source, journal, limit)?;
        let Some(email) = mappings.iter().find(|m| m.name == EMAIL) else {
            return Ok(());
        };
        let tx = journal.conn.transaction().map_err(db)?;
        tx.execute_batch("
            DROP TABLE IF EXISTS temp.bad_lists;
            DROP TABLE IF EXISTS temp.policy_changes;
            CREATE TEMP TABLE bad_lists (list TEXT PRIMARY KEY, reason TEXT);
            CREATE TEMP TABLE policy_changes (mapping TEXT, owner TEXT, identity TEXT, names TEXT, vals TEXT, PRIMARY KEY(mapping,owner));
            CREATE TABLE IF NOT EXISTS contact_policy_source (
                source_key TEXT, mapping TEXT, owner TEXT, PRIMARY KEY(source_key,mapping,owner)
            );"
        ).map_err(db)?;
        let mut list = String::new();
        let mut group = Vec::new();
        let mut cursor = None;
        loop {
            let page = source.page(&email.table, cursor.as_deref(), limit)?;
            let Some(last) = page.last() else { break };
            cursor = Some(email.table.key(last)?);
            for row in page {
                let next = row["contact_list_id"].as_str().unwrap_or_default();
                if next != list && !group.is_empty() {
                    calendar(&tx, &list, &email.table, &group)?;
                    group.clear();
                }
                list = next.to_string();
                group.push(row);
            }
        }
        if !group.is_empty() {
            calendar(&tx, &list, &email.table, &group)?;
        }
        tx.commit().map_err(db)
    }

    fn project(
        &mut self,
        m: &Mapping,
        row: &ValueMap,
        assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        use rusqlite::OptionalExtension;
        let key = m.table.key(row)?;
        match m.name.as_str() {
            MEMBER | VISIT => {
                if !(if m.name == MEMBER {
                    key.iter().all(valid)
                } else {
                    key[..2].iter().all(valid) && matches!(key[2], Value::Timestamp(_))
                }) {
                    return Ok(Outcome::Failed("invalid-marketing-key"));
                }
                Ok(periods::period_row(m, encode(&key)?, project_columns(row)))
            }
            EMAIL | END => {
                let Some(list) = key[0].as_str().filter(|v| !v.trim().is_empty()) else {
                    return Ok(Outcome::Failed("invalid-list"));
                };
                if let Some(reason) = journal
                    .conn
                    .query_row("SELECT reason FROM bad_lists WHERE list=?", [list], |r| {
                        r.get::<_, String>(0)
                    })
                    .optional()
                    .map_err(db)?
                {
                    return Ok(Outcome::Failed(match reason.as_str() {
                        "conflicting-template-categories" => "conflicting-template-categories",
                        "overlapping-template-bindings" => "overlapping-template-bindings",
                        _ => "invalid-template-period",
                    }));
                }
                let result = journal
                    .conn
                    .query_row(
                        "SELECT identity,names,vals FROM policy_changes WHERE mapping=? AND owner=?",
                        params![m.name, encode(&key)?],
                        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
                    )
                    .optional()
                    .map_err(db)?;
                let Some((id, names, vals)) = result else {
                    return Ok(Outcome::Excluded("no-separate-policy-at-boundary"));
                };
                let mut values = super::decode(&vals)?.into_iter();
                let mut row = ValueMap::default();
                for name in names.split_whitespace() {
                    if let Some(field) = name.strip_prefix('-') {
                        row.insert(field.into(), Value::Null);
                    } else {
                        row.insert(
                            name.into(),
                            values
                                .next()
                                .ok_or_else(|| Error::new("Incomplete policy projection"))?,
                        );
                    }
                }
                // Use one namespace for both kinds of boundary.
                let mut policy = m.clone();
                policy.name = EMAIL.into();
                Ok(periods::period_row(&policy, id, row))
            }
            _ => self.links.project(m, row, assigned, journal),
        }
    }
}
