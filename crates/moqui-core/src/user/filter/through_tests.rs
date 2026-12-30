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

use std::path::PathBuf;
use std::sync::Arc;

use moqui_lib::object::{basic_convert, Value};

use super::super::super::session;
use super::super::tests::{create, facade_with, temp_dir, write_mode, TempDir};
use crate::context::{ErrorKind, ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;
use crate::script::clear_context_stack;
use crate::transaction::TransactionAttribute;

// not in a moqui package: the entity filters leave the framework's entities alone
const ENTITIES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<entities>
    <entity entity-name="Order" package="test.hold">
        <field name="orderId" type="id" is-pk="true"/>
        <field name="ownerPartyId" type="id"/>
    </entity>
    <entity entity-name="OrderPart" package="test.hold">
        <field name="orderId" type="id" is-pk="true"/>
        <field name="partSeqId" type="id" is-pk="true"/>
        <field name="quantity" type="number-integer"/>
        <relationship type="one" related="test.hold.Order" filter-through="all"/>
    </entity>
    <entity entity-name="PartNote" package="test.hold">
        <field name="noteId" type="id" is-pk="true"/>
        <field name="orderId" type="id"/>
        <field name="partSeqId" type="id"/>
        <field name="noteText" type="text-medium"/>
        <relationship type="one" related="test.hold.OrderPart" filter-through="all"/>
    </entity>
    <entity entity-name="Asset" package="test.hold">
        <field name="assetId" type="id" is-pk="true"/>
        <field name="ownerPartyId" type="id"/>
    </entity>
    <entity entity-name="Reservation" package="test.hold">
        <field name="reservationId" type="id" is-pk="true"/>
        <field name="orderId" type="id"/>
        <field name="assetId" type="id"/>
        <relationship type="one" related="test.hold.Order" filter-through="any"/>
        <relationship type="one" related="test.hold.Asset" filter-through="any"/>
    </entity>
    <entity entity-name="Term" package="test.hold">
        <field name="termId" type="id" is-pk="true"/>
        <field name="ownerPartyId" type="id"/>
        <field name="description" type="text-medium"/>
    </entity>
    <entity entity-name="TermUse" package="test.hold">
        <field name="useId" type="id" is-pk="true"/>
        <field name="termId" type="id"/>
        <relationship type="one" related="test.hold.Term" filter-through="all" filter-empty="shared"/>
    </entity>
    <entity entity-name="Lead" package="test.hold">
        <field name="leadId" type="id" is-pk="true"/>
        <field name="ownerPartyId" type="id"/>
    </entity>
    <entity entity-name="Plan" package="test.hold">
        <field name="planId" type="id" is-pk="true"/>
        <field name="orderId" type="id"/>
    </entity>
    <view-entity entity-name="PartAndOrder" package="test.hold">
        <member-entity entity-alias="PART" entity-name="test.hold.OrderPart"/>
        <member-entity entity-alias="ORD" entity-name="test.hold.Order" join-from-alias="PART"><key-map field-name="orderId"/></member-entity>
        <alias entity-alias="PART" name="orderId"/>
        <alias entity-alias="PART" name="partSeqId"/>
        <alias entity-alias="ORD" name="ownerPartyId"/>
    </view-entity>
    <view-entity entity-name="PartAndNote" package="test.hold">
        <member-entity entity-alias="NOTE" entity-name="test.hold.PartNote"/>
        <member-entity entity-alias="PART" entity-name="test.hold.OrderPart" join-from-alias="NOTE">
            <key-map field-name="orderId"/><key-map field-name="partSeqId"/></member-entity>
        <alias entity-alias="NOTE" name="noteId"/>
        <alias entity-alias="PART" name="quantity"/>
    </view-entity>
    <view-entity entity-name="AssetReserved" package="test.hold">
        <member-entity entity-alias="AST" entity-name="test.hold.Asset"/>
        <member-entity entity-alias="RES" entity-name="test.hold.Reservation" join-from-alias="AST" join-optional="true">
            <key-map field-name="assetId"/></member-entity>
        <member-entity entity-alias="PART" entity-name="test.hold.OrderPart" join-from-alias="RES" join-optional="true">
            <key-map field-name="orderId"/></member-entity>
        <alias entity-alias="AST" name="assetId"/>
        <alias entity-alias="AST" name="ownerPartyId"/>
        <alias entity-alias="PART" name="quantity"/>
    </view-entity>
</entities>
"#;

const FILTER_SET: &str = "moqui.security.EntityFilterSet";
const FILTER: &str = "moqui.security.EntityFilter";

/// The filters of a user of organizations ORG1 and ORG2, on every entity of the test: orders, assets, terms and leads by
/// their owner, the others as their relationships say.
struct World {
    facade: EntityFacade,
    context: ExecutionContext,
    _factory: Arc<ExecutionContextFactory>,
    _dirs: [TempDir; 2],
}

impl World {
    fn new() -> Self {
        session::reset_session();
        clear_context_stack();
        let runtime = temp_dir("filter-through-runtime");
        let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
        let factory = {
            let _lock = session::cookie_property_lock();
            ExecutionContextFactory::boot_with_framework(runtime.path(), &framework).expect("boot")
        };
        write_mode(&factory, "refuse");
        let (facade, model_dir) = facade_with(ENTITIES);
        factory.set_entity(facade.clone());
        let context = factory.new_context();
        Self {
            facade,
            context,
            _factory: factory,
            _dirs: [runtime, model_dir],
        }
    }

    /// Run `body` in the context, as the user, with the grant and its filters stored.
    fn run(&self, body: impl FnOnce(&Self)) {
        let _entered = self.context.enter();
        session::set_user("hold-user", "hold-user");
        self.unfiltered(|| {
            self.store(
                "moqui.security.ArtifactGroupMember",
                &[
                    ("artifactGroupId", "TEST_HOLD"),
                    ("artifactName", r"test\.hold\..*"),
                    ("artifactTypeEnumId", "AT_ENTITY"),
                    ("nameIsPattern", "Y"),
                ],
            );
            self.store(
                "moqui.security.ArtifactAuthz",
                &[
                    ("artifactAuthzId", "TEST_HOLD_AUTHZ"),
                    ("userGroupId", "ALL_USERS"),
                    ("artifactGroupId", "TEST_HOLD"),
                    ("authzTypeEnumId", "AUTHZT_ALLOW"),
                    ("authzActionEnumId", "AUTHZA_ALL"),
                ],
            );
            self.store(
                FILTER_SET,
                &[("entityFilterSetId", "HOLD_ORG"), ("organizationScope", "Member")],
            );
            for entity in ["Order", "Asset"] {
                self.filter("HOLD_ORG", entity, &[]);
            }
            self.filter(
                "HOLD_ORG",
                "Term",
                &[("emptyMeans", "shared"), ("emptyPermissionId", "HOLD_TERMS")],
            );
            self.filter("HOLD_ORG", "Lead", &[("emptyMeans", "intake")]);
            self.bind("HOLD_ORG");
        });
        self.organizations(&["ORG1", "ORG2"]);
        body(self);
        clear_context_stack();
        session::reset_session();
    }

    fn unfiltered(&self, body: impl FnOnce()) {
        let _guard = self.context.disable_authz();
        body();
    }

    fn store(&self, entity: &str, fields: &[(&str, &str)]) {
        create(&self.facade, entity, fields);
    }

    /// A filter of `set` on an entity of the test: by its owner, unless `fields` has another map.
    fn filter(&self, set: &str, entity: &str, fields: &[(&str, &str)]) {
        let id = format!("{set}_{entity}");
        let name = format!("test.hold.{entity}");
        let mut all = vec![
            ("entityFilterId", id.as_str()),
            ("entityFilterSetId", set),
            ("entityName", name.as_str()),
        ];
        if !fields.iter().any(|(name, _)| *name == "filterMap") {
            all.push(("filterMap", "({ ownerPartyId: filterOrgIds })"));
        }
        all.extend(fields);
        self.store(FILTER, &all);
    }

    fn bind(&self, set: &str) {
        self.store(
            "moqui.security.ArtifactAuthzFilter",
            &[("artifactAuthzId", "TEST_HOLD_AUTHZ"), ("entityFilterSetId", set)],
        );
    }

    fn unbind(&self, set: &str) {
        let mut binding = self.facade.make_value("moqui.security.ArtifactAuthzFilter").unwrap();
        binding.set("artifactAuthzId", Value::string("TEST_HOLD_AUTHZ"));
        binding.set("entityFilterSetId", Value::string(set));
        binding.delete(&self.facade).unwrap();
    }

    fn organizations(&self, ids: &[&str]) {
        let ids = ids.iter().map(|id| Value::string(*id)).collect();
        self.context
            .user_context()
            .insert("filterOrgIds".to_string(), Value::List(ids));
    }

    /// Orders and assets of the user's organization (`1`) and of another (`9`), with two parts to each order and a note
    /// on each first part.
    fn orders(&self) {
        self.unfiltered(|| {
            for (id, owner) in [("1", "ORG1"), ("9", "ORG9")] {
                self.store("test.hold.Order", &[("orderId", id), ("ownerPartyId", owner)]);
                self.store("test.hold.Asset", &[("assetId", id), ("ownerPartyId", owner)]);
                for part in ["01", "02"] {
                    self.store(
                        "test.hold.OrderPart",
                        &[("orderId", id), ("partSeqId", part), ("quantity", "5")],
                    );
                }
                self.store(
                    "test.hold.PartNote",
                    &[("noteId", id), ("orderId", id), ("partSeqId", "01")],
                );
            }
        });
    }

    /// The values of `field` in the rows of `entity` the user finds, in order.
    fn found(&self, entity: &str, field: &str) -> Vec<String> {
        let rows = self
            .facade
            .find(&format!("test.hold.{entity}"))
            .unwrap()
            .order_by(field, false)
            .list()
            .unwrap();
        rows.values().iter().map(|row| super::super::text(row, field)).collect()
    }

    fn write(&self, entity: &str, fields: &[(&str, &str)]) -> Write<'_> {
        let mut value = self.facade.make_value(&format!("test.hold.{entity}")).unwrap();
        for (field, text) in fields {
            value.set(*field, Value::string(*text));
        }
        Write { world: self, value }
    }
}

