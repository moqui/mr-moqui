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

//! Java's identifications, each keyed by its owner and its type (plans/archive/Data-Model-Review.md K2, 12 #1): a party's, an
//! asset's and a product's become a row of their own under an id made from the source key, the old key's fields kept.
//! A product's other identification joins its own in the one entity, marked `isOther`, under a new id (the two id ranges
//! can collide), its old id kept in the journal's key map. A party's value is encrypted: it opens with Java's key, and
//! the target seals it again under the row's new id. Load after parties, assets, products, stores and segments.

use super::{
    java_secret,
    journal::encode,
    shared::{camel, id_field, is_id, java_id, primary, project_columns, table},
    Journal, Mapper, Mapping, Outcome,
};
use moqui_core::entity::crypto::CryptConfig;
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

struct Kind {
    table: &'static str,
    entity: &'static str,
    key: &'static str,
    fields: &'static str,
    /// The two letters of its ids, [`java_id`]'s kind.
    letters: &'static str,
    /// A product's other identification: `isOther` Y, and its own key not a field of the target.
    other: bool,
    /// The column Java encrypted.
    secret: Option<&'static str>,
}

const KINDS: [Kind; 4] = [
    Kind {
        table: "party_identification",
        entity: "mantle.party.PartyIdentification",
        key: "party_id party_id_type_enum_id",
        fields: "id_value issued_by issued_by_party_id expire_date last_updated_stamp",
        letters: "PI",
        other: false,
        secret: Some("id_value"),
    },
    Kind {
        table: "asset_identification",
        entity: "mantle.product.asset.AssetIdentification",
        key: "asset_id identification_type_enum_id",
        fields: "id_value last_updated_stamp",
        letters: "AI",
        other: false,
        secret: None,
    },
    Kind {
        table: "product_identification",
        entity: "mantle.product.ProductIdentification",
        key: "product_id product_id_type_enum_id",
        fields: "id_value last_updated_stamp",
        letters: "RI",
        other: false,
        secret: None,
    },
    Kind {
        table: "product_other_identification",
        entity: "mantle.product.ProductIdentification",
        key: "product_other_ident_id",
        fields: "product_id product_store_id product_id_type_enum_id market_segment_id parent_product_id id_value
                 last_updated_stamp",
        letters: "RO",
        other: true,
        secret: None,
    },
];

pub(super) fn prepare(crypt: Option<CryptConfig>) -> (Vec<Mapping>, impl Mapper) {
    let mappings = KINDS
        .iter()
        .map(|kind| primary(kind.entity, table(kind.table, kind.key, kind.fields)))
        .collect();
    (mappings, Identifications { crypt })
}

struct Identifications {
    crypt: Option<CryptConfig>,
}

impl Mapper for Identifications {
    fn project(
        &mut self,
        mapping: &Mapping,
        source: &ValueMap,
        _assigned: Option<&[Value]>,
        _journal: &Journal,
    ) -> Result<Outcome, Error> {
        let kind = KINDS
            .iter()
            .find(|kind| kind.table == mapping.name)
            .ok_or_else(|| Error::new("Unexpected Java identification mapping"))?;
        let key = mapping.table.key(source)?;
        if !key.iter().all(is_id) {
            return Ok(Outcome::Failed("invalid-identification-key"));
        }
        let mut row = project_columns(source);
        if kind.other {
            // its own id was Java's; the row's is made below
            row.shift_remove("productOtherIdentId");
            // an identification belongs to a product, and keeps its type (both create-only in the target)
            if !row.get("productId").is_some_and(is_id) || !row.get("productIdTypeEnumId").is_some_and(is_id) {
                return Ok(Outcome::Failed("identification-owner-missing"));
            }
            row.insert("isOther".into(), Value::string("Y"));
        }
        if let Some(column) = kind.secret {
            let Some(crypt) = self.crypt.as_ref() else {
                return Ok(Outcome::Failed("source-key-missing"));
            };
            // the plain value, which the target seals under the new id; never undeciphered text
            let Ok(open) = java_secret(&source[column], crypt, &[]) else {
                return Ok(Outcome::Failed("source-decryption"));
            };
            row.insert(camel(column), open);
        }
        let id = java_id(kind.letters, &[kind.table, &encode(&key)?]);
        row.insert(id_field(&mapping.entity), id.clone());
        Ok(Outcome::Write { key: vec![id], row })
    }
}
