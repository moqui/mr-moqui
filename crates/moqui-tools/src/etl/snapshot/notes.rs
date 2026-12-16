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

//! Frozen Java events and dated notes. Keep ambiguous events internal and mark them for review.
//! The subject link is a second, restartable mapping that depends on the committed event.
use super::{
    encode,
    journal::db,
    owners::index,
    shared::{java_id, project_columns, table},
    Journal, Mapper, Mapping, Outcome, SnapshotSource,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::OptionalExtension;
const CE: &str = "mantle.party.communication.CommunicationEvent";
const PARTY: &str = "mantle.party.communication.CommunicationEventParty";
const ORDER: &str = "mantle.order.OrderCommunicationEvent";
const REQUEST: &str = "mantle.request.RequestCommEvent";
const WORK: &str = "mantle.work.effort.WorkEffortCommEvent";
const RECORD: &str = "mantle.party.communication.CommunicationEventRecord";
const EVENT: &str = "communication_event";
const INTERNAL: &str = "RecInternal";
const EXTERNAL: &str = "RecExternal";
#[derive(Default)]
struct Notes(super::orders::Orders);
pub(super) fn prepare() -> (Vec<Mapping>, impl Mapper) {
    let mut mappings = vec![];
    for (name,entity,key,cols) in [
        (EVENT,CE,"communication_event_id","communication_event_type_id contact_mech_type_enum_id status_id parent_comm_event_id root_comm_event_id from_contact_mech_id to_contact_mech_id from_party_id from_role_type_id to_party_id to_role_type_id entry_date datetime_started datetime_ended subject content_type body note reason_enum_id contact_list_id email_message_id last_updated_stamp"),
        ("communication_event_party",PARTY,"communication_event_id party_id role_type_id","contact_mech_id status_id last_updated_stamp"),
        ("request_comm_event",REQUEST,"request_id communication_event_id","last_updated_stamp"),
        ("work_effort_comm_event",WORK,"work_effort_id communication_event_id","description sequence_num last_updated_stamp"),
        ("order_communication_event",ORDER,"order_id communication_event_id","last_updated_stamp"),
        ("communication_event_purpose","mantle.party.communication.CommunicationEventPurpose","communication_event_id purpose_enum_id","description last_updated_stamp"),
    ]{
        mappings.push(Mapping{name:name.into(),entity:entity.into(),role:"message".into(),table:table(name,key,cols)});
    }
    // A reply may sort ahead of its parent or root. Restore these links after all messages exist.
    mappings.insert(
        1,
        Mapping {
            name: "communication_event_links".into(),
            ..mappings[0].clone()
        },
    );
    for (name, parent, key, link, cols) in [
        (
            "party_note",
            "mantle.party.Party",
            "party_id",
            PARTY,
            "internal_note user_id",
        ),
        (
            "order_note",
            "mantle.order.OrderHeader",
            "order_id",
            ORDER,
            "internal_note user_id",
        ),
        (
            "request_note",
            "mantle.request.Request",
            "request_id",
            REQUEST,
            "request_item_seq_id user_id",
        ),
        (
            "work_effort_note",
            "mantle.work.effort.WorkEffort",
            "work_effort_id",
            WORK,
            "internal_note user_id",
        ),
        (
            "facility_note",
            "mantle.facility.Facility",
            "facility_id",
            RECORD,
            "user_id",
        ),
        (
            "marketing_campaign_note",
            "mantle.marketing.campaign.MarketingCampaign",
            "marketing_campaign_id",
            RECORD,
            "",
        ),
    ] {
        let t = table(
            name,
            &format!("{key} note_date"),
            &format!("{cols} note_text last_updated_stamp"),
        );
        for (mapping, entity) in [(name.to_owned(), CE), (format!("link_{name}"), link)] {
            mappings.push(Mapping {
                name: mapping,
                entity: entity.into(),
                role: parent.into(),
                table: t.clone(),
            });
        }
    }
    (mappings, Notes::default())
}

struct Access {
    case_link: bool,
    confidential: bool,
    project: bool,
    internal: bool,
    client: bool,
    outside: bool,
}

impl Access {
    /// The audience of an event and its review code, one of the set in plans/archive/data-model-review/Request.md ("The audience on
    /// existing events"), which audience-backfill.sql writes too: `shared`, `case`, `project`, `participants` (and
    /// `note_flag` for a converted note).
    fn audience(&self, kind: &str) -> (&'static str, Option<&'static str>) {
        if self.confidential || self.internal {
            return (INTERNAL, (self.case_link && self.project).then_some("shared"));
        }
        let case = !matches!(kind, "" | "Comment" | "Message" | "StatusUpdate");
        // WorkEffortUpdate is MR-only. Java has no positive proof for a client-visible status update.
        let project = self.client && !matches!(kind, "" | "Comment" | "StatusUpdate");
        let (external, review) = match (self.case_link, self.project) {
            (true, true) => (case && project, Some("shared")),
            (true, false) => (case, kind.is_empty().then_some("case")),
            (false, true) => (project, (!project && kind != "Comment").then_some("project")),
            (false, false) => {
                let known = self.outside && !matches!(kind, "" | "Comment" | "StatusUpdate");
                (known, (!known).then_some("participants"))
            }
        };
        (if external { EXTERNAL } else { INTERNAL }, review)
    }
}

fn classify(j: &Journal, event: &ValueMap) -> Result<(&'static str, Option<&'static str>), Error> {
    let field = |k: &str| event.get(k).and_then(Value::as_str).unwrap_or("");
    let root = event
        .get("rootCommEventId")
        .and_then(Value::as_str)
        .unwrap_or_else(|| field("communicationEventId"));
    let a=j.conn.query_row(
    "WITH recipients(id) AS (SELECT ?2 UNION SELECT ?3 UNION SELECT party_id FROM d1_communication_event_party WHERE communication_event_id=?1),
      outside(id) AS (SELECT id FROM recipients WHERE EXISTS (SELECT 1 FROM d1_party_role WHERE party_id=id
      AND role_type_id IN ('Customer','Supplier','Vendor','ClientManager','ClientBilling','SupplierAgent','CustCompany','CustPerson'))
      AND NOT EXISTS (SELECT 1 FROM d1_party_role WHERE party_id=id AND role_type_id IN ('OrgInternal','Employee'))),
      requests AS (SELECT r.request_type_enum_id kind,r.root_work_effort_id project FROM d1_request_comm_event c
          LEFT JOIN d1_request r ON r.request_id=c.request_id WHERE c.communication_event_id IN (?1,?5)),
      cases AS (SELECT * FROM requests WHERE kind IN ('RqtSupport','RqtHrCase') OR kind IS NULL),
      work(id) AS (SELECT work_effort_id FROM d1_work_effort_comm_event WHERE communication_event_id IN (?1,?5)
         UNION SELECT project FROM requests WHERE project IS NOT NULL),
      projects AS (SELECT COALESCE(w.root_work_effort_id,w.work_effort_id) project FROM work a
         LEFT JOIN d1_work_effort w ON w.work_effort_id=a.id),
      clients(id) AS (SELECT id FROM recipients UNION SELECT to_party_id FROM d1_party_relationship
        WHERE from_party_id IN (SELECT id FROM recipients)
        AND relationship_type_enum_id IN ('PrtContact','PrtEmployee','PrtRepresentative')
        AND (from_date IS NULL OR from_date<=?4) AND (thru_date IS NULL OR thru_date>?4))
    SELECT EXISTS(SELECT 1 FROM cases), EXISTS(SELECT 1 FROM cases WHERE kind='RqtHrCase' OR kind IS NULL),
       EXISTS(SELECT 1 FROM projects),
       EXISTS(SELECT 1 FROM d1_communication_event_purpose WHERE communication_event_id=?1 AND purpose_enum_id='CpServiceInternal'),
       NOT EXISTS(SELECT 1 FROM projects p WHERE NOT EXISTS(
            SELECT 1 FROM d1_work_effort_party w WHERE w.work_effort_id=p.project AND
            w.party_id IN (SELECT id FROM clients) AND w.role_type_id IN ('Customer','CustomerBillTo','ClientManager','ClientBilling') AND
            (w.from_date IS NULL OR w.from_date<=?4) AND (w.thru_date IS NULL OR w.thru_date>?4))),
       EXISTS(SELECT 1 FROM outside)",
       rusqlite::params![field("communicationEventId"),field("fromPartyId"),field("toPartyId"),match event.get("entryDate"){Some(Value::Timestamp(t))=>Some(t.as_microsecond()),_=>None},root],
       |r|Ok(Access{case_link:r.get(0)?,confidential:r.get(1)?,project:r.get(2)?,internal:r.get(3)?,client:r.get(4)?,outside:r.get(5)?})).map_err(db)?;
    if a.project && !a.case_link && field("statusId") == "CeCancelled" {
        return Ok((INTERNAL, Some("project")));
    }
    if a.project && a.case_link && field("statusId") == "CeCancelled" {
        return Ok((INTERNAL, Some("shared")));
    }
    Ok(a.audience(field("communicationEventTypeId")))
}

impl Mapper for Notes {
    fn preflight(
        &mut self,
        _: &[Mapping],
        source: &mut dyn SnapshotSource,
        j: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        self.0 = super::orders::Orders::load(source, limit)?;
        index(
            vec![
                table("user_account", "user_id", "party_id"),
                table("party_role", "party_id role_type_id", ""),
                table(
                    "communication_event_party",
                    "communication_event_id party_id role_type_id",
                    "",
                ),
                table(
                    "communication_event_purpose",
                    "communication_event_id purpose_enum_id",
                    "",
                ),
                table("request", "request_id", "request_type_enum_id root_work_effort_id"),
                table("work_effort", "work_effort_id", "root_work_effort_id"),
                table(
                    "party_relationship",
                    "party_relationship_id",
                    "from_party_id to_party_id relationship_type_enum_id from_date thru_date",
                ),
                table("request_comm_event", "request_id communication_event_id", ""),
                table("work_effort_comm_event", "work_effort_id communication_event_id", ""),
                table(
                    "work_effort_party",
                    "work_effort_id party_id role_type_id from_date",
                    "thru_date",
                ),
            ],
            source,
            j,
            limit,
        )?;
        j.conn
            .execute_batch(
                "CREATE INDEX contact_parties ON d1_party_relationship(from_party_id);
            CREATE INDEX by_case_event ON d1_request_comm_event(communication_event_id);
            CREATE INDEX by_work_event ON d1_work_effort_comm_event(communication_event_id)",
            )
            .map_err(db)
    }
    fn project(&mut self, m: &Mapping, source: &ValueMap, _: Option<&[Value]>, j: &Journal) -> Result<Outcome, Error> {
        let mut key = m.table.key(source)?;
        let mut row = project_columns(source);
        let order = source.get("order_id").and_then(Value::as_str);
        let scope = if let Some(id) = order {
            match self.0.header_scope(id) {
                Ok(scope) => Some(scope),
                Err(reason) => return Ok(Outcome::Failed(reason)),
            }
        } else {
            None
        };
        if m.role == "message" {
            if m.entity == CE {
                // Audience depends on the root even when its FK must wait for the second pass.
                let (audience, review) = classify(j, &row)?;
                if m.name == EVENT {
                    row.shift_remove("parentCommEventId");
                    row.shift_remove("rootCommEventId");
                } else {
                    let refs: Vec<_> = ["parentCommEventId", "rootCommEventId"]
                        .iter()
                        .filter_map(|k| row.get(*k).filter(|v| !v.is_null()))
                        .collect();
                    if refs.is_empty() {
                        return Ok(Outcome::Excluded("not_reply"));
                    }
                    for value in refs.into_iter().chain(key.iter()) {
                        if j.resolve(EVENT, std::slice::from_ref(value))?.is_none() {
                            return Ok(Outcome::Blocked {
                                mapping: EVENT.into(),
                                key: vec![value.clone()],
                            });
                        }
                    }
                }
                row.insert("audienceEnumId".into(), Value::string(audience));
                if let Some(code) = review {
                    row.insert("audienceReviewCode".into(), Value::string(code));
                }
            } else {
                let id = vec![row["communicationEventId"].clone()];
                if j.resolve(EVENT, &id)?.is_none() {
                    return Ok(Outcome::Blocked {
                        mapping: EVENT.into(),
                        key: id,
                    });
                }
                if row.get("purposeEnumId").and_then(Value::as_str) == Some("CpServiceInternal") {
                    return Ok(Outcome::Excluded("audience_on_event"));
                }
            }
        } else if m.entity == CE {
            let id = note_id(&m.name, &encode(&key)?);
            let mut body = row.get("noteText").and_then(Value::as_str).unwrap_or("").to_owned();
            if let Some(seq) = row
                .get("requestItemSeqId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                body = format!("Request item {seq}\n{body}");
            }
            let internal = row.get("internalNote").and_then(Value::as_str);
            let note_user = row.get("userId").cloned().unwrap_or(Value::Null);
            let author = if let Some(user) = row.get("userId").and_then(Value::as_str) {
                j.conn
                    .query_row("SELECT party_id FROM d1_user_account WHERE user_id=?1", [user], |r| {
                        r.get::<_, Option<String>>(0)
                    })
                    .optional()
                    .map_err(db)?
                    .flatten()
            } else {
                None
            };
            let visibility = if internal == Some("N") { EXTERNAL } else { INTERNAL };
            let review = note_needs_review(&m.name, internal);
            row.retain(|k, _| k == "lastUpdatedStamp");
            for (name, value) in [
                ("communicationEventId", id.clone()),
                ("entryDate", key[1].clone()),
                ("body", Value::string(body)),
                ("fromPartyId", author.map_or(Value::Null, Value::string)),
                ("communicationEventTypeId", Value::string("Comment")),
                ("contactMechTypeEnumId", Value::string("CmtWebForm")),
                ("contentType", Value::string("text/plain")),
                ("statusId", Value::string("CeSent")),
                ("audienceEnumId", Value::string(visibility)),
                ("noteUserId", note_user),
                ("isRecordNote", Value::string("Y")),
            ] {
                row.insert(name.into(), value);
            }
            if review {
                row.insert("audienceReviewCode".into(), Value::string("note_flag"));
            }
            key = vec![id];
        } else {
            let Some(event) = j.resolve(&m.table.name, &key)? else {
                return Ok(Outcome::Blocked {
                    mapping: m.table.name.clone(),
                    key,
                });
            };
            let parent = key[0].clone();
            let id = event[0].clone();
            row.retain(|k, _| k == "lastUpdatedStamp");
            row.insert("communicationEventId".into(), id.clone());
            if m.entity == PARTY {
                row.insert("partyId".into(), parent.clone());
                row.insert("roleTypeId".into(), Value::string("_NA_"));
                key = vec![id, parent, Value::string("_NA_")];
            } else if m.entity == RECORD {
                row.insert("recordId".into(), parent.clone());
                row.insert("recordEntityName".into(), Value::string(&m.role));
                row.insert("linkedDate".into(), key[1].clone());
                key = vec![id, Value::string(&m.role), parent];
            } else {
                let field = match m.entity.as_str() {
                    ORDER => "orderId",
                    REQUEST => "requestId",
                    WORK => "workEffortId",
                    _ => return Err(Error::new("Unknown note join")),
                };
                row.insert(field.into(), parent.clone());
                key = vec![parent, id];
            }
        }
        if let Some((owner, buyer)) = scope {
            if m.entity == CE {
                row.insert("noteOrderId".into(), source["order_id"].clone());
                row.insert("noteOrganizationPartyId".into(), owner);
                row.insert("noteBuyerOrganizationPartyId".into(), buyer);
            } else {
                row.insert("organizationPartyId".into(), owner);
                row.insert("buyerOrganizationPartyId".into(), buyer);
            }
        }
        Ok(Outcome::Write { row, key })
    }
}

/// The event a dated note becomes.
fn note_id(name: &str, key: &str) -> Value {
    java_id("CE", &[name, ":", key])
}

/// Whether a converted note's audience is uncertain, so it is imported internal and reported (M2): a note of a record a
/// customer or client may see (a work effort, order, party or request) without Java's internal flag. Request notes
/// have no flag at all. Facility and campaign notes have no outside audience.
fn note_needs_review(table: &str, internal: Option<&str>) -> bool {
    matches!(table, "work_effort_note" | "order_note" | "party_note" | "request_note")
        && !matches!(internal, Some("N" | "Y"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_note_keeps_its_event_id_between_a_rehearsal_and_the_cutover() {
        assert_eq!(
            note_id("party_note", r#"["P"]"#).as_str(),
            Some("JAVA_CE_2e963d0db3994974126b232c6d554f8c")
        );
    }

    #[test]
    fn a_note_with_no_audience_flag_on_a_record_with_outside_readers_is_reported() {
        assert!(super::note_needs_review("request_note", None));
        assert!(super::note_needs_review("party_note", Some("")));
        assert!(!super::note_needs_review("order_note", Some("Y")));
        assert!(!super::note_needs_review("facility_note", None));
        assert!(!super::note_needs_review("marketing_campaign_note", None));
    }

    #[test]
    fn external_readers_need_both_case_and_project_visibility() {
        let mut facts = Access {
            case_link: true,
            confidential: false,
            project: true,
            internal: false,
            client: true,
            outside: true,
        };
        assert_eq!(facts.audience("Email"), (EXTERNAL, Some("shared")));
        for kind in ["", "Message", "StatusUpdate", "Comment"] {
            assert_eq!(facts.audience(kind).0, INTERNAL);
        }
        facts.client = false;
        assert_eq!(facts.audience("Email"), (INTERNAL, Some("shared")));
        facts.project = false;
        assert_eq!(facts.audience("Phone"), (EXTERNAL, None));
        assert_eq!(facts.audience(""), (INTERNAL, Some("case")));
        facts.internal = true;
        assert_eq!(facts.audience("Phone").0, INTERNAL);
        facts.internal = false;
        facts.confidential = true;
        assert_eq!(facts.audience("Email").0, INTERNAL);
        facts.confidential = false;
        facts.case_link = false;
        assert_eq!(facts.audience("Email").0, EXTERNAL);
        assert_eq!(facts.audience("Comment").0, INTERNAL);
        facts.outside = false;
        assert_eq!(facts.audience("Email"), (INTERNAL, Some("participants")));
    }
}
