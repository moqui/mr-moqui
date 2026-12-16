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

//! Preserve every Java party location, including returns to an earlier point. The map adapter
//! always allocates new points, but the Java source key permits additional periods for a pair.

use super::{
    journal::encode,
    shared::{id_field, java_id, primary, project_columns, table},
    Journal, Mapper, Mapping, Outcome,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

struct PartyPoints;

const TABLE: &str = "party_geo_point";

pub(super) fn prepare() -> (Vec<Mapping>, impl Mapper) {
    let points = table(TABLE, "party_id geo_point_id from_date", "thru_date last_updated_stamp");
    (vec![primary("mantle.party.PartyGeoPoint", points)], PartyPoints)
}

impl Mapper for PartyPoints {
    fn project(
        &mut self,
        mapping: &Mapping,
        source: &ValueMap,
        _assigned: Option<&[Value]>,
        _journal: &Journal,
    ) -> Result<Outcome, Error> {
        let key = mapping.table.key(source)?;
        match (&source["from_date"], &source["thru_date"]) {
            (Value::Timestamp(start), Value::Timestamp(end)) if start <= end => {}
            (Value::Timestamp(_), Value::Null) => {}
            _ => return Ok(Outcome::Failed("invalid-period")),
        }
        let id = java_id("GP", &[TABLE, &encode(&key)?]);
        let mut row = project_columns(source);
        row.insert(id_field(&mapping.entity), id.clone());
        Ok(Outcome::Write { key: vec![id], row })
    }
}
