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

//! The Java tables that kept their shape (plans/archive/Data-Model-Review.md 1, "What the port changed"; F10, 9 step 9): the
//! same entity, the same key and Java's fields on both sides, so each row is copied under its Java key. The reviewed
//! list is [`tables::EARLY`] (`java-copy`, before every other set: the parties, products, accounts, facilities, users,
//! types and the rest that the other sets name) and [`tables::LATE`] (`java-copy-late`, after them: the rows that are
//! detail of their orders, work efforts, invoices, requests and shipments). A table whose MR entity was renamed or split
//! is not here: its set converts it.
//!
//! Each row keeps its key, its stamps and every field Java has; a field MR added is left empty, a field MR dropped
//! (`dropped`) and Java's search vectors (`*_tsv`) are left out, and a column MR has no field for fails its row as
//! `field-not-in-target` when it holds a value (a site's extension: give MR the field or leave the value). A time Java
//! kept where MR keeps a calendar day (a deal's expected close) is the day it was in the source's zone. A field Java
//! encrypted (`secret`) opens with the source's key and is sealed again by the target as it writes, as
//! `java-identifications` does. The target's foreign keys hold as the rows go in, so a reference to a row of the same
//! table or of a table copied after it (`links`) is filled by a second pass at the end of `java-copy`, and one to a
//! record another set writes (`later`) by `java-copy-late`; both fill only an empty field.
//!
//! A row the target installed (its seed and install data) is taken as that row when every field Java has is the same,
//! else it fails as `installed-row-differs` for review. Where MR's seed must win (`Seed::Kept`: the framework's and
//! Mantle's types, statuses, flows, units, geography, documents, feeds, templates, themes, saved forms, translations,
//! jobs, payroll tables and security groups, which MR's code and seed were written against and of which Java's row is
//! its own older seed) the installed row stays and Java's is excluded as `installed-seed-kept`, but where a field
//! Java's site may have made safer or set for itself (`guarded`: a group's `ipAllowed` and `requireAuthcFactor`, a
//! job's `paused`, a template's addresses) differs, it fails as `installed-row-differs`, so a stricter or site-set
//! value is never dropped unseen.
//! Java's detail rows of a parent MR's seed defines (its document's fields, its flow's transitions) go with the parent,
//! as `seed-parent-kept`: the journal says which parent was the seed's (excluded as `installed-seed-kept`, or taken as an
//! installed row, which `copy_reconciled` records), so the children of a parent of Java's own are copied.
//!
//! An account's password is copied only where MR's login verifies its hash (SHA-256 and SHA-1 of Shiro's `SimpleHash`,
//! argon2); another is left out, and so is Java's reset password, which MR's reset (argon2 alone) never opens: the run's
//! remarks count them, and those users set a password by a reset. The account's canonical username is made from its
//! username (the rule the import's writes pass over), and left empty where two accounts have one form, as the rule
//! leaves it. A password stored with no hash type has the one Java's conf gave it, which the source settings name
//! (`SnapshotSource::password_hash_type`, SHA-256 as Java's default conf has it), written on the account so MR's own
//! conf is never assumed to be Java's. A card's security code is never kept (PCI DSS 3.3.2), and an entity sync's
//! artifact group the target does not have fails as `artifact-group-for-review`: Java's artifact groups are reviewed by
//! hand. `java-copy-late` reads `java-copy`'s journal (`--key-maps`), and fills only rows `java-copy` wrote.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use moqui_core::{
    entity::{crypto::CryptConfig, EntityFacade},
    user::canonical::canonical_username,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

use super::{
    db, encode,
    events::verifiable,
    java_secret,
    overlap::Installed,
    shared::{calendar_day, same_value, Pages},
    Journal, Mapper, Mapping, Outcome, SnapshotSource, Table,
};

#[path = "copy_tables.rs"]
pub(super) mod tables;

/// The length of MR's `LocalizedEntityField.pkValue` (`text-short`).
const LOCALIZED_PK_VALUE_LEN: usize = 63;

/// The role of a pass that fills references in rows already written, which the writer compares on its fields alone.
pub(super) const LINKS: &str = "links";

const ACCOUNT: &str = "user_account";

/// What an installed row of the same key is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Seed {
    /// The same row when every field Java has is the same, else for review.
    Review,
    /// MR's seed defines it: the installed row stays.
    Kept,
}

