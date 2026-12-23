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

//! The custom fields of a screen (docs/data/Custom-Fields.md, On screens).

use crate::entity::custom_fields::CustomFieldType;
use moqui_lib::node::MNode;

/// What a custom field of a user or a party is a record of (`screen-facade/custom-field-record`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordType {
    pub field_type: CustomFieldType,
    pub entity_name: String,
    /// The text of a record, as a `display-entity` has it.
    pub text: String,
}

/// The `custom-field-record` elements of the merged conf's `screen-facade`; one with an unknown type or no entity is
/// logged and left out.
pub(super) fn record_types_of(facade: &MNode) -> Vec<RecordType> {
    let mut out = Vec::new();
    for element in facade.children_named("custom-field-record") {
        let text = |name: &str| element.attribute(name).unwrap_or_default();
        let field_type = CustomFieldType::from_enum_id(&text("type"))
            .filter(|kind| matches!(kind, CustomFieldType::User | CustomFieldType::Party));
        match field_type {
            Some(field_type) if !text("entity-name").is_empty() => out.push(RecordType {
                field_type,
                entity_name: text("entity-name"),
                text: text("text"),
            }),
            _ => tracing::error!(
                "screen-facade custom-field-record: type {:?} is not CftUser or CftParty, or has no entity-name; left out",
                text("type")
            ),
        }
    }
    out
}

/// The record a field of `field_type` names, when the conf says what it is.
#[must_use]
pub fn record_of(field_type: CustomFieldType) -> Option<RecordType> {
    let factory = crate::context::ExecutionContext::with_current(|ec| ec.factory().clone())?;
    super::ScreenFacade::of(&factory)
        .conf()
        .custom_field_records
        .iter()
        .find(|record| record.field_type == field_type)
        .cloned()
}
