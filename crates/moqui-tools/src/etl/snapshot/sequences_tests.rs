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

fn source(rows: &[&str]) -> MemorySource {
    let table = shared::table("sequence_value_item", "seq_name", "seq_num last_updated_stamp");
    let rows = rows.iter().map(|row| named(&table, row)).collect();
    MemorySource::new(vec![(table, rows)])
}

#[test]
fn a_sequence_is_raised_past_javas_and_never_lowered() {
    let facade = moqui_core::testing::open();
    for (name, last) in [("AHEAD", 500_000), ("BEHIND", 100_050)] {
        let mut row = facade.make_value(sequences::SEQUENCE).unwrap();
        row.set("seqName", Value::string(name));
        row.set("seqNum", Value::I64(last));
        row.create(&facade).unwrap();
    }
    let (set, mut mapper) = frozen("java-sequences", "ids", sequences::prepare(&facade));
    let mut frozen = source(&[
        "seq_name=AHEAD seq_num=200000",
        "seq_name=BEHIND seq_num=200000",
        "seq_name=BROKEN seq_num=1.5",
        "seq_name=NEW seq_num=100050",
    ]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    let mut sink = Sink::default();
    run(&set, &mut frozen, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    assert_eq!(reason(&j, "sequence_value_item", &["BROKEN"]), "invalid-sequence");
    let row = |name: &str| sink.rows.get(&encode(&[Value::string(name)]).unwrap());
    assert!(row("AHEAD").is_none(), "the target gave out more ids than Java");
    for (name, last) in [("BEHIND", 200_000), ("NEW", 100_050)] {
        assert_eq!(row(name).unwrap()["seqNum"], Value::I64(last));
    }
    // java-audit asks the same of the target
    let err = sequences::check(&facade, &mut frozen, 2).unwrap_err();
    assert!(
        err.message().contains("2 of its sequences") && err.message().contains("BEHIND"),
        "{}",
        err.message()
    );
    let mut even = source(&["seq_name=AHEAD seq_num=500000"]);
    sequences::check(&facade, &mut even, 2).unwrap();
}