/// One table of the reviewed list: its Java columns, as Java's schema names them, each list parted by white space.
pub(super) struct Copied {
    pub(super) table: &'static str,
    pub(super) entity: &'static str,
    /// Java's primary key, which is MR's.
    pub(super) key: &'static str,
    pub(super) seed: Seed,
    /// Of a [`Seed::Kept`] detail table: its parent's entity and the columns that name it.
    pub(super) parent: &'static str,
    /// References to a row of the same table or of a table copied after it, filled at the end of `java-copy`.
    pub(super) links: &'static str,
    /// References to a record of a later set, filled by `java-copy-late`.
    pub(super) later: &'static str,
    /// The columns Java encrypted.
    pub(super) secret: &'static str,
    /// Java's columns that MR dropped (1, "What the port changed").
    pub(super) dropped: &'static str,
    /// Copied empty: running state that means nothing in the new system, or a value never to be kept.
    pub(super) cleared: &'static str,
    /// Of a [`Seed::Kept`] table: the columns whose installed value must be Java's too, else the row is for review.
    pub(super) guarded: &'static str,
}

/// A table copied as it is, its rows reviewed against an installed one.
pub(super) const fn c(table: &'static str, entity: &'static str, key: &'static str) -> Copied {
    Copied {
        table,
        entity,
        key,
        seed: Seed::Review,
        parent: "",
        links: "",
        later: "",
        secret: "",
        dropped: "",
        cleared: "",
        guarded: "",
    }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace()
}

fn source_table(name: &str, key: &str, columns: &[&str]) -> Table {
    let key: Vec<String> = words(key).map(String::from).collect();
    Table {
        schema: "public".into(),
        name: name.into(),
        // every column the source has: a site's own is seen, and an older schema's missing one is no error
        columns: if columns.is_empty() {
            Vec::new()
        } else {
            key.iter()
                .cloned()
                .chain(columns.iter().map(|c| (*c).to_string()))
                .collect()
        },
        key,
    }
}

/// `java-copy`: [`tables::EARLY`], then the passes that fill their references to each other.
pub(super) fn early<'a>(
    defs: &'a EntityFacade,
    installed: &'a dyn Installed,
    crypt: Option<CryptConfig>,
) -> (Vec<Mapping>, impl Mapper + 'a) {
    let mut mappings: Vec<_> = tables::EARLY.iter().map(primary).collect();
    let links = tables::EARLY.iter().filter(|t| !t.links.is_empty());
    mappings.extend(links.map(|t| pass(t, "links", t.links)));
    (mappings, Copy::new(defs, installed, crypt, None, all()))
}

/// `java-copy-late`: [`tables::LATE`], then the references of [`tables::EARLY`] to the records of the other sets, for
/// the rows `java-copy`'s journal (in `key_maps`) says it wrote.
pub(super) fn late<'a>(
    defs: &'a EntityFacade,
    installed: &'a dyn Installed,
    crypt: Option<CryptConfig>,
    key_maps: &Path,
) -> (Vec<Mapping>, impl Mapper + 'a) {
    let mut mappings: Vec<_> = tables::LATE.iter().map(primary).collect();
    let links = tables::LATE.iter().filter(|t| !t.links.is_empty());
    mappings.extend(links.map(|t| pass(t, "links", t.links)));
    let later = tables::EARLY.iter().filter(|t| !t.later.is_empty());
    mappings.extend(later.map(|t| pass(t, "later", t.later)));
    mappings.extend(tables::FILLED.iter().map(|t| pass(t, FILLED, t.later)));
    (
        mappings,
        Copy::new(defs, installed, crypt, Some(key_maps.to_path_buf()), all()),
    )
}

/// The suffix of a pass that fills a reference of another set's row ([`tables::FILLED`]).
const FILLED: &str = "filled";

/// A set whose rows name a `financial_account_trans` row before `java-copy-late` writes it: it writes them with the
/// reference empty, and `java-copy-late` fills it ([`tables::FILLED`]).
pub(super) fn deferring<M: Mapper>(inner: M) -> impl Mapper {
    Deferring(inner)
}

struct Deferring<M>(M);

impl<M: Mapper> Mapper for Deferring<M> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        self.0.preflight(mappings, source, journal, limit)
    }

    fn page_limit(&self, mapping: &Mapping, limit: usize) -> usize {
        self.0.page_limit(mapping, limit)
    }

    fn remarks(&self) -> Vec<String> {
        self.0.remarks()
    }

    fn finish(&mut self, mapping: &Mapping, journal: &mut Journal) -> Result<(), Error> {
        self.0.finish(mapping, journal)
    }

    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        let mut outcome = self.0.project(m, source, assigned, journal)?;
        if let Outcome::Write { row, .. } = &mut outcome {
            for t in tables::FILLED.iter().filter(|t| t.entity == m.entity) {
                for field in words(t.later).map(super::shared::camel) {
                    if row.contains_key(&field) {
                        row.insert(field, Value::Null);
                    }
                }
            }
        }
        Ok(outcome)
    }
}

