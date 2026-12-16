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

//! Shipments with their items, route segments, packages and labels (plans/archive/data-model-review/Order.md, the label
//! history; docs/tools/Database.md "The Java import sets"). Every row keeps its Java key. A package's route segment keeps
//! the current label of each direction, as Java's did, and each label it holds is also one issuance,
//! `ShipmentPackageLabel`, under an id made from the segment's key and direction; a tracking code with no label is
//! recorded by hand and is no issuance. The segment and its labels belong to the one organization the shipment's lines
//! have, as `refreshEvidence` of ShipmentSources.js sets it, read from the same frozen source `java-orders` reads.
//!
//! The set runs before `java-orders`, whose shipment lines name the shipment's items, and so before the work efforts of
//! `java-owners`: a shipment's three work efforts are linked after it by `java-shipment-work`.

use std::collections::{BTreeMap, BTreeSet};

use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::OptionalExtension;

use super::{
    db, encode,
    orders::Orders,
    owners::index,
    shared::{field, java_id, primary, project_columns, table, text, Pages},
    Journal, Mapper, Mapping, Outcome, SnapshotSource,
};

const SHIPMENT: &str = "mantle.shipment.Shipment";
const LABEL: &str = "mantle.shipment.ShipmentPackageLabel";
const ROUTE_SEG: &str = "shipment_package_route_seg";
/// The work efforts of a shipment, linked by `java-shipment-work` after `java-owners` has written them.
const WORK: [&str; 3] = [
    "ship_work_effort_id",
    "receive_work_effort_id",
    "assembly_work_effort_id",
];
/// The rows with a label's image: a few a page.
const IMAGES: usize = 16;

fn shipment() -> super::Table {
    table(
        "shipment",
        "shipment_id",
        "shipment_type_enum_id status_id from_party_id to_party_id bin_location_number product_store_id priority \
         entry_date ship_after_date ship_before_date estimated_ready_date estimated_ship_date estimated_arrival_date \
         latest_cancel_date packed_date pick_container_id ship_work_effort_id receive_work_effort_id \
         assembly_work_effort_id estimated_ship_cost cost_uom_id addtl_shipping_charge addtl_shipping_charge_desc \
         signature_required_enum_id handling_instructions other_party_order_id system_message_remote_id external_id \
         origin_id last_updated_stamp",
    )
}

fn route_seg() -> super::Table {
    table(
        ROUTE_SEG,
        "shipment_id shipment_package_seq_id shipment_route_segment_seq_id",
        "tracking_code tracking_url tracking_status_enum_id tracking_sub_status tracking_status_date tracking_eta \
         tracking_orig_eta box_number label_date label_url label_image label_intl_sign_image label_html label_printed \
         international_invoice international_invoice_url gateway_status gateway_message gateway_label_id \
         gateway_rate_id gateway_refund_id gateway_refund_status return_tracking_code return_tracking_url \
         return_tracking_status_enum_id return_tracking_sub_status return_tracking_status_date return_label_date \
         return_label_url return_label_image return_intl_invoice_url return_gateway_status return_gateway_message \
         return_gateway_label_id return_gateway_rate_id return_gateway_refund_status return_estimated_amount \
         return_base_amount return_actual_amount estimated_amount base_amount actual_amount package_transport_amount \
         package_service_amount package_other_amount cod_amount insurance_amount insured_amount last_updated_stamp",
    )
}

