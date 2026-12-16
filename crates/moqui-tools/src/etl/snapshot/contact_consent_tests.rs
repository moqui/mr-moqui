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

/// 12 #26: a refused Java address is one global withdrawal of its marketing purpose, whatever its purposes; a `Y` is never a
/// grant; a postal address has no marketing purpose; a resumed run and a clean one write the same rows.
#[test]
fn a_refused_java_address_is_one_withdrawal_and_a_grant_is_reviewed() {
    let (set, mut mapper) = frozen("java-contact-consent", "consent", contact_consent::prepare());
    let mapping = &set.mappings[0];
    let mechs = Table {
        schema: "public".into(),
        name: "contact_mech".into(),
        key: vec!["contact_mech_id".into()],
        columns: vec!["contact_mech_id".into(), "contact_mech_type_enum_id".into()],
    };
    let kinds = [
        ("EM1", "CmtEmailAddress"),
        ("EM2", "CmtEmailAddress"),
        ("PA1", "CmtPostalAddress"),
        ("PH1", "CmtTelecomNumber"),
    ]
    .map(|(id, kind)| {
        mechs
            .columns
            .iter()
            .cloned()
            .zip([Value::string(id), Value::string(kind)])
            .collect()
    });
    let stamp = |ms| Value::Timestamp(jiff::Timestamp::from_millisecond(ms).unwrap());
    let link = |mech, purpose, flag: Option<&str>, changed: Option<i64>| {
        mapping
            .table
            .columns
            .iter()
            .cloned()
            .zip([
                Value::string("P1"),
                Value::string(mech),
                Value::string(purpose),
                stamp(1000),
                flag.map_or(Value::Null, Value::string),
                changed.map_or(Value::Null, stamp),
            ])
            .collect()
    };
    let rows = vec![
        // one address refused under two purposes: one withdrawal, dated by its first row's change
        link("EM1", "EmailBilling", Some("N"), Some(2000)),
        link("EM1", "EmailPrimary", Some("N"), Some(3000)),
        link("EM2", "EmailBilling", None, Some(2000)),
        link("EM2", "EmailPrimary", Some("Y"), Some(2000)),
        link("PA1", "PostalPrimary", Some("N"), Some(2000)),
        link("PH1", "PhoneMobile", Some("N"), None),
    ];
    let mut source = MemorySource::new(vec![(mechs.clone(), kinds.into()), (mapping.table.clone(), rows)]);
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
    assert_eq!(resumed.rows.len(), 2);
    let by_mech = |mech: &str| {
        resumed
            .rows
            .values()
            .find(|row| row["contactMechId"] == Value::string(mech))
            .cloned()
    };
    let email = by_mech("EM1").unwrap();
    assert_eq!(email["purposeEnumId"], Value::string("PcpMarketingEmail"));
    assert_eq!(email["statusId"], Value::string("PconWithdrawn"));
    assert_eq!(email["sourceEnumId"], Value::string("PcsImport"));
    assert_eq!(email["consentDate"], stamp(2000));
    assert_eq!(email["partyId"], Value::string("P1"));
    // an id fits the 40 characters of an id field: JAVA_, two letters, and 32 of the digest
    let id = email["partyConsentId"].as_str().unwrap();
    assert!(id.starts_with("JAVA_CS_") && id.len() == 40, "{id}");
    let phone = by_mech("PH1").unwrap();
    assert_eq!(phone["purposeEnumId"], Value::string("PcpPhone"));
    assert_eq!(phone["consentDate"], stamp(1000));
    assert!(by_mech("PA1").is_none());
    assert!(by_mech("EM2").is_none());
    drop(journal);
    let mut second = file.open(&set, "second", false);
    let mut clean = Sink::default();
    run(&set, &mut source, &mut second, &mut mapper, &mut clean, 3, |_| Ok(())).unwrap();
    assert_eq!(clean.rows, resumed.rows);
}