struct Write<'w> {
    world: &'w World,
    value: moqui_entity::entity::EntityValue,
}

type Written = Result<(), moqui_lib::error::Error>;

impl Write<'_> {
    fn create(&mut self) -> Written {
        self.value.create(&self.world.facade)
    }

    fn update(&mut self) -> Written {
        self.value.update(&self.world.facade)
    }

    fn delete(&mut self) -> Written {
        self.value.delete(&self.world.facade)
    }
}

/// The write is one the user is not authorized for.
fn unauthorized(written: Written) {
    let err = crate::context::Error::from(written.expect_err("outside the filters"));
    assert_eq!(err.kind(), ErrorKind::Unauthorized, "{err}");
}

/// The stored row is one that is not there for the user.
fn absent(written: Written) {
    let err = written.expect_err("no such row for the user").to_string();
    assert!(err.contains("a value that does not exist"), "{err}");
}

/// The parts of an order, and the notes on them, are found by those who find the order, by any find.
#[test]
fn a_part_is_found_as_its_order_is() {
    World::new().run(|world| {
        world.orders();
        assert_eq!(world.found("Order", "orderId"), ["1"]);
        assert_eq!(world.found("OrderPart", "partSeqId"), ["01", "02"]);
        assert_eq!(world.found("PartNote", "noteId"), ["1"]);
        let parts = || world.facade.find("test.hold.OrderPart").unwrap();
        assert_eq!(parts().count().unwrap(), 2);
        let one = |order: &str| {
            parts()
                .eq("orderId", Value::string(order))
                .eq("partSeqId", Value::string("01"))
                .one()
                .unwrap()
        };
        assert!(one("1").is_some() && one("9").is_none());
        world.organizations(&["ORG9"]);
        assert!(one("1").is_none() && one("9").is_some());
        assert_eq!(world.found("PartNote", "noteId"), ["9"]);
        world.organizations(&[]);
        assert_eq!(parts().count().unwrap(), 0);
        world.unfiltered(|| assert_eq!(parts().count().unwrap(), 4));
    });
}