/// The mappings of `java-shipments`.
pub(super) fn definitions() -> Vec<Mapping> {
    let segment = table(
        "shipment_route_segment",
        "shipment_id shipment_route_segment_seq_id",
        "delivery_id shipping_gateway_config_id origin_facility_id origin_postal_contact_mech_id \
         origin_telecom_contact_mech_id return_postal_contact_mech_id destination_facility_id \
         dest_postal_contact_mech_id dest_telecom_contact_mech_id carrier_party_id shipment_method_enum_id \
         trade_term_enum_id customs_certify customs_certify_signer customs_contents_enum_id \
         customs_non_delivery_enum_id status_id carrier_delivery_zone carrier_restriction_codes \
         carrier_restriction_desc billing_weight billing_weight_uom_id actual_transport_cost actual_service_cost \
         actual_other_cost actual_cost cost_uom_id actual_start_date actual_arrival_date estimated_start_date \
         estimated_arrival_date master_tracking_code master_tracking_url home_delivery_type home_delivery_date \
         third_party_account_number third_party_postal_code third_party_country_geo_code high_value_report \
         last_updated_stamp",
    );
    let mut mappings = vec![
        primary(SHIPMENT, shipment()),
        primary(
            "mantle.shipment.ShipmentItem",
            table("shipment_item", "shipment_id product_id", "quantity last_updated_stamp"),
        ),
        primary(
            "mantle.shipment.ShipmentContactMech",
            table(
                "shipment_contact_mech",
                "shipment_id contact_mech_purpose_id",
                "contact_mech_id last_updated_stamp",
            ),
        ),
        primary(
            "mantle.shipment.ShipmentParty",
            table(
                "shipment_party",
                "shipment_id party_id role_type_id",
                "last_updated_stamp",
            ),
        ),
        primary("mantle.shipment.ShipmentRouteSegment", segment),
        primary(
            "mantle.shipment.ShipmentPackage",
            table(
                "shipment_package",
                "shipment_id shipment_package_seq_id",
                "shipment_box_type_id weight weight_uom_id gateway_package_id last_updated_stamp",
            ),
        ),
        primary(
            "mantle.shipment.ShipmentPackageContent",
            table(
                "shipment_package_content",
                "shipment_id shipment_package_seq_id product_id",
                "quantity last_updated_stamp",
            ),
        ),
        primary("mantle.shipment.ShipmentPackageRouteSeg", route_seg()),
    ];
    for (name, role) in [("shipment_label_out", "outgoing"), ("shipment_label_return", "return")] {
        mappings.push(Mapping {
            name: name.into(),
            entity: LABEL.into(),
            role: role.into(),
            table: route_seg(),
        });
    }
    mappings
}

/// `java-shipments`: the orders of the frozen source say whose each shipment is.
pub(super) fn prepare(source: &mut dyn SnapshotSource, limit: usize) -> Result<(Vec<Mapping>, Shipments), Error> {
    let header = table("order_header", "order_id", "");
    let headers = source.table("public", &header.name, &header.columns, &header.key)?;
    let orders = if source.count(&headers)? == 0 {
        Orders::default()
    } else {
        Orders::load(source, limit)?
    };
    Ok((
        definitions(),
        Shipments {
            orders,
            organizations: BTreeMap::new(),
            unsettled: 0,
        },
    ))
}

/// Whether a gateway's refund status says the label was refunded. Java kept the gateway's word (Shippo's `QUEUED`,
/// `PENDING`, `SUCCESS`, `ERROR`): one asked for and not done, or refused, is still issued.
fn refunded(status: Option<&str>) -> bool {
    status.is_some_and(|status| matches!(status.trim().to_ascii_uppercase().as_str(), "SUCCESS" | "REFUNDED"))
}

/// `java-shipment-work`: each shipment's work efforts, linked into the row `java-shipments` wrote.
pub(super) fn work() -> (Vec<Mapping>, impl Mapper) {
    let mapping = Mapping {
        name: "shipment_links".into(),
        entity: SHIPMENT.into(),
        role: "work".into(),
        table: shipment(),
    };
    (vec![mapping], ShipmentWork)
}

pub(super) struct Shipments {
    orders: Orders,
    /// The organization of each shipment, or none where its lines or operators are not one.
    organizations: BTreeMap<String, Option<String>>,
    /// The labels whose refund was asked for and is not done, which stay issued.
    unsettled: u64,
}

impl Shipments {
    /// The one organization of the shipment's lines that `java-orders` writes and are not cancelled, else of its
    /// operators: `common` of ShipmentSources.js.
    fn owners(&self, source: &mut dyn SnapshotSource, limit: usize) -> Result<BTreeMap<String, Option<String>>, Error> {
        let mut lines = BTreeMap::<String, BTreeSet<String>>::new();
        let wanted = table(
            "shipment_item_source",
            "shipment_item_source_id",
            "shipment_id order_id order_item_seq_id status_id",
        );
        let found = source.table("public", &wanted.name, &wanted.columns, &wanted.key)?;
        let mut pages = Pages::new(&found, limit);
        while let Some(page) = pages.next(source)? {
            for line in page {
                if text(&line, "status_id") == "SisCancelled" {
                    continue;
                }
                if let Some(owners) = self.orders.line_owners(&line) {
                    lines
                        .entry(text(&line, "shipment_id").to_owned())
                        .or_default()
                        .extend(owners);
                }
            }
        }
        let single = |ids: BTreeSet<String>| (ids.len() == 1).then(|| ids.into_iter().next()).flatten();
        let mut organizations = BTreeMap::new();
        let shipments = shipment();
        let found = source.table("public", &shipments.name, &["shipment_id".to_string()], &shipments.key)?;
        let mut pages = Pages::new(&found, limit);
        while let Some(page) = pages.next(source)? {
            for row in page {
                let id = text(&row, "shipment_id").to_owned();
                let org = match lines.remove(&id) {
                    Some(owners) => single(owners),
                    None => self.orders.operators(&id).ok().and_then(|(dispatch, receipt)| {
                        single([dispatch, receipt].into_iter().filter(|id| !id.is_empty()).collect())
                    }),
                };
                organizations.insert(id, org);
            }
        }
        Ok(organizations)
    }
}