/// Every table of the reviewed list.
fn all() -> Vec<&'static Copied> {
    tables::EARLY
        .iter()
        .chain(&tables::LATE)
        .chain(&tables::FILLED)
        .collect()
}

fn primary(t: &Copied) -> Mapping {
    Mapping {
        name: t.table.into(),
        table: source_table(t.table, t.key, &[]),
        entity: t.entity.into(),
        role: "primary".into(),
    }
}

pub(super) fn pass(t: &Copied, suffix: &str, columns: &str) -> Mapping {
    Mapping {
        name: format!("{}_{suffix}", t.table),
        table: source_table(t.table, t.key, &words(columns).collect::<Vec<_>>()),
        entity: t.entity.into(),
        role: LINKS.into(),
    }
}

/// The mapper of a test's own list: `key_maps`, as `java-copy-late`'s, where its passes find `java-copy`'s journal.
#[cfg(test)]
pub(super) fn mapper<'a>(
    defs: &'a EntityFacade,
    installed: &'a dyn Installed,
    crypt: Option<CryptConfig>,
    key_maps: Option<&Path>,
    list: &'static [Copied],
) -> impl Mapper + 'a {
    Copy::new(
        defs,
        installed,
        crypt,
        key_maps.map(Path::to_path_buf),
        list.iter().collect(),
    )
}

/// A test's own list as `java-copy` maps it: each table, then each links pass.
#[cfg(test)]
pub(super) fn mappings(list: &'static [Copied]) -> Vec<Mapping> {
    let links = list.iter().filter(|t| !t.links.is_empty());
    list.iter()
        .map(primary)
        .chain(links.map(|t| pass(t, "links", t.links)))
        .collect()
}

/// Where a source column goes.
enum Column {
    Field {
        name: String,
        /// Java encrypted it.
        secret: bool,
        /// The target seals it.
        sealed: bool,
        /// The target keeps a calendar day.
        day: bool,
    },
    /// Dropped by MR, or derived (a search vector).
    Left,
    /// No field of the target: its row fails when it holds a value.
    Unknown,
}

/// A mapping as the target's definition reads it.
struct Plan {
    copied: &'static Copied,
    columns: Vec<(String, Column)>,
    /// The target's key fields, in order.
    keys: Vec<String>,
    /// The fields compared with an installed row: Java's, less its stamps.
    compared: Vec<String>,
    /// The fields a later pass fills, left out of the first write.
    deferred: Vec<String>,
    cleared: Vec<String>,
    guarded: Vec<String>,
    /// Every row fails with this: the target's entity is not the reviewed one.
    refused: Option<&'static str>,
}

struct Copy<'a> {
    defs: &'a EntityFacade,
    installed: &'a dyn Installed,
    crypt: Option<CryptConfig>,
    /// Of `java-copy-late`: the directory of `java-copy`'s journal, whose outcomes say which rows its passes fill.
    key_maps: Option<PathBuf>,
    /// That journal, opened at the preflight.
    first: Option<Connection>,
    list: Vec<&'static Copied>,
    /// The type of a password Java stored with none.
    hash_type: String,
    /// The zone in which a time Java kept for a calendar day is that day: the source database's.
    zone: jiff::tz::TimeZone,
    plans: BTreeMap<String, Plan>,
    /// Each canonical username form with the accounts that have it, the source's and the target's.
    forms: BTreeMap<String, BTreeSet<String>>,
    /// What the remarks count: a reason and its table or detail.
    counts: BTreeMap<(&'static str, String), u64>,
    unknown: Vec<String>,
}

/// Blank text is no value: Java and the seed loader each write one of them.
fn blank(value: &Value) -> bool {
    value.is_null() || value.as_str().is_some_and(str::is_empty)
}

fn same(a: &Value, b: &Value) -> bool {
    (blank(a) && blank(b)) || same_value(a, b)
}

/// The columns of a table that a search vector is made of: Java's PostgreSQL full-text index adds `<column>_tsv`.
fn derived(column: &str, columns: &[String]) -> bool {
    column
        .strip_suffix("_tsv")
        .is_some_and(|base| columns.iter().any(|c| c == base))
}

