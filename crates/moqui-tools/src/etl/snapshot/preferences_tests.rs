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

const PREFERENCE: &str = "mantle.ledger.config.PartyAcctgPreference";

/// A target that keeps the raised counters apart, as the writer raises them in the row already there.
#[derive(Default)]
struct Raising(Sink, Vec<ValueMap>);

impl Target for Raising {
    fn write(&mut self, mapping: &Mapping, rows: &[Write]) -> Result<(), Error> {
        if mapping.name == "party_acctg_preference_counters" {
            self.1.extend(rows.iter().map(|w| w.row.clone()));
            return Ok(());
        }
        self.0.write(mapping, rows)
    }
}

#[test]
fn a_preference_is_copied_and_an_installed_one_is_taken_only_when_it_is_the_same() {
    let (set, mut mapper) = frozen("java-acctg-preferences", "prefs", preferences::prepare(&NOTHING));
    let t = set.mappings[0].table.clone();
    let rows = [
        // the seed's, which Java wrote with an empty prefix and the seed loader with none
        "organization_party_id=DefaultSettings base_currency_uom_id=USD invoice_id_prefix= cogs_method_enum_id=CogsActualCost invoice_last_number=7",
        "organization_party_id=ORG base_currency_uom_id=EUR invoice_id_prefix=INV- order_last_number=41",
        "organization_party_id=OTHER base_currency_uom_id=USD",
    ];
    let mut src = MemorySource::new(vec![(t.clone(), rows.iter().map(|text| named(&t, text)).collect())]);
    let field = shared::table("t", "organizationPartyId", "baseCurrencyUomId cogsMethodEnumId");
    let installed = Held(vec![
        (
            PREFERENCE,
            named(
                &field,
                "organizationPartyId=DefaultSettings baseCurrencyUomId=USD cogsMethodEnumId=CogsActualCost",
            ),
        ),
        (
            PREFERENCE,
            named(&field, "organizationPartyId=OTHER baseCurrencyUomId=CAD"),
        ),
    ]);
    let (_, mut mapper_installed) = preferences::prepare(&installed);
    let file = File::new();
    let mut target = Raising::default();
    let mut j = file.open(&set, "prefs", true);
    run(
        &set,
        &mut src,
        &mut j,
        &mut mapper_installed,
        &mut target,
        2,
        |_| Ok(()),
    )
    .unwrap();
    let Raising(sink, raised) = target;
    // the seed's preference is the same but for its counter, which is raised to Java's
    let counters = |org: &str| {
        raised
            .iter()
            .find(|row| row["organizationPartyId"].as_str() == Some(org))
            .cloned()
    };
    assert_eq!(
        counters("DefaultSettings").unwrap()["invoiceLastNumber"].as_str(),
        Some("7")
    );
    assert!(!counters("DefaultSettings").unwrap().contains_key("baseCurrencyUomId"));
    assert_eq!(reason(&j, "party_acctg_preference_counters", &["OTHER"]), "no_counters");
    assert_eq!(reason(&j, "party_acctg_preference", &["DefaultSettings"]), "written");
    assert_eq!(
        reason(&j, "party_acctg_preference", &["OTHER"]),
        "installed-preference-differs"
    );
    let org = &sink.rows[&encode(&[Value::string("ORG")]).unwrap()];
    assert_eq!(org["invoiceIdPrefix"].as_str(), Some("INV-"));
    assert_eq!(org["orderLastNumber"].as_str(), Some("41"));
    // Java had none of the switches that stay: they keep their defaults
    assert!(!org.contains_key("invoiceApprovalRequired") && !org.contains_key("allowAccountingSelfApproval"));
    assert_eq!(sink.rows.len(), 1);
    // with nothing installed every row is written
    let file = File::new();
    let mut j = file.open(&set, "clean", true);
    let mut clean = Raising::default();
    run(&set, &mut src, &mut j, &mut mapper, &mut clean, 2, |_| Ok(())).unwrap();
    assert_eq!(clean.0.rows.len(), 3);
}