/// Wait for the parent row of `mapping` with the columns `keys` of the row.
fn parent(j: &Journal, row: &ValueMap, mapping: &str, keys: &[&str]) -> Result<Option<Outcome>, Error> {
    let key: Vec<Value> = keys.iter().map(|name| row[*name].clone()).collect();
    if j.resolve(mapping, &key)?.is_some() {
        return Ok(None);
    }
    Ok(Some(Outcome::Blocked {
        mapping: mapping.into(),
        key,
    }))
}

/// The label a package's route segment holds for a direction, as `held` of ShipmentLabels.js reads it: a gateway's id
/// of it, where its file is, or its image. A tracking code alone is no label.
fn holds(row: &ValueMap, prefix: &str) -> bool {
    let named = |name: &str| format!("{prefix}{name}");
    field(row, &named("gateway_label_id")).is_some_and(|id| !id.trim().is_empty())
        || field(row, &named("label_url")).is_some_and(|url| !url.trim().is_empty())
        || !row[&named("label_image")].is_null()
}

impl Mapper for Shipments {
    fn preflight(
        &mut self,
        _: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        self.organizations = self.owners(source, limit)?;
        let statuses = table(
            ROUTE_SEG,
            "shipment_id shipment_package_seq_id shipment_route_segment_seq_id",
            "gateway_refund_status return_gateway_refund_status",
        );
        let statuses = source.table("public", &statuses.name, &statuses.columns, &statuses.key)?;
        self.unsettled = 0;
        let mut pages = Pages::new(&statuses, limit);
        while let Some(page) = pages.next(source)? {
            for row in page {
                for column in ["gateway_refund_status", "return_gateway_refund_status"] {
                    let status = field(&row, column).filter(|status| !status.trim().is_empty());
                    if status.is_some() && !refunded(status) {
                        self.unsettled += 1;
                    }
                }
            }
        }
        index(
            vec![
                table("shipment", "shipment_id", "cost_uom_id"),
                table(
                    "shipment_route_segment",
                    "shipment_id shipment_route_segment_seq_id",
                    "carrier_party_id shipment_method_enum_id shipping_gateway_config_id cost_uom_id",
                ),
            ],
            source,
            journal,
            limit,
        )
    }

    fn remarks(&self) -> Vec<String> {
        if self.unsettled == 0 {
            return Vec::new();
        }
        vec![format!(
            "{} labels have a refund asked for and not done (pending or refused): they are imported as issued",
            self.unsettled
        )]
    }

    fn page_limit(&self, mapping: &Mapping, limit: usize) -> usize {
        if mapping.table.name == ROUTE_SEG {
            limit.min(IMAGES)
        } else {
            limit
        }
    }

    fn project(&mut self, m: &Mapping, source: &ValueMap, _: Option<&[Value]>, j: &Journal) -> Result<Outcome, Error> {
        let mut row = project_columns(source);
        let wait = match m.table.name.as_str() {
            "shipment" => {
                for name in WORK {
                    row.shift_remove(&super::shared::camel(name));
                }
                None
            }
            "shipment_package_content" => parent(
                j,
                source,
                "shipment_package",
                &["shipment_id", "shipment_package_seq_id"],
            )?,
            ROUTE_SEG if m.entity == LABEL => parent(
                j,
                source,
                ROUTE_SEG,
                &m.table.key.iter().map(String::as_str).collect::<Vec<_>>(),
            )?,
            ROUTE_SEG => match parent(
                j,
                source,
                "shipment_package",
                &["shipment_id", "shipment_package_seq_id"],
            )? {
                Some(wait) => Some(wait),
                None => parent(
                    j,
                    source,
                    "shipment_route_segment",
                    &["shipment_id", "shipment_route_segment_seq_id"],
                )?,
            },
            _ => parent(j, source, "shipment", &["shipment_id"])?,
        };
        if let Some(wait) = wait {
            return Ok(wait);
        }
        if m.table.name != ROUTE_SEG {
            return Ok(Outcome::Write {
                key: m.table.key(source)?,
                row,
            });
        }
        let shipment = text(source, "shipment_id");
        let organization = self
            .organizations
            .get(shipment)
            .cloned()
            .flatten()
            .map_or(Value::Null, Value::string);
        if m.entity != LABEL {
            row.insert("organizationPartyId".into(), organization);
            return Ok(Outcome::Write {
                key: m.table.key(source)?,
                row,
            });
        }
        label(m, source, organization, j)
    }
}

