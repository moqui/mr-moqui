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

//! Data Mapping on texts (plans/Dev-HEMP.md §7.3).

use super::*;
use crate::hemp::outline_of;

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
