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

fn at(t: i64) -> Value {
    Value::Timestamp(jiff::Timestamp::from_millisecond(t).unwrap())
}

fn period(t: &Table, subject: &str, start: i64, end: Option<i64>) -> ValueMap {
    t.columns
        .iter()
        .cloned()
        .zip([
            Value::string("group"),
            Value::string(subject),
            at(start),
            end.map_or(Value::Null, at),
            at(start + 100),
        ])
        .collect()
}
fn audit(id: &str, entity: &str, subject: &str, start: i64) -> ValueMap {
    [
        ("audit_history_seq_id", id.to_string()),
        ("changed_entity_name", entity.into()),
        ("pk_primary_value", "group".into()),
        ("pk_secondary_value", subject.into()),
        ("pk_rest_combined_value", format!("fromDate:'{start}'")),
        ("changed_by_user_id", "actor".into()),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), Value::string(v)))
    .collect()
}

#[test]
fn chained_grants_reconcile_across_pages_and_preserve_each_audit_subject() {
    let facade = moqui_core::testing::open();
    let (set, mut mapper) = frozen("java-grants", "overlap", grants::prepare(&facade));
    let members = &set.mappings[0];
    let permissions = &set.mappings[1];
    let t = &members.table;
    let a = &set.mappings[2].table;
    let intervals = [
        (1, Some(7)),
        (2, Some(3)),
        (4, Some(4)),
        (6, Some(9)),
        (8, Some(10)),
        (10, Some(11)),
        (13, None),
        (14, Some(17)),
    ];
    let rows = intervals.iter().map(|&(s, e)| period(t, "person", s, e)).collect();
    let perms = vec![
        period(&permissions.table, "read", 1, Some(5)),
        period(&permissions.table, "read", 4, None),
    ];
    let history = vec![
        audit("a", &members.entity, "person", 8),
        audit("b", &members.entity, "person", 10),
        audit("c", &members.entity, "person", 12),
        audit("d", &permissions.entity, "read", 4),
        audit("e", &members.entity, "person", 0),
    ];
    let mut src = MemorySource::new(vec![
        (t.clone(), rows),
        (permissions.table.clone(), perms),
        (a.clone(), history),
    ]);
    let file = File::new();
    let mut j = file.open(&set, "restart", true);
    let mut sink = Sink::default();
    assert!(run(&set, &mut src, &mut j, &mut mapper, &mut sink, 2, interrupt).is_err());
    drop(j);
    let mut j = file.open(&set, "restart", false);
    run(&set, &mut src, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    assert_eq!(j.counts(&members.name).unwrap()["written"], 8);
    let member = |ms| {
        j.resolve(
            &members.name,
            &[Value::string("group"), Value::string("person"), at(ms)],
        )
        .unwrap()
        .unwrap()
    };
    assert_eq!(member(1)[0].as_str(), Some("JG68d695db30db265d3d18246d24c20db905b4"));
    assert_eq!(member(1), member(8));
    assert_ne!(member(8), member(10));
    assert_ne!(member(10), member(13));
    assert_eq!(member(13), member(14));
    assert_eq!(sink.rows.len(), 10);
    assert_ne!(member(1), member(4));
    assert_eq!(sink.rows[&encode(&member(4)).unwrap()]["thruDate"], at(4));
    for instant in 0..=17 {
        let expected = intervals
            .iter()
            .any(|&(from, thru)| instant >= from && thru.is_none_or(|end| instant < end));
        let actual = sink.rows.values().any(|row| {
            let Some(Value::Timestamp(start)) = row.get("fromDate") else {
                return false;
            };
            row.contains_key("userGroupMemberId")
                && start.as_millisecond() <= instant
                && !matches!(row["thruDate"],Value::Timestamp(t) if instant>=t.as_millisecond())
        });
        assert_eq!(expected, actual, "at {instant}");
    }
    assert_eq!(sink.rows[&encode(&member(1)).unwrap()]["thruDate"], at(10));
    assert_eq!(sink.rows[&encode(&member(13)).unwrap()]["thruDate"], Value::Null);
    let saved = |id: &str| &sink.rows[&encode(&j.resolve(&a.name, &[Value::string(id)]).unwrap().unwrap()).unwrap()];
    assert_eq!(saved("a")["pkPrimaryValue"], member(1)[0]);
    assert_eq!(saved("a")["changedByUserId"], Value::string("actor"));
    assert!(saved("a")["originalKeyJson"].as_str().unwrap().contains("fromDate:'8'"));
    assert_eq!(saved("b")["pkPrimaryValue"], member(10)[0]);
    assert_ne!(saved("c")["pkPrimaryValue"], saved("e")["pkPrimaryValue"]);
    assert!(saved("c")["pkPrimaryValue"].as_str().unwrap().starts_with("JH"));
    assert!(saved("d")["businessIdentityJson"]
        .as_str()
        .unwrap()
        .contains("userPermissionId"));
    let preserved: (String, String) = j
        .conn
        .query_row(
            "SELECT original_end,source_stamp FROM grant_source WHERE source_key=?1 AND mapping=?2",
            params![
                encode(&[Value::string("group"), Value::string("person"), at(8)]).unwrap(),
                members.name
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        preserved,
        ("1970-01-01T00:00:00.01Z".into(), "1970-01-01T00:00:00.108Z".into())
    );
    drop(j);
    let mut second = file.open(&set, "clean", false);
    let mut clean = Sink::default();
    run(&set, &mut src, &mut second, &mut mapper, &mut clean, 10, |_| Ok(())).unwrap();
    assert_eq!(clean.rows, sink.rows);
}

#[test]
fn seed_conflicts_block_only_their_own_chain_and_audits() {
    let facade = moqui_core::testing::open();
    let (set, mut mapper) = frozen("java-grants", "seeds", grants::prepare(&facade));
    let m = &set.mappings[0];
    let t = &m.table;
    let mut rows = vec![];
    for (who, end) in [("bad", 6), ("good", 7)] {
        let mut v = facade.make_value(&m.entity).unwrap();
        for (k, val) in shared::project_columns(&period(t, who, 1, Some(end))) {
            v.set(&k, val);
        }
        v.set("userGroupMemberId", Value::string(format!("SEED_{who}")));
        v.create(&facade).unwrap();
        rows.extend([period(t, who, 1, Some(4)), period(t, who, 3, Some(7))]);
    }
    let mut source = MemorySource::new(vec![
        (t.clone(), rows),
        (set.mappings[1].table.clone(), vec![]),
        (set.mappings[2].table.clone(), vec![audit("a", &m.entity, "bad", 3)]),
    ]);
    let f = File::new();
    let mut j = f.open(&set, "seed", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 4, |_| Ok(())).unwrap();
    let counts = j.counts(&m.name).unwrap();
    assert_eq!((counts["failed"], counts["blocked"], counts["written"]), (1, 1, 2));
    assert_eq!(j.counts("entity_audit_log").unwrap()["blocked"], 1);
    assert_eq!(
        j.resolve(&m.name, &[Value::string("group"), Value::string("good"), at(3)])
            .unwrap(),
        Some(vec![Value::string("SEED_good")])
    );
    assert!(sink.rows.is_empty());
}

#[test]
fn a_seed_found_only_on_a_second_target_fails_its_row_and_the_page_goes_on() {
    let bare = moqui_core::testing::open();
    let (set, mut mapper) = frozen("java-grants", "two-targets", grants::prepare(&bare));
    let m = &set.mappings[0];
    let t = &m.table;
    let rows = vec![period(t, "plain", 1, Some(6)), period(t, "seeded", 1, Some(6))];
    let source = || {
        MemorySource::new(vec![
            (t.clone(), rows.clone()),
            (set.mappings[1].table.clone(), vec![]),
            (set.mappings[2].table.clone(), vec![]),
        ])
    };
    let f = File::new();
    let mut first = f.open(&set, "first", true);
    run(
        &set,
        &mut source(),
        &mut first,
        &mut mapper,
        &mut Sink::default(),
        4,
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(first.counts(&m.name).unwrap()["written"], 2);
    drop(first);
    let seeded = moqui_core::testing::open();
    let mut v = seeded.make_value(&m.entity).unwrap();
    for (k, val) in shared::project_columns(&period(t, "seeded", 1, Some(6))) {
        v.set(&k, val);
    }
    v.set("userGroupMemberId", Value::string("SEED_seeded"));
    v.create(&seeded).unwrap();
    let (_, mut second_mapper) = frozen("java-grants", "two-targets", grants::prepare(&seeded));
    let mut second = f.open(&set, "second", false);
    let mut sink = Sink::default();
    run(
        &set,
        &mut source(),
        &mut second,
        &mut second_mapper,
        &mut sink,
        4,
        |_| Ok(()),
    )
    .unwrap();
    let counts = second.counts(&m.name).unwrap();
    assert_eq!((counts["failed"], counts["written"]), (1, 1));
    assert_eq!(sink.rows.len(), 1);
}

#[test]
fn java_audit_uses_exact_source_when_unique_and_reports_ambiguous_milliseconds() {
    let facade = moqui_core::testing::open();
    let (set, mut mapper) = frozen("java-grants", "precision", grants::prepare(&facade));
    let m = &set.mappings[0];
    let us = |n| Value::Timestamp(jiff::Timestamp::from_microsecond(n).unwrap());
    let rows = [1001, 2000, 2002].map(|n| {
        let mut row = period(&m.table, "person", 1, None);
        row.insert("from_date".into(), us(n));
        row.insert("thru_date".into(), us(n + 1));
        row
    });
    let mut source = MemorySource::new(vec![
        (m.table.clone(), rows.into()),
        (set.mappings[1].table.clone(), vec![]),
        (
            set.mappings[2].table.clone(),
            vec![audit("a", &m.entity, "person", 1), audit("b", &m.entity, "person", 2)],
        ),
    ]);
    let f = File::new();
    let mut j = f.open(&set, "precision", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 1, |_| Ok(())).unwrap();
    let counts = j.counts("entity_audit_log").unwrap();
    assert_eq!((counts["written"], counts["failed"]), (1, 1));
    let key = j
        .resolve(&m.name, &[Value::string("group"), Value::string("person"), us(1001)])
        .unwrap()
        .unwrap();
    assert!(sink.rows.values().any(|r| r.get("pkPrimaryValue") == Some(&key[0])));
}
