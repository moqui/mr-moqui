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

use super::*;

#[test]
fn party_points_preserve_return_visits_and_simultaneous_points_on_replay() {
    let (set, mut mapper) = frozen("java-party-points", "locations", party_points::prepare());
    let mapping = &set.mappings[0];
    let stamp = |us| Value::Timestamp(jiff::Timestamp::from_microsecond(us).unwrap());
    let visit = |point, start, end: Option<i64>| {
        mapping
            .table
            .columns
            .iter()
            .cloned()
            .zip([
                Value::string("PA"),
                Value::string(point),
                stamp(start),
                end.map_or(Value::Null, stamp),
                stamp(9001),
            ])
            .collect()
    };
    let rows = vec![
        visit("G1", 1001, Some(1002)),
        visit("G1", 1003, None),
        visit("G2", 1003, None),
        visit("G3", 1004, Some(1000)),
    ];
    let mut source = MemorySource::new(vec![(mapping.table.clone(), rows)]);
    let file = File::new();
    let mut resumed = Sink::default();
    let mut journal = file.open(&set, "first", true);
    assert!(run(&set, &mut source, &mut journal, &mut mapper, &mut resumed, 1, interrupt).is_err());
    drop(journal);
    let mut journal = file.open(&set, "first", false);
    run(
        &set,
        &mut source,
        &mut journal,
        &mut mapper,
        &mut resumed,
        2,
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(journal.counts(&mapping.name).unwrap()["failed"], 1);
    assert_eq!(resumed.rows.len(), 3);
    assert_eq!(resumed.replays, 1);
    for (point, start, end) in [("G1", 1001, Some(1002)), ("G1", 1003, None), ("G2", 1003, None)] {
        let key = journal
            .resolve(
                &mapping.name,
                &[Value::string("PA"), Value::string(point), stamp(start)],
            )
            .unwrap()
            .unwrap();
        if (point, start) == ("G1", 1001) {
            assert_eq!(key[0].as_str(), Some("JAVA_GP_327bff8ccfbdd919692db58f0f0a24f1"));
        }
        let row = &resumed.rows[&encode(&key).unwrap()];
        assert_eq!(row["partyGeoPointId"], key[0]);
        assert_eq!(row["geoPointId"], Value::string(point));
        assert_eq!(row["fromDate"], stamp(start));
        assert_eq!(row["thruDate"], end.map_or(Value::Null, stamp));
        assert_eq!(row["lastUpdatedStamp"], stamp(9001));
    }
    drop(journal);
    let mut second = file.open(&set, "second", false);
    let mut clean = Sink::default();
    run(&set, &mut source, &mut second, &mut mapper, &mut clean, 3, |_| Ok(())).unwrap();
    assert_eq!(clean.rows, resumed.rows);
}
