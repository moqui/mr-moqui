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

use super::{journal::encode, proof::project_columns, source::Table, Journal, Mapper, Mapping, Outcome, Set};
use moqui_lib::{
    codec::hex_encode,
    error::Error,
    object::{Value, ValueMap},
};
use sha2::{Digest, Sha256};

struct PartyPoints;

const TABLE: &str = "party_geo_point";

pub fn prepare(snapshot: &str) -> (Set, impl Mapper) {
    let mapping = Mapping {
        name: TABLE.into(),
        entity: "mantle.party.PartyGeoPoint".into(),
        role: "primary".into(),
        table: Table {
            name: TABLE.into(),
            schema: "public".into(),
            key: ["party_id", "geo_point_id", "from_date"].map(String::from).into(),
            columns: [
                "party_id",
                "geo_point_id",
                "from_date",
                "thru_date",
                "last_updated_stamp",
            ]
            .map(String::from)
            .into(),
        },
    };
    (
        Set {
            snapshot: snapshot.into(),
            revision: "java-party-points-1".into(),
            mappings: vec![mapping],
        },
        PartyPoints,
    )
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
        let digest = Sha256::new().chain_update(TABLE).chain_update(encode(&key)?).finalize();
        let id = Value::string(format!("JAVA_GP_{}", hex_encode(&digest[..16])));
        let mut row = project_columns(source);
        row.insert("partyGeoPointId".into(), id.clone());
        Ok(Outcome::Write { key: vec![id], row })
    }
}