/// A field of the target definition: its column (in lower case, as Java's PostgreSQL names it), name, whether it is
/// encrypted, a key part, a stamp and a calendar day.
type Field = (String, String, bool, bool, bool, bool);

impl<'a> Copy<'a> {
    fn new(
        defs: &'a EntityFacade,
        installed: &'a dyn Installed,
        crypt: Option<CryptConfig>,
        key_maps: Option<PathBuf>,
        list: Vec<&'static Copied>,
    ) -> Self {
        Self {
            defs,
            installed,
            crypt,
            key_maps,
            first: None,
            list,
            hash_type: String::new(),
            zone: jiff::tz::TimeZone::UTC,
            plans: BTreeMap::new(),
            forms: BTreeMap::new(),
            counts: BTreeMap::new(),
            unknown: Vec::new(),
        }
    }

    fn count(&mut self, reason: &'static str, detail: &str) {
        *self.counts.entry((reason, detail.to_string())).or_default() += 1;
    }

    fn plan(&mut self, m: &Mapping) -> Result<Plan, Error> {
        let copied = *self
            .list
            .iter()
            .find(|t| t.table == m.table.name)
            .ok_or_else(|| Error::new(format!("{} is not a copied table", m.table.name)))?;
        let fields: Option<Vec<Field>> = self
            .defs
            .with_entity(copied.entity, |def, _, _| {
                Ok((!def.is_view).then(|| {
                    def.fields
                        .iter()
                        .map(|f| {
                            let stamp = f.is_creation_stamp() || f.name == "lastUpdatedStamp";
                            (
                                f.column_name.to_ascii_lowercase(),
                                f.name.clone(),
                                f.encrypt,
                                f.is_pk,
                                stamp,
                                f.field_type == "date",
                            )
                        })
                        .collect()
                }))
            })
            .ok()
            .flatten();
        let mut plan = Plan {
            copied,
            columns: Vec::new(),
            keys: Vec::new(),
            compared: Vec::new(),
            deferred: Vec::new(),
            cleared: Vec::new(),
            guarded: Vec::new(),
            refused: None,
        };
        let Some(fields) = fields else {
            plan.refused = Some("target-entity-missing");
            return Ok(plan);
        };
        let field = |column: &str| fields.iter().find(|f| f.0 == column);
        let keys: Vec<&str> = fields.iter().filter(|f| f.3).map(|f| f.0.as_str()).collect();
        if !keys.iter().copied().eq(words(copied.key)) {
            // the review was of another key: MR changed it since, and the table needs a set of its own
            plan.refused = Some("target-key-changed");
            return Ok(plan);
        }
        plan.keys = fields.iter().filter(|f| f.3).map(|f| f.1.clone()).collect();
        let named = |list: &str| -> Vec<String> { words(list).filter_map(&field).map(|f| f.1.clone()).collect() };
        plan.deferred = named(if m.role == LINKS { "" } else { copied.links });
        plan.deferred
            .extend(named(if m.role == LINKS { "" } else { copied.later }));
        plan.cleared = named(copied.cleared);
        plan.guarded = named(copied.guarded);
        for column in &m.table.columns {
            let kind = if words(copied.dropped).any(|c| c == column) || derived(column, &m.table.columns) {
                Column::Left
            } else if let Some((_, name, encrypt, _, stamp, day)) = field(column) {
                if !stamp {
                    plan.compared.push(name.clone());
                }
                Column::Field {
                    name: name.clone(),
                    secret: words(copied.secret).any(|c| c == column),
                    sealed: *encrypt,
                    day: *day,
                }
            } else {
                Column::Unknown
            };
            if matches!(kind, Column::Unknown) {
                self.unknown.push(format!("{}.{column}", m.table.name));
            }
            plan.columns.push((column.clone(), kind));
        }
        Ok(plan)
    }

    /// The canonical form of each account's username, the source's and those the target installed.
    fn forms(&mut self, table: &Table, source: &mut dyn SnapshotSource, limit: usize) -> Result<(), Error> {
        self.forms.clear();
        let mut forms = BTreeMap::<String, BTreeSet<String>>::new();
        let mut pages = Pages::new(table, limit);
        while let Some(page) = pages.next(source)? {
            for row in page {
                let (Some(user), Some(name)) = (text(&row, "user_id"), text(&row, "username")) else {
                    continue;
                };
                forms
                    .entry(canonical_username(name))
                    .or_default()
                    .insert(user.to_string());
            }
        }
        let fields = ["userId".to_string(), "username".to_string()];
        self.installed
            .rows("moqui.security.UserAccount", &fields, None, &mut |saved| {
                if let (Some(user), Some(name)) = (saved["userId"].as_str(), saved["username"].as_str()) {
                    forms
                        .entry(canonical_username(name))
                        .or_default()
                        .insert(user.to_string());
                }
                Ok(())
            })?;
        forms.remove("");
        self.forms = forms;
        Ok(())
    }