/// Where one of several records is enough, a row is found by those who find any of them.
#[test]
fn a_reservation_is_found_by_its_order_or_its_asset() {
    World::new().run(|world| {
        world.orders();
        world.unfiltered(|| {
            for (id, fields) in [
                ("both", &[("orderId", "1"), ("assetId", "1")][..]),
                ("order", &[("orderId", "1"), ("assetId", "9")]),
                ("asset", &[("assetId", "1")]),
                ("other", &[("orderId", "9"), ("assetId", "9")]),
                ("neither", &[]),
            ] {
                let mut all = vec![("reservationId", id)];
                all.extend(fields);
                world.store("test.hold.Reservation", &all);
            }
        });
        assert_eq!(world.found("Reservation", "reservationId"), ["asset", "both", "order"]);
        let mine = world.facade.find("test.hold.Reservation").unwrap();
        assert_eq!(mine.count().unwrap(), 3);
        world
            .write(
                "Reservation",
                &[("reservationId", "new"), ("orderId", "9"), ("assetId", "1")],
            )
            .create()
            .unwrap();
        unauthorized(
            world
                .write("Reservation", &[("reservationId", "none"), ("assetId", "9")])
                .create(),
        );
    });
}

/// A part is written by those who find its order: a stored one of another order is not there, a new one or one moved to it
/// is not authorized.
#[test]
fn a_part_is_written_as_its_order_is_found() {
    World::new().run(|world| {
        world.orders();
        let part = |order, seq| {
            world.write(
                "OrderPart",
                &[("orderId", order), ("partSeqId", seq), ("quantity", "7")],
            )
        };
        part("1", "03").create().unwrap();
        part("1", "03").update().unwrap();
        part("1", "03").delete().unwrap();
        unauthorized(part("9", "03").create());
        absent(part("9", "01").update());
        absent(part("9", "01").delete());
        let note = |order| {
            let fields = &[("noteId", "1"), ("orderId", order), ("partSeqId", "02")];
            world.write("PartNote", fields)
        };
        note("1").update().unwrap();
        unauthorized(note("9").update());
        assert_eq!(world.found("PartNote", "noteId"), ["1"]);
    });
}

