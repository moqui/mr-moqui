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
fn classifications_keep_history_and_refuse_cross_page_conflicts_on_both_targets() {
    let (set, mut mapper) = classifications::prepare("party-snapshot");
    let mapping = &set.mappings[0];
    let classes = Table {
        schema: "public".into(),
        name: "party_classification".into(),
        key: vec!["party_classification_id".into()],
        columns: vec!["party_classification_id".into(), "classification_type_enum_id".into()],
    };
    let types = [("A", "customer"), ("B", "customer"), ("C", "industry")].map(|(id, kind)| {
        classes
            .columns
            .iter()
            .cloned()
            .zip([Value::string(id), Value::string(kind)])
            .collect()
    });
    let stamp = |ms| Value::Timestamp(jiff::Timestamp::from_millisecond(ms).unwrap());
    let period = |party, class, start, end: Option<i64>| {
        mapping
            .table
            .columns
            .iter()
            .cloned()
            .zip([
                Value::string(party),
                Value::string(class),
                stamp(start),
                end.map_or(Value::Null, stamp),
                stamp(42),
            ])
            .collect()
    };
    let rows = vec![
        period("P", "A", 1, Some(3)),
        period("P", "A", 7, None),
        period("P", "B", 3, Some(6)),
        period("P", "C", 1, None),
        period("Q", "A", 1, None),
        period("Q", "B", 2, Some(4)),
        period("Q", "B", 5, Some(6)),
        period("R", "A", 3, Some(1)),
        period("S", "X", 1, None),
    ];
    let mut source = MemorySource::new(vec![(classes, types.into()), (mapping.table.clone(), rows)]);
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
    assert_eq!(journal.counts(&mapping.name).unwrap()["failed"], 5);
    assert_eq!(resumed.rows.len(), 4);
    assert_eq!(resumed.replays, 1);
    let resolve = |start| {
        journal
            .resolve(&mapping.name, &[Value::string("P"), Value::string("A"), stamp(start)])
            .unwrap()
            .unwrap()
    };
    assert_ne!(resolve(1), resolve(7));
    let first = &resumed.rows[&encode(&resolve(1)).unwrap()];
    assert_eq!(first["fromDate"], stamp(1));
    assert_eq!(first["thruDate"], stamp(3));
    assert_eq!(first["lastUpdatedStamp"], stamp(42));
    drop(journal);
    let mut second = file.open(&set, "second", false);
    let mut clean = Sink::default();
    run(&set, &mut source, &mut second, &mut mapper, &mut clean, 3, |_| Ok(())).unwrap();
    assert_eq!(clean.rows, resumed.rows);
}