    /// Leave out a password MR's login cannot verify and Java's reset password, and give the account its form.
    fn account(&mut self, row: &mut ValueMap) {
        let text = |row: &ValueMap, name: &str| row.get(name).and_then(Value::as_str).unwrap_or_default().to_string();
        let (stored, mut kind) = (text(row, "currentPassword"), text(row, "passwordHashType"));
        if !stored.is_empty() && kind.trim().is_empty() {
            // the type Java's conf gave it, written so MR's own conf is never taken for Java's
            kind.clone_from(&self.hash_type);
            row.insert("passwordHashType".into(), Value::string(&kind));
        }
        if !stored.is_empty() && !verifiable(&kind, &stored) {
            for name in ["currentPassword", "passwordSalt", "passwordHashType", "passwordBase64"] {
                row.insert(name.into(), Value::Null);
            }
            self.count("password-hash-unverifiable", &kind);
        }
        if !text(row, "resetPassword").is_empty() {
            row.insert("resetPassword".into(), Value::Null);
            row.insert("resetPasswordSetDate".into(), Value::Null);
            self.count("reset-password-left-out", ACCOUNT);
        }
        let form = canonical_username(&text(row, "username"));
        if form.is_empty() {
            return;
        }
        if self.forms.get(&form).is_some_and(|users| users.len() == 1) {
            row.insert("canonicalUsername".into(), Value::string(form));
        } else {
            self.count("username-form-shared", ACCOUNT);
        }
    }

    /// The target's row of this key, with the fields Java has, and whether it is the same as the source's in each.
    fn installed(&self, plan: &Plan, key: &[Value], row: &ValueMap) -> Result<Option<(ValueMap, bool)>, Error> {
        let fields: Vec<String> = plan.keys.iter().chain(&plan.compared).cloned().collect();
        let mut found = None;
        self.installed.rows(
            plan.copied.entity,
            &fields,
            Some((&plan.keys[0], &key[0])),
            &mut |saved| {
                if plan
                    .keys
                    .iter()
                    .zip(key)
                    .all(|(name, part)| same_value(&saved[name], part))
                {
                    let null = Value::Null;
                    let equal = plan
                        .compared
                        .iter()
                        .all(|name| same(&saved[name], row.get(name).unwrap_or(&null)));
                    found = Some((saved, equal));
                }
                Ok(())
            },
        )?;
        Ok(found)
    }