/// An order and its parts are written in one transaction, with the parts held as the order is at that moment.
#[test]
fn a_part_of_an_order_of_the_same_transaction_is_written() {
    World::new().run(|world| {
        // written at once, and held in memory until the commit
        for (attribute, order) in [
            (TransactionAttribute::UseOrBegin, "N1"),
            (TransactionAttribute::Cache, "N2"),
        ] {
            let owned_by = |owner| world.write("Order", &[("orderId", order), ("ownerPartyId", owner)]);
            let part = |seq| world.write("OrderPart", &[("orderId", order), ("partSeqId", seq)]);
            let transactions = world.facade.default_transactions().unwrap();
            transactions
                .run(attribute, None, || {
                    owned_by("ORG1").create()?;
                    for seq in ["01", "02", "03"] {
                        part(seq).create()?;
                    }
                    assert_eq!(world.found("OrderPart", "partSeqId"), ["01", "02", "03"]);
                    world.unfiltered(|| owned_by("ORG9").update().unwrap());
                    unauthorized(part("04").create());
                    assert!(world.found("OrderPart", "partSeqId").is_empty());
                    Ok(())
                })
                .unwrap();
        }
    });
}

/// A view holds each member by its own marks: a required one with the row, one the view may not have where it is joined,
/// so the main row stays.
#[test]
fn a_member_of_a_view_is_held_as_its_parent_is() {
    World::new().run(|world| {
        world.orders();
        world.unfiltered(|| {
            // an asset of the user's, reserved for an order of the other organization
            for (id, order) in [("r1", "9"), ("r2", "1")] {
                let asset = if id == "r1" { "1" } else { "2" };
                world.store(
                    "test.hold.Reservation",
                    &[("reservationId", id), ("orderId", order), ("assetId", asset)],
                );
            }
            world.store("test.hold.Asset", &[("assetId", "2"), ("ownerPartyId", "ORG2")]);
        });
        assert_eq!(world.found("PartAndOrder", "partSeqId"), ["01", "02"]);
        assert_eq!(world.found("PartAndNote", "noteId"), ["1"]);
        let rows = world
            .facade
            .find("test.hold.AssetReserved")
            .unwrap()
            .order_by("assetId", false)
            .list()
            .unwrap();
        let found: Vec<(String, String)> = rows
            .values()
            .iter()
            .map(|row| (super::super::text(row, "assetId"), super::super::text(row, "quantity")))
            .collect();
        let row = |asset: &str, quantity: &str| (asset.to_string(), quantity.to_string());
        assert_eq!(found, [row("1", ""), row("2", "5"), row("2", "5")]);
    });
}