/// The issuance of the label a segment holds for the mapping's direction.
fn label(m: &Mapping, source: &ValueMap, organization: Value, j: &Journal) -> Result<Outcome, Error> {
    let back = m.role == "return";
    let prefix = if back { "return_" } else { "" };
    if !holds(source, prefix) {
        let tracked = field(source, &format!("{prefix}tracking_code")).is_some_and(|code| !code.trim().is_empty());
        return Ok(Outcome::Excluded(if tracked { "tracking_by_hand" } else { "no_label" }));
    }
    let own = |name: &str| source[&format!("{prefix}{name}")].clone();
    let segment = j
        .conn
        .query_row(
            "SELECT r.carrier_party_id,r.shipment_method_enum_id,r.shipping_gateway_config_id,
                coalesce(r.cost_uom_id,s.cost_uom_id)
            FROM d1_shipment_route_segment r LEFT JOIN d1_shipment s USING(shipment_id)
            WHERE r.shipment_id=? AND r.shipment_route_segment_seq_id=?",
            [
                text(source, "shipment_id"),
                text(source, "shipment_route_segment_seq_id"),
            ],
            |r| Ok([0, 1, 2, 3].map(|i| r.get::<_, Option<String>>(i).ok().flatten())),
        )
        .optional()
        .map_err(db)?;
    let Some([carrier, method, gateway, currency]) = segment else {
        return Ok(Outcome::Failed("route_segment_unknown"));
    };
    let key = m.table.key(source)?;
    let id = java_id("SL", &[encode(&key)?.as_str(), m.role.as_str()]);
    // what the carrier charges for it, as held() reads it, in the cost currency of its segment or shipment
    let amount = if back {
        ["return_actual_amount", "return_estimated_amount"].as_slice()
    } else {
        ["base_amount", "actual_amount", "estimated_amount"].as_slice()
    }
    .iter()
    .map(|name| &source[*name])
    .find(|value| !value.is_null())
    .cloned()
    .unwrap_or(Value::Null);
    let refunded = refunded(field(source, &format!("{prefix}gateway_refund_status")));
    let text_of = |value: Option<String>| value.map_or(Value::Null, Value::string);
    let mut row = ValueMap::default();
    for (name, value) in [
        ("shipmentPackageLabelId", id.clone()),
        ("shipmentId", source["shipment_id"].clone()),
        ("shipmentPackageSeqId", source["shipment_package_seq_id"].clone()),
        (
            "shipmentRouteSegmentSeqId",
            source["shipment_route_segment_seq_id"].clone(),
        ),
        ("isReturnLabel", Value::string(if back { "Y" } else { "N" })),
        (
            "statusId",
            Value::string(if refunded { "SplRefunded" } else { "SplIssued" }),
        ),
        ("shippingGatewayConfigId", text_of(gateway)),
        ("carrierPartyId", text_of(carrier)),
        ("shipmentMethodEnumId", text_of(method)),
        ("trackingCode", own("tracking_code")),
        ("trackingUrl", own("tracking_url")),
        ("gatewayLabelId", own("gateway_label_id")),
        ("gatewayRateId", own("gateway_rate_id")),
        // Java kept the refund's id only for the outgoing label
        (
            "gatewayRefundId",
            if back {
                Value::Null
            } else {
                source["gateway_refund_id"].clone()
            },
        ),
        ("labelUrl", own("label_url")),
        (
            "labelAmountUomId",
            if amount.is_null() {
                Value::Null
            } else {
                text_of(currency)
            },
        ),
        ("labelAmount", amount),
        ("issuedDate", own("label_date")),
        ("organizationPartyId", organization),
        ("lastUpdatedStamp", source["last_updated_stamp"].clone()),
    ] {
        row.insert(name.into(), value);
    }
    Ok(Outcome::Write { key: vec![id], row })
}

struct ShipmentWork;

impl Mapper for ShipmentWork {
    fn project(&mut self, m: &Mapping, source: &ValueMap, _: Option<&[Value]>, _: &Journal) -> Result<Outcome, Error> {
        if WORK.iter().all(|name| source[*name].is_null()) {
            return Ok(Outcome::Excluded("no_work_effort"));
        }
        // the whole row as java-shipments wrote it, with its work efforts: the writer fills in only those
        Ok(Outcome::Write {
            key: m.table.key(source)?,
            row: project_columns(source),
        })
    }
}