    /// What the parent a [`Seed::Kept`] detail row names says of it: excluded with the parent when MR's seed defines
    /// that (this set excluded it as `installed-seed-kept` or `seed-parent-kept`, or took it as the installed row; or it
    /// is not in the source and the target installed it), waiting when the parent failed or waits, `None` to copy it.
    fn parent(&self, plan: &Plan, source: &ValueMap, journal: &Journal) -> Result<Option<Outcome>, Error> {
        let mut parts = words(plan.copied.parent);
        let Some(entity) = parts.next() else {
            return Ok(None);
        };
        let values: Vec<Value> = parts.map(|c| source.get(c).cloned().unwrap_or(Value::Null)).collect();
        if values.iter().any(blank) {
            return Ok(None);
        }
        let seed = Ok(Some(Outcome::Excluded("seed-parent-kept")));
        if let Some(parent) = self.list.iter().find(|t| t.entity == entity) {
            let key = encode(&values)?;
            let at = params![journal.target, parent.table, key];
            let outcome: Option<(String, Option<String>)> = journal
                .conn
                .query_row(
                    "SELECT state, reason FROM outcome WHERE target=?1 AND mapping=?2 AND source_key=?3",
                    at,
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(db)?;
            let taken = || -> Result<bool, Error> {
                journal
                    .conn
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM copy_reconciled WHERE target=?1 AND mapping=?2 AND source_key=?3)",
                        at,
                        |r| r.get(0),
                    )
                    .map_err(db)
            };
            // a parent not in the source: only the target can have it, below
            if let Some((state, reason)) = outcome {
                return match (state.as_str(), reason.as_deref()) {
                    ("written", _) if taken()? => seed,
                    ("written", _) => Ok(None),
                    ("excluded", Some("installed-seed-kept" | "seed-parent-kept")) => seed,
                    _ => Ok(Some(Outcome::Blocked {
                        mapping: parent.table.into(),
                        key: values,
                    })),
                };
            }
        }
        let keys = self.defs.with_entity(entity, |def, _, _| {
            Ok(def.pk_field_names().into_iter().map(str::to_owned).collect::<Vec<_>>())
        })?;
        let mut found = false;
        self.installed
            .rows(entity, &keys, Some((&keys[0], &values[0])), &mut |saved| {
                found |= keys
                    .iter()
                    .zip(&values)
                    .all(|(name, part)| same_value(&saved[name], part));
                Ok(())
            })?;
        if found {
            seed
        } else {
            Ok(None)
        }
    }

    /// Whether the target has the artifact group an entity sync names: Java's own are reviewed by hand, not copied.
    fn artifact_group(&self, source: &ValueMap) -> Result<bool, Error> {
        let Some(group) = source.get("artifact_group_id").filter(|v| !blank(v)) else {
            return Ok(true);
        };
        let fields = ["artifactGroupId".to_string()];
        let mut found = false;
        self.installed.rows(
            "moqui.security.ArtifactGroup",
            &fields,
            Some(("artifactGroupId", group)),
            &mut |_| {
                found = true;
                Ok(())
            },
        )?;
        Ok(found)
    }

    /// `java-copy`'s journal in the directory: the one SQLite file whose set is `java-copy`, of this snapshot.
    fn first_journal(directory: &Path, journal: &Journal) -> Result<Connection, Error> {
        let unreadable = |err: std::io::Error| Error::new("Cannot read the directory of key maps").with_source(err);
        let own: String = journal
            .conn
            .query_row("SELECT snapshot FROM manifest WHERE id=1", [], |r| r.get(0))
            .map_err(db)?;
        // this set's own journal can be beside it, and is held open for writing
        let real = |path: &Path| path.canonicalize().ok();
        let mine = journal.conn.path().map(Path::new).and_then(real);
        let mut found = Vec::new();
        for entry in std::fs::read_dir(directory).map_err(unreadable)? {
            let path = entry.map_err(unreadable)?.path();
            if mine.is_some() && real(&path) == mine {
                continue;
            }
            let mut magic = [0; 16];
            let regular = path.symlink_metadata().is_ok_and(|meta| meta.is_file());
            if !regular
                || File::open(&path)
                    .and_then(|mut file| file.read_exact(&mut magic))
                    .is_err()
                || &magic != b"SQLite format 3\0"
            {
                continue;
            }
            let Ok(conn) = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
                continue;
            };
            let manifest: Option<(String, String)> = conn
                .query_row("SELECT snapshot, revision FROM manifest WHERE id=1", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .ok();
            if let Some((snapshot, revision)) = manifest {
                if revision.starts_with("java-copy-") && !revision.starts_with("java-copy-late") && snapshot == own {
                    found.push(conn);
                }
            }
        }
        if found.len() != 1 {
            return Err(Error::new(
                "java-copy-late fills only what java-copy wrote: --key-maps must name the directory with java-copy's \
                 one journal of this snapshot",
            ));
        }
        Ok(found.remove(0))
    }

    fn links(&self, m: &Mapping, plan: &Plan, source: &ValueMap, journal: &Journal) -> Result<Outcome, Error> {
        let key = m.table.key(source)?;
        let mut row: ValueMap = plan.keys.iter().cloned().zip(key.iter().cloned()).collect();
        for (column, kind) in &plan.columns {
            if let Column::Field { name, .. } = kind {
                let value = source.get(column).cloned().unwrap_or(Value::Null);
                if !plan.keys.contains(name) && !blank(&value) {
                    row.insert(name.clone(), value);
                }
            }
        }
        if row.len() == plan.keys.len() {
            return Ok(Outcome::Excluded("no-links"));
        }
        // another set's row: filled where the target holds it, else it waits for that set
        if m.name.ends_with(FILLED) {
            let mut found = false;
            self.installed.rows(
                plan.copied.entity,
                &plan.keys,
                Some((&plan.keys[0], &key[0])),
                &mut |saved| {
                    found |= plan
                        .keys
                        .iter()
                        .zip(&key)
                        .all(|(name, part)| same_value(&saved[name], part));
                    Ok(())
                },
            )?;
            return Ok(if found {
                Outcome::Write { key, row }
            } else {
                Outcome::Blocked {
                    mapping: m.table.name.clone(),
                    key,
                }
            });
        }
        // the rows the first copy wrote, in this journal or in java-copy's
        let conn = self.first.as_ref().unwrap_or(&journal.conn);
        {
            let state: Option<String> = conn
                .query_row(
                    "SELECT state FROM outcome WHERE target=?1 AND mapping=?2 AND source_key=?3",
                    params![journal.target, m.table.name, encode(&key)?],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db)?;
            match state.as_deref() {
                Some("written") => {}
                Some("excluded") => return Ok(Outcome::Excluded("row-not-copied")),
                // refused or held there: never a part of it here, and no second failure; it waits for that row
                _ => {
                    return Ok(Outcome::Blocked {
                        mapping: m.table.name.clone(),
                        key,
                    })
                }
            }
        }
        Ok(Outcome::Write { key, row })
    }
}

