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

use moqui_lib::object::Value;

use super::*;

#[test]
fn a_grid_value_is_a_typed_cell_and_a_source_names_its_sheet() {
    let zone = jiff::tz::TimeZone::UTC;
    assert_eq!(cell_data(&Value::Null, &zone), CellData::Empty);
    assert_eq!(cell_data(&Value::string(""), &zone), CellData::Empty);
    assert_eq!(
        cell_data(&Value::string("=1+1"), &zone),
        CellData::Text("=1+1".to_string())
    );
    assert_eq!(cell_data(&Value::I64(7), &zone), CellData::Number(7.0));
    assert_eq!(cell_data(&Value::Bool(true), &zone), CellData::Bool(true));
    assert_eq!(
        cell_data(&Value::Date(jiff::civil::date(2024, 3, 1)), &zone),
        CellData::Date(45_352.0)
    );
    let stamp: jiff::Timestamp = "2024-03-01T12:00:00Z".parse().unwrap();
    assert_eq!(cell_data(&Value::Timestamp(stamp), &zone), CellData::DateTime(45_352.5));
    assert_eq!(cell_data(&Value::Bytes(vec![1, 2]), &zone), CellData::Empty);

    let name = |spec: Json| source_sheet_name(&json!({ "source": spec }));
    assert_eq!(
        name(json!({"type": "entity", "entityName": "mantle.order.OrderHeader"})),
        "OrderHeader"
    );
    assert_eq!(name(json!({"type": "sql", "sql": "select 1"})), "Data");
    assert_eq!(
        name(json!({"type": "file", "location": "dbresource://moqui/etl/costs.csv"})),
        "costs.csv"
    );
    assert_eq!(
        name(json!({"type": "file", "location": "x/costs.xlsx", "sheet": "2026/Q1"})),
        "2026_Q1"
    );
    assert_eq!(name(json!({})), "Data");
}

/// A report read in a sim is answered from the room's old data, where reading it again would be refused.
#[test]
fn a_frame_in_a_sim_is_of_the_room_as_it_is() {
    let old = super::FRAME_DATA_AGE * 2;
    assert!(super::frame_reads_again(old, false));
    assert!(!super::frame_reads_again(old, true));
    assert!(!super::frame_reads_again(std::time::Duration::ZERO, false));
}

/// A sheet opened from a file that Assist may not open is found by its person alone: every service finds a room by its
/// id with `open_room`, so no agent's tool, screen or run reads, changes, saves or closes it.
#[test]
fn a_room_kept_from_agents_is_found_by_its_person_alone() {
    let rooms = Rooms::default();
    let open = |kept_from_agents: bool| {
        let room = rooms.open(Opening {
            user_id: "ana".to_string(),
            shared: None,
            profile_id: None,
            definition_id: None,
            version: None,
            kept_from_agents,
            title: "Dismissals".to_string(),
            data_sheets: Vec::new(),
            charts: Vec::new(),
            base: fill::new_model("Sheet1").unwrap(),
            rows: Vec::new(),
        });
        let id = moqui_lib::sync::lock(&room.unwrap()).id.clone();
        id
    };
    let (kept, other) = (open(true), open(false));
    let finds = |id: &str| open_room(&rooms, "ana", id).map(|room| room.is_some());
    assert_eq!((finds(&kept), finds(&other)), (Ok(true), Ok(true)));
    assert_eq!(open_room(&rooms, "ben", &kept).map(|room| room.is_some()), Ok(false));
    agent_tools::as_agent(|| {
        assert_eq!((finds(&kept), finds(&other)), (Err(KEPT_FILE), Ok(true)));
        // another person's stays one that is not there
        assert_eq!(open_room(&rooms, "ben", &kept).map(|room| room.is_some()), Ok(false));
    });
}
