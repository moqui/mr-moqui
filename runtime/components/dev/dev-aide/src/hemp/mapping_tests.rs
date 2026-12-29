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

//! Data Mapping on texts (plans/archive/Dev-HEMP.md §7.3).

use super::*;
use crate::hemp::outline_of;
use moqui_devkit::index::{ArtifactRow, Direction, RefEntry};

#[test]
fn outline_and_interface_fields_map_to_entity_fields() {
    let outline = outline_of(
        r#"<screen-outline title="Pack">
    <section id="s1aaa"><element id="e1aaa" label="Packed quantities">
        <field id="f1aaa" label="Quantity"><link type="maps" artifact="field:mantle.shipment.ShipmentItem.quantity"/></field>
        <field id="f2bbb" label="Gone" removed="true"><link type="maps" artifact="field:mantle.shipment.ShipmentItem.gone"/></field>
    </element></section>
</screen-outline>"#,
    )
    .unwrap();
    let found = mappings_of(&outline, "site", "outline/Pack.xml");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].entity, "mantle.shipment.ShipmentItem");
    assert_eq!(found[0].field, "quantity");
    assert_eq!(found[0].from, "site:outline/Pack#f1aaa");
    assert_eq!(found[0].element, "Packed quantities");
    assert_eq!(found[0].kind, "outline");

    let interface = outline_of(
        r#"<system-interface title="Ship Notice">
    <field id="f1aaa" label="Tracking"><link type="maps" artifact="field:mantle.shipment.ShipmentPackage.trackingCode"/></field>
</system-interface>"#,
    )
    .unwrap();
    let found = mappings_of(&interface, "site", "interface/ShipNotice.xml");
    assert_eq!(found[0].kind, "interface");
    assert_eq!(found[0].label, "Tracking");
    assert!(entity_matches(&found[0], "ShipmentPackage"));
    assert!(entity_matches(&found[0], "mantle.shipment.ShipmentPackage"));
    assert!(!entity_matches(&found[0], "other.ShipmentPackage"));
    // a story has no fields to map
    let story = outline_of(r#"<process-story title="S"><activity id="a1aaa"/></process-story>"#).unwrap();
    assert!(mappings_of(&story, "site", "story/S.xml").is_empty());
}

/// An index that has the entities of the packages it is given, and nothing else, counting the prefixes asked.
struct Packages(Vec<&'static str>, std::cell::Cell<usize>);

impl DocIndex for Packages {
    fn describe(&self, _id: &str) -> Result<Option<ArtifactRow>, LibError> {
        Ok(None)
    }
    fn artifacts(&self, _kinds: &[&str]) -> Result<Vec<ArtifactRow>, LibError> {
        Ok(Vec::new())
    }
    fn children(&self, _id: &str) -> Result<Vec<ArtifactRow>, LibError> {
        Ok(Vec::new())
    }
    fn refs(&self, _id: &str, _direction: Direction) -> Result<Vec<RefEntry>, LibError> {
        Ok(Vec::new())
    }
    fn loaded(&self, _name: &str) -> bool {
        false
    }
    fn stamp(&self) -> String {
        String::new()
    }
    fn has_id_prefix(&self, prefix: &str) -> Result<bool, LibError> {
        self.1.set(self.1.get() + 1);
        Ok(self.0.iter().any(|package| prefix == format!("entity:{package}.")))
    }
}

#[test]
fn a_field_of_a_package_not_loaded_is_not_verifiable_rather_than_missing() {
    let index = Packages(vec!["moqui.basic"], std::cell::Cell::new(0));
    let mut loaded = HashMap::new();
    let there = "field:moqui.basic.Enumeration.enumCode";
    let gone = "field:moqui.basic.Enumeration.gone";
    let mantle = "field:mantle.shipment.ShipmentItem.quantity";
    assert_eq!(field_state(&index, there, true, &mut loaded), FieldState::There);
    assert_eq!(field_state(&index, gone, false, &mut loaded), FieldState::Broken);
    assert_eq!(
        field_state(&index, mantle, false, &mut loaded),
        FieldState::Unverifiable
    );
    // a name with no package does not tell its owner
    assert_eq!(
        field_state(&index, "field:Enumeration.gone", false, &mut loaded),
        FieldState::Unverifiable
    );
    // a package is asked once: another field of a loaded and of an unloaded package asks nothing more
    let asked = index.1.get();
    let other = "field:moqui.basic.Enumeration.other";
    assert_eq!(field_state(&index, other, false, &mut loaded), FieldState::Broken);
    let other = "field:mantle.shipment.ShipmentItem.other";
    assert_eq!(field_state(&index, other, false, &mut loaded), FieldState::Unverifiable);
    assert_eq!(index.1.get(), asked);
    assert_eq!(state_text(FieldState::There, there), "");
    assert_eq!(state_text(FieldState::Broken, gone), "not in the model");
    assert_eq!(
        state_text(FieldState::Unverifiable, mantle),
        "not verifiable: package mantle.shipment is not loaded"
    );
    assert_eq!(
        state_text(FieldState::Unverifiable, "field:Enumeration.gone"),
        "not verifiable"
    );
}