fn text<'r>(row: &'r ValueMap, name: &str) -> Option<&'r str> {
    row.get(name).and_then(Value::as_str).filter(|t| !t.is_empty())
}

impl Mapper for Copy<'_> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        self.plans.clear();
        self.unknown.clear();
        self.hash_type = source.password_hash_type();
        self.zone = source.zones().database;
        // a parent this set took as the installed row: its detail rows are the seed's
        journal
            .conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS copy_reconciled (target TEXT, mapping TEXT, source_key TEXT,
                PRIMARY KEY (target, mapping, source_key)) WITHOUT ROWID",
            )
            .map_err(db)?;
        self.first = match &self.key_maps {
            Some(directory) => Some(Self::first_journal(directory, journal)?),
            None => None,
        };
        for m in mappings {
            let plan = self.plan(m)?;
            if m.name == ACCOUNT && plan.refused.is_none() {
                self.forms(&m.table, source, limit)?;
            }
            self.plans.insert(m.name.clone(), plan);
        }
        Ok(())
    }

    fn remarks(&self) -> Vec<String> {
        let mut remarks = Vec::new();
        if !self.unknown.is_empty() {
            remarks.push(format!(
                "columns no field of MR holds (a row with a value in one fails as field-not-in-target): {}",
                self.unknown.join(", ")
            ));
        }
        for (name, plan) in &self.plans {
            if let Some(reason) = plan.refused {
                remarks.push(format!("{name}: every row {reason}, review the copy list"));
            }
        }
        for ((reason, detail), n) in &self.counts {
            remarks.push(match *reason {
                "password-hash-unverifiable" => format!(
                    "{n} passwords of hash type '{detail}' left out: MR's login verifies SHA-256, SHA-1 and argon2; \
                     those users set one by a reset"
                ),
                "reset-password-left-out" => {
                    format!("{n} reset passwords left out: MR's reset is argon2 alone and would never open Java's")
                }
                "cleared" if detail == "credit_card.card_security_code" => {
                    format!("{n} card security codes left out: PCI DSS 3.3.2 keeps none after authorization")
                }
                "cleared" => format!("{detail}: {n} values left empty"),
                "artifact-group-for-review" => format!(
                    "{n} entity sync artifacts name an artifact group the target does not have: Java's artifact \
                     groups and their members are reviewed by hand (the copy leaves them out)"
                ),
                "pk-value-too-long" => format!(
                    "{n} localized entity fields name a record key over {LOCALIZED_PK_VALUE_LEN} characters, MR's \
                     pkValue, and are left out"
                ),
                "username-form-shared" => format!(
                    "{n} accounts share a username's canonical form with another and keep none: they sign in by their \
                     exact username until an administrator renames one (IdentityServices.find#UsernameCollisions)"
                ),
                _ => format!("{detail}: {n} rows {reason}"),
            });
        }
        remarks
    }

    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        let plan = self
            .plans
            .remove(&m.name)
            .ok_or_else(|| Error::new("Unexpected copy mapping"))?;
        let outcome = self.row(m, &plan, source, assigned, journal);
        self.plans.insert(m.name.clone(), plan);
        outcome
    }
}

