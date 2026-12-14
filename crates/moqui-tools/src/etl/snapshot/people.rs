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

//! Keep the payroll header and its details together across restarts. A Java class skill has no
//! start and historical leave has day precision. Neither belongs in the timestamp overlap pass.
use super::{
    encode,
    overlap::{self, disjoint, Installed},
    periods,
    shared::{is_id, period_row, primary, project_columns, table},
    Journal, Mapper, Mapping, Outcome, SnapshotSource,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

const SKILL: &str = "empl_position_class_skill";
const HISTORY: &str = "employment_pay_history";
const DETAIL: &str = "employment_pay_detail";
pub(super) const WAGE: &str = "payroll_garnish_min_wage";

struct People<'a, P> {
    periods: P,
    target: &'a dyn Installed,
}

pub(super) fn prepare(target: &dyn Installed) -> (Vec<Mapping>, impl Mapper + '_) {
    let (mut mappings, periods) = periods::people(target);
    for (name, entity, keys, fields) in [
        (
            SKILL,
            "mantle.humanres.position.EmplPositionClassSkill",
            "empl_position_class_id skill_type_enum_id",
            "",
        ),
        (
            "employment_leave",
            "mantle.humanres.employment.EmploymentLeave",
            "party_relationship_id from_date",
            "thru_date leave_type_enum_id leave_reason_enum_id leave_approved approver_party_id description",
        ),
        (
            HISTORY,
            "mantle.humanres.employment.EmploymentPayHistory",
            "party_relationship_id pay_date",
            "time_period_id invoice_id internal_payroll pay_amount taxable_pay_amount social_taxable_pay_amount medical_taxable_pay_amount net_pay_amount disposable_pay_amount taxable_ytd_income social_taxable_ytd_income medical_taxable_ytd_income currency_uom_id",
        ),
        (
            DETAIL,
            "mantle.humanres.employment.EmploymentPayDetail",
            "employment_pay_detail_id",
            "party_relationship_id pay_date payroll_adjustment_id adj_calc_service_id item_type_enum_id quantity amount is_employer_paid tax_authority_id payee_party_id payee_reference",
        ),
    ] {
        mappings.push(primary(entity, table(name, keys, &format!("{fields} last_updated_stamp"))));
    }
    (mappings, People { periods, target })
}

impl<P: Mapper> Mapper for People<'_, P> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        let dated = mappings
            .iter()
            .filter(|m| {
                m.name == SKILL || m.table.key.last().is_some_and(|k| k == "from_date") && m.name != "employment_leave"
            })
            .cloned()
            .collect::<Vec<_>>();
        self.periods.preflight(&dated, source, journal, limit)
    }
    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        match m.name.as_str() {
            DETAIL => {
                let header = vec![source["party_relationship_id"].clone(), source["pay_date"].clone()];
                if !is_id(&header[0]) || !matches!(header[1], Value::Date(_)) {
                    return Ok(Outcome::Failed("invalid-pay-reference"));
                }
                let Some(id) = journal.resolve(HISTORY, &header)? else {
                    return Ok(Outcome::Blocked {
                        mapping: HISTORY.into(),
                        key: header,
                    });
                };
                let mut row = project_columns(source);
                row.shift_remove("partyRelationshipId");
                row.shift_remove("payDate");
                row.insert("employmentPayHistoryId".into(), id[0].clone());
                let key = m.table.key(source)?;
                if !is_id(&key[0]) {
                    return Ok(Outcome::Failed("invalid-pay-detail"));
                }
                Ok(Outcome::Write { key, row })
            }
            SKILL | "employment_leave" | HISTORY => {
                let key = m.table.key(source)?;
                if !is_id(&key[0])
                    || !(if m.name == SKILL {
                        is_id(&key[1])
                    } else {
                        matches!(key[1], Value::Date(_))
                    })
                {
                    return Ok(Outcome::Failed("invalid-people-key"));
                }
                if m.name == "employment_leave"
                    && matches!((&key[1],&source["thru_date"]),(Value::Date(a),Value::Date(b)) if b<a)
                {
                    return Ok(Outcome::Failed("invalid-leave-dates"));
                }
                let key = encode(&key)?;
                if overlap::held(journal, &m.name, &key)? {
                    return Ok(Outcome::Failed(overlap::INSTALLED_REASON));
                }
                Ok(period_row(m, &key, project_columns(source)))
            }
            WAGE => {
                let outcome = self.periods.project(m, source, assigned, journal)?;
                if let Outcome::Write { key, row } = &outcome {
                    let fields = [
                        "payrollGarnishMinWageId",
                        "timePeriodTypeId",
                        "fromDate",
                        "thruDate",
                        "minimumWage",
                        "rangeLow",
                        "rangeHigh",
                    ]
                    .map(String::from);
                    let mut saved = Vec::new();
                    let place = ("stateOrCountryGeoId", &row["stateOrCountryGeoId"]);
                    self.target.rows(&m.entity, &fields, Some(place), &mut |installed| {
                        if installed["timePeriodTypeId"] == row["timePeriodTypeId"] {
                            saved.push(installed);
                        }
                        Ok(())
                    })?;
                    let mut seed = None;
                    for installed in &saved {
                        let id = &installed["payrollGarnishMinWageId"];
                        if id == &key[0] && assigned == Some(key.as_slice()) {
                            continue;
                        }
                        let start = &installed["fromDate"];
                        let end = &installed["thruDate"];
                        if start == &row["fromDate"]
                            && end == &row["thruDate"]
                            && seed.is_none()
                            && is_id(id)
                            && ["minimumWage", "rangeLow", "rangeHigh"]
                                .iter()
                                .all(|k| same_amount(&installed[*k], &row[*k]))
                        {
                            seed = Some(id.clone());
                        } else if start == &row["fromDate"] || !disjoint(start, end, &row["fromDate"], &row["thruDate"])
                        {
                            return Ok(Outcome::Failed("conflicting-wage-table"));
                        }
                    }
                    if let Some(id) = seed {
                        return Ok(Outcome::Reconciled(vec![id]));
                    }
                    if assigned.is_some_and(|a| a != key.as_slice()) {
                        return Ok(Outcome::Failed("missing-wage-table"));
                    }
                }
                Ok(outcome)
            }
            _ => self.periods.project(m, source, assigned, journal),
        }
    }
}

// Java decimal equality includes scale. The two schemas store these amounts at different scales.
fn same_amount(installed: &Value, source: &Value) -> bool {
    match (installed, source) {
        (Value::Null, Value::Null) => true,
        (Value::Decimal(a), Value::Decimal(b)) => a == b,
        _ => false,
    }
}

#[test]
fn installed_wages_allow_scale_changes_but_no_rounding() {
    let amount = |s: &str| Value::Decimal(s.parse().unwrap());
    assert!(same_amount(&amount("7.25"), &amount("7.250000")));
    assert!(!same_amount(&amount("7.25"), &amount("7.250001")));
    assert!(!same_amount(&Value::Null, &amount("0.000000")));
}