/// A record with no owner is found by all where its filter says it is shared, and written by the holder of the permission
/// the filter names. One that says it is taken in is created by all and found by nobody the filters hold.
#[test]
fn a_record_with_no_owner_is_shared_or_taken_in_as_its_filter_says() {
    World::new().run(|world| {
        world.unfiltered(|| {
            world.store("test.hold.Term", &[("termId", "all")]);
            world.store("test.hold.Term", &[("termId", "other"), ("ownerPartyId", "ORG9")]);
            for (id, term) in [("u1", "all"), ("u9", "other")] {
                world.store("test.hold.TermUse", &[("useId", id), ("termId", term)]);
            }
            world.store("test.hold.TermUse", &[("useId", "u0")]);
        });
        let term = |id| world.write("Term", &[("termId", id), ("description", "Net 30")]);
        assert_eq!(world.found("Term", "termId"), ["all"]);
        assert_eq!(world.found("TermUse", "useId"), ["u0", "u1"]);
        absent(term("all").update());
        unauthorized(term("new").create());
        world
            .write("Term", &[("termId", "own"), ("ownerPartyId", "ORG1")])
            .create()
            .unwrap();

        world.write("Lead", &[("leadId", "L1")]).create().unwrap();
        assert!(world.found("Lead", "leadId").is_empty());
        absent(
            world
                .write("Lead", &[("leadId", "L1"), ("ownerPartyId", "ORG1")])
                .update(),
        );

        world.unfiltered(|| {
            let from = basic_convert(&Value::I64(1_000), "Timestamp").value;
            for (entity, field, id) in [
                ("moqui.security.UserGroupMember", "userId", "hold-user"),
                ("moqui.security.UserGroupPermission", "userPermissionId", "HOLD_TERMS"),
            ] {
                let mut row = world.facade.make_value(entity).unwrap();
                row.set("userGroupId", Value::string("TERM_KEEPERS"));
                row.set(field, Value::string(id));
                row.set("fromDate", from.clone());
                row.create(&world.facade).unwrap();
            }
        });
        term("all").update().unwrap();
        term("new").create().unwrap();
        assert_eq!(world.found("Term", "termId"), ["all", "new", "own"]);
    });
}