impl Copy<'_> {
    fn row(
        &mut self,
        m: &Mapping,
        plan: &Plan,
        source: &ValueMap,
        assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        if let Some(reason) = plan.refused {
            return Ok(Outcome::Failed(reason));
        }
        if m.role == LINKS {
            return self.links(m, plan, source, journal);
        }
        let key = m.table.key(source)?;
        let mut row = ValueMap::default();
        for (column, kind) in &plan.columns {
            let value = source.get(column).cloned().unwrap_or(Value::Null);
            match kind {
                Column::Left => {}
                Column::Unknown if blank(&value) => {}
                Column::Unknown => return Ok(Outcome::Failed("field-not-in-target")),
                Column::Field {
                    name,
                    secret,
                    sealed,
                    day,
                } => {
                    let value = if *secret && !blank(&value) {
                        // never plain text into a field the target keeps plain, nor undeciphered text into one it seals
                        if !sealed {
                            return Ok(Outcome::Failed("secret-not-sealed"));
                        }
                        let Some(crypt) = self.crypt.as_ref() else {
                            return Ok(Outcome::Failed("source-key-missing"));
                        };
                        let Ok(open) = java_secret(&value, crypt, &[]) else {
                            return Ok(Outcome::Failed("source-decryption"));
                        };
                        open
                    } else {
                        value
                    };
                    row.insert(name.clone(), value);
                    if *day {
                        calendar_day(&mut row, name, Some(&self.zone));
                    }
                }
            }
        }
        for name in &plan.cleared {
            if row.insert(name.clone(), Value::Null).is_some_and(|v| !blank(&v)) {
                let column = plan
                    .columns
                    .iter()
                    .find(|(_, kind)| matches!(kind, Column::Field { name: f, .. } if f == name));
                let detail = format!("{}.{}", m.name, column.map_or(name.as_str(), |(c, _)| c.as_str()));
                self.count("cleared", &detail);
            }
        }
        if m.name == "entity_sync_artifact" && !self.artifact_group(source)? {
            self.count("artifact-group-for-review", &m.name);
            return Ok(Outcome::Failed("artifact-group-for-review"));
        }
        // MR's LocalizedEntityField.pkValue is text-short (63 characters), Java's text-medium (plans/archive/data-model-review/
        // Framework-Core.md, K2): a longer record key is reported, never cut to another record's
        if m.name == "localized_entity_field"
            && text(source, "pk_value").is_some_and(|value| value.chars().count() > LOCALIZED_PK_VALUE_LEN)
        {
            self.count("pk-value-too-long", &m.name);
            return Ok(Outcome::Failed("pk-value-too-long"));
        }
        if m.name == ACCOUNT {
            self.account(&mut row);
        }
        // An earlier write of this row on this target, interrupted or refused after it committed: the writer compares
        // it with what it left. A key the map holds from another target is no attempt here: the row is looked up as any.
        let attempted = assigned.is_some()
            && journal
                .conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM outcome WHERE target=?1 AND mapping=?2 AND source_key=?3
                    AND (state='pending' OR (state='failed' AND reason='target-write-refused')))",
                    params![journal.target, m.name, encode(&m.table.key(source)?)?],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(db)?;
        if !attempted {
            match self.installed(plan, &key, &row)? {
                Some((_, true)) => {
                    journal
                        .conn
                        .execute(
                            "INSERT OR IGNORE INTO copy_reconciled VALUES (?1, ?2, ?3)",
                            params![journal.target, m.name, encode(&key)?],
                        )
                        .map_err(db)?;
                    return Ok(Outcome::Reconciled(key));
                }
                Some((saved, false)) if plan.copied.seed == Seed::Kept => {
                    let null = Value::Null;
                    let guarded = |name: &String| same(&saved[name], row.get(name).unwrap_or(&null));
                    if !plan.guarded.iter().all(guarded) {
                        return Ok(Outcome::Failed("installed-row-differs"));
                    }
                    self.count("installed-seed-kept", &m.name);
                    return Ok(Outcome::Excluded("installed-seed-kept"));
                }
                Some(_) => return Ok(Outcome::Failed("installed-row-differs")),
                None => {}
            }
            if plan.copied.seed == Seed::Kept {
                if let Some(outcome) = self.parent(plan, source, journal)? {
                    if matches!(outcome, Outcome::Excluded(_)) {
                        self.count("seed-parent-kept", &m.name);
                    }
                    return Ok(outcome);
                }
            }
        }
        // given empty, not left out: a field left out takes its default (Party's ownerPartyId is _NA_), which the pass
        // would then find in the way, while one a trusted snapshot gives empty stays so
        for name in &plan.deferred {
            row.insert(name.clone(), Value::Null);
        }
        let key = plan
            .keys
            .iter()
            .map(|name| row.get(name).cloned().unwrap_or(Value::Null))
            .collect();
        Ok(Outcome::Write { key, row })
    }
}
