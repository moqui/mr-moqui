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

//! Import Java party classifications after parties and the classification catalog (Party.md §7).
//! Classifications are exclusive by type. Inspect the whole frozen schedule before the first write:
//! conflicts can cross both page and classification boundaries in the source's primary-key order, and
//! a source row can overlap one the target holds.

use super::{
    journal::{db, encode},
    overlap::{bounds, conflict, Installed, Period, Schedule, INSTALLED, INSTALLED_REASON},
    shared::{field, is_id, period_id, period_row, primary, project_columns, table, Pages},
    source::SnapshotSource,
    Journal, Mapper, Mapping, Outcome,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use std::collections::BTreeMap;

const TABLE: &str = "party_classification_appl";

struct Classifications<'a> {
    target: &'a dyn Installed,
    /// The source's classes and their types. A class with no type is a schedule of its own.
    types: Types,
}

type Types = BTreeMap<String, Option<String>>;

pub(super) fn prepare(target: &dyn Installed) -> (Vec<Mapping>, impl Mapper + '_) {
    let appl = table(
        TABLE,
        "party_id party_classification_id from_date",
        "thru_date last_updated_stamp",
    );
    (
        vec![primary("mantle.party.PartyClassificationAppl", appl)],
        Classifications {
            target,
            types: Types::new(),
        },
    )
}

/// What holds one classification at a time: the party with the type, or with the class when it has no type.
fn scope(types: &Types, party: &Value, class: &Value) -> Option<Vec<Value>> {
    let kind = types.get(class.as_str()?)?;
    Some(match kind {
        Some(kind) => vec![party.clone(), Value::string(kind)],
        None => vec![party.clone(), Value::string("class"), class.clone()],
    })
}

/// A period whose end is not before its start. An empty one is a set-and-remove at one instant, kept as history.
fn period(row: &ValueMap) -> Option<(i64, i64)> {
    bounds(&row["from_date"], &row["thru_date"]).filter(|(a, b)| !row["from_date"].is_null() && a <= b)
}

impl Mapper for Classifications<'_> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        let [mapping] = mappings else {
            return Err(Error::new("Expected the party classification mapping"));
        };
        let classes = table(
            "party_classification",
            "party_classification_id",
            "classification_type_enum_id",
        );
        let classes = source.table("public", &classes.name, &classes.columns, &classes.key)?;
        self.types.clear();
        let mut pages = Pages::new(&classes, limit);
        while let Some(page) = pages.next(source)? {
            for row in page {
                if let Some(class) = field(&row, "party_classification_id") {
                    let kind = field(&row, "classification_type_enum_id").map(String::from);
                    self.types.insert(class.into(), kind);
                }
            }
        }
        let tx = journal.conn.transaction().map_err(db)?;
        let schedule = Schedule::open(&tx)?;
        let mut pages = Pages::new(&mapping.table, limit);
        while let Some(page) = pages.next(source)? {
            for row in page {
                let key = encode(&mapping.table.key(&row)?)?;
                schedule.make(TABLE, &period_id(&mapping.name, &key))?;
                let scope = scope(&self.types, &row["party_id"], &row["party_classification_id"]);
                if let (Some(scope), Some((start, finish))) = (scope, period(&row)) {
                    schedule.add(&Period {
                        source: Some((&mapping.name, &key)),
                        pool: TABLE,
                        scope: &scope,
                        start,
                        finish,
                        edge: None,
                    })?;
                }
            }
        }
        // the target's own catalog says the types of the classes it holds
        let mut types = Types::new();
        let fields = ["partyClassificationId", "classificationTypeEnumId"].map(String::from);
        self.target
            .rows("mantle.party.PartyClassification", &fields, None, &mut |row| {
                if let Some(class) = field(&row, "partyClassificationId") {
                    types.insert(class.into(), field(&row, "classificationTypeEnumId").map(String::from));
                }
                Ok(())
            })?;
        let fields = [
            "partyClassificationApplId",
            "partyId",
            "partyClassificationId",
            "fromDate",
            "thruDate",
        ]
        .map(String::from);
        self.target.rows(&mapping.entity, &fields, None, &mut |row| {
            let scope = scope(&types, &row["partyId"], &row["partyClassificationId"]);
            let (Some(scope), Some((start, finish))) = (scope, bounds(&row["fromDate"], &row["thruDate"])) else {
                return Ok(());
            };
            if !is_id(&row["partyId"]) || schedule.made(TABLE, &row["partyClassificationApplId"])? {
                return Ok(());
            }
            schedule.add(&Period {
                source: None,
                pool: TABLE,
                scope: &scope,
                start,
                finish,
                edge: None,
            })
        })?;
        schedule.mark_overlaps()?;
        tx.commit().map_err(db)
    }

    fn project(
        &mut self,
        mapping: &Mapping,
        source: &ValueMap,
        _assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        if field(source, "party_classification_id").is_none_or(|class| !self.types.contains_key(class)) {
            return Ok(Outcome::Failed("missing-classification"));
        }
        let key = encode(&mapping.table.key(source)?)?;
        match conflict(journal, &mapping.name, &key)? {
            None => return Ok(Outcome::Failed("invalid-period")),
            Some(0) => {}
            Some(INSTALLED) => return Ok(Outcome::Failed(INSTALLED_REASON)),
            Some(_) => return Ok(Outcome::Failed("overlapping-classifications")),
        }
        Ok(period_row(mapping, &key, project_columns(source)))
    }
}