/// A set has the filters of the one it includes, but on the entities it has filters of its own on, unless those are of some
/// records only; one with no map leaves the entity without a rule, and its parts too.
#[test]
fn a_set_has_the_filters_of_the_one_it_includes() {
    World::new().run(|world| {
        world.orders();
        world.unfiltered(|| {
            world.store(
                FILTER_SET,
                &[("entityFilterSetId", "HOLD_APP"), ("includeFilterSetId", "HOLD_ORG")],
            );
            world.filter("HOLD_APP", "Asset", &[("filterMap", "({ assetId: '9' })")]);
            world.unbind("HOLD_ORG");
            world.bind("HOLD_APP");
        });
        assert_eq!(world.found("Order", "orderId"), ["1"]);
        assert_eq!(world.found("OrderPart", "partSeqId"), ["01", "02"]);
        assert_eq!(world.found("Asset", "assetId"), ["9"]);

        // a filter of some records only counts beside the included set's
        world.unfiltered(|| {
            world.store("test.hold.Term", &[("termId", "1"), ("ownerPartyId", "ORG1")]);
            world.store("test.hold.Term", &[("termId", "2"), ("ownerPartyId", "ORG1")]);
            world.store("test.hold.Term", &[("termId", "3"), ("ownerPartyId", "ORG9")]);
            let some = [("filterMap", "({ termId: ['1', '3'] })"), ("someRecordsOnly", "Y")];
            world.filter("HOLD_APP", "Term", &some);
        });
        assert_eq!(world.found("Term", "termId"), ["1"]);

        world.unfiltered(|| world.filter("HOLD_APP", "Order", &[("filterMap", "")]));
        assert_eq!(world.found("Order", "orderId"), ["1", "9"]);
        assert_eq!(world.found("OrderPart", "partSeqId").len(), 4);
        assert_eq!(world.found("Asset", "assetId"), ["9"]);
    });
}

/// An authorization that names a set there is not finds nothing, as one that includes such a set: its records are not shown
/// as if that filter were not there.
#[test]
fn a_find_whose_filter_set_does_not_exist_has_no_rows() {
    World::new().run(|world| {
        world.orders();
        assert_eq!(world.found("Order", "orderId"), ["1"]);
        let mut set = world.facade.make_value(FILTER_SET).unwrap();
        set.set("entityFilterSetId", Value::string("HOLD_GONE"));
        world.unfiltered(|| world.bind("HOLD_GONE"));
        assert!(world.found("Order", "orderId").is_empty());
        world.unfiltered(|| set.create(&world.facade).unwrap());
        assert_eq!(world.found("Order", "orderId"), ["1"]);
    });
}

/// A map that lists records from the database has those there are when it is asked, in a transaction that adds one and for
/// a user whose organizations change in it.
#[test]
fn a_map_that_lists_records_follows_what_it_reads() {
    World::new().run(|world| {
        world.orders();
        world.unfiltered(|| {
            let map = "({ orderId: Array.from(ec.entity.find('test.hold.Order').condition('ownerPartyId', 'in', \
                       filterOrgIds).disableAuthz().list()).map(row => row.orderId) })";
            world.filter("HOLD_ORG", "Plan", &[("filterMap", map)]);
            for id in ["1", "2", "9"] {
                world.store("test.hold.Plan", &[("planId", id), ("orderId", id)]);
            }
        });
        assert!(world.facade.begin("test.hold.Order", None).unwrap());
        assert_eq!(world.found("Plan", "planId"), ["1"]);
        assert_eq!(world.found("Plan", "planId"), ["1"]);
        world
            .write("Order", &[("orderId", "2"), ("ownerPartyId", "ORG2")])
            .create()
            .unwrap();
        assert_eq!(world.found("Plan", "planId"), ["1", "2"]);
        world.organizations(&["ORG9"]);
        assert_eq!(world.found("Plan", "planId"), ["9"]);
        world.facade.commit("test.hold.Order").unwrap();
    });
}

/// A filter map may hold the rows by the records that name them, here a lead by the plan of the same id, with the leads the
/// user owns beside those.
#[test]
fn a_row_is_found_by_a_record_that_names_it() {
    World::new().run(|world| {
        world.unfiltered(|| {
            world.unbind("HOLD_ORG");
            world.store(FILTER_SET, &[("entityFilterSetId", "HOLD_PLAN")]);
            world.filter(
                "HOLD_PLAN",
                "Lead",
                &[(
                    "filterMap",
                    r#"({ _join: "or", _list: [{ ownerPartyId: "ORG1" },
                        { _exists: "test.hold.Plan", _on: { leadId: "planId" }, _where: { orderId: ["1", "2"] } }] })"#,
                )],
            );
            world.bind("HOLD_PLAN");
            for (id, owner) in [("L1", "ORG1"), ("L2", "ORG9"), ("L3", "ORG9"), ("L4", "ORG9")] {
                world.store("test.hold.Lead", &[("leadId", id), ("ownerPartyId", owner)]);
            }
            for (id, order) in [("L2", "2"), ("L3", "9")] {
                world.store("test.hold.Plan", &[("planId", id), ("orderId", order)]);
            }
        });
        assert_eq!(world.found("Lead", "leadId"), ["L1", "L2"]);
        world
            .write("Lead", &[("leadId", "L2"), ("ownerPartyId", "ORG8")])
            .update()
            .unwrap();
        // the plan makes the lead one the user finds, and its end one they do not
        world.unfiltered(|| world.store("test.hold.Plan", &[("planId", "L4"), ("orderId", "1")]));
        assert_eq!(world.found("Lead", "leadId"), ["L1", "L2", "L4"]);
    });
}

/// With `_not` a map holds the rows no such record names, one with nothing to be named by among them.
#[test]
fn a_row_is_found_when_no_record_names_it() {
    World::new().run(|world| {
        world.unfiltered(|| {
            world.unbind("HOLD_ORG");
            world.store(FILTER_SET, &[("entityFilterSetId", "HOLD_UNPLANNED")]);
            let map = r#"({ _exists: "test.hold.Plan", _not: true, _on: { ownerPartyId: "planId" }, _where: { orderId: "1" } })"#;
            world.filter("HOLD_UNPLANNED", "Lead", &[("filterMap", map)]);
            world.bind("HOLD_UNPLANNED");
            for (id, order) in [("P1", "1"), ("P2", "2")] {
                world.store("test.hold.Plan", &[("planId", id), ("orderId", order)]);
            }
            for (id, owner) in [("L1", "P1"), ("L2", "P2"), ("L3", "P3")] {
                world.store("test.hold.Lead", &[("leadId", id), ("ownerPartyId", owner)]);
            }
            world.store("test.hold.Lead", &[("leadId", "L4")]);
        });
        assert_eq!(world.found("Lead", "leadId"), ["L2", "L3", "L4"]);
        world
            .write("Lead", &[("leadId", "L5"), ("ownerPartyId", "P3")])
            .create()
            .unwrap();
        assert_eq!(world.found("Lead", "leadId"), ["L2", "L3", "L4", "L5"]);
    });
}

/// A record may name the row by several fields, all of which count, and the map may call its entity by its short name: a
/// record the transaction adds counts at once.
#[test]
fn a_record_names_a_row_by_all_the_fields_given() {
    World::new().run(|world| {
        world.unfiltered(|| {
            world.unbind("HOLD_ORG");
            world.store(FILTER_SET, &[("entityFilterSetId", "HOLD_NOTED")]);
            let map = r#"({ _exists: "PartNote", _on: { orderId: "orderId", partSeqId: "partSeqId" }, _where: {} })"#;
            world.filter("HOLD_NOTED", "OrderPart", &[("filterMap", map)]);
            world.bind("HOLD_NOTED");
            for (order, part) in [("1", "01"), ("1", "02"), ("9", "02")] {
                world.store("test.hold.OrderPart", &[("orderId", order), ("partSeqId", part)]);
            }
            world.store(
                "test.hold.PartNote",
                &[("noteId", "n1"), ("orderId", "1"), ("partSeqId", "01")],
            );
        });
        assert_eq!(world.found("OrderPart", "partSeqId"), ["01"]);

        assert!(world.facade.begin("test.hold.OrderPart", None).unwrap());
        assert_eq!(world.found("OrderPart", "partSeqId"), ["01"]);
        world.unfiltered(|| {
            world.store(
                "test.hold.PartNote",
                &[("noteId", "n2"), ("orderId", "1"), ("partSeqId", "02")],
            );
        });
        assert_eq!(world.found("OrderPart", "partSeqId"), ["01", "02"]);
        world
            .write("OrderPart", &[("orderId", "1"), ("partSeqId", "02"), ("quantity", "7")])
            .update()
            .unwrap();
        world.facade.commit("test.hold.OrderPart").unwrap();
    });
}
