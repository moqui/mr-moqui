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
//! The lists of open pages are told of rows by the entity filter of their user, as it is when they are told (Entity Watch).

use std::path::PathBuf;

use moqui_lib::object::Value;

use super::super::super::session;
use super::{create, product_facade, seed, temp_dir, VIEW};
use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;
use crate::script::clear_context_stack;
use crate::transaction::TransactionAttribute;
use crate::watch::{read, Credential, Live, Part, TabKey};

const USER: &str = "list-user";
const PRODUCT: &str = "test.product.Product";
const PLAN: &str = "test.product.ProductPlan";
const BOOKS: &str = "test.product.ProductBooks";
const MEMBER: &str = "moqui.security.UserGroupMember";

/// A server with the entities and filters of these tests, and a user signed in on this thread.
struct World<'a> {
    context: &'a ExecutionContext,
    facade: &'a EntityFacade,
}

/// What the tab was told since it was asked last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    Nothing,
    /// Its page may have changed.
    Changed,
    /// It is to read its page again, and nothing else.
    Lapsed,
}

fn with_world(label: &str, body: impl FnOnce(&World<'_>)) {
    session::reset_session();
    clear_context_stack();
    let runtime = temp_dir(label);
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let factory = {
        let _lock = crate::user::session::cookie_property_lock();
        ExecutionContextFactory::boot_with_framework(runtime.path(), &framework).expect("boot")
    };
    let (facade, _model_dir) = product_facade();
    factory.set_entity(facade.clone());
    let context = factory.new_context();
    let _entered = context.enter();
    session::set_user(USER, USER);
    let world = World {
        context: &context,
        facade: &facade,
    };
    world.unfiltered(|| seed(&facade));
    body(&world);
    context.user_context().clear();
    clear_context_stack();
    session::reset_session();
}

impl World<'_> {
    /// Run `body` as the server's own work, past the filters.
    fn unfiltered<T>(&self, body: impl FnOnce() -> T) -> T {
        let _guard = self.context.disable_authz();
        body()
    }

    /// The organizations whose products the user finds.
    fn set_organizations(&self, orgs: &[&str]) {
        let orgs = Value::List(orgs.iter().map(|org| Value::string(*org)).collect());
        self.context.user_context().insert("filterOrgIds".to_string(), orgs);
    }

    /// The tab of the user shows a page that is made by `body`.
    fn page(&self, body: impl FnOnce()) {
        let reader = read::start_page(self.facade).unwrap();
        body();
        let key = TabKey {
            user: USER.into(),
            tab: "tab1".into(),
        };
        let part = Part {
            key: key.clone(),
            credential: Credential::Session("s1".into()),
            scope: "page".into(),
            load: 1,
        };
        let watches = self.facade.watches();
        assert!(watches.register(part, reader.finish()));
        let live = Live {
            visible: true,
            editing: false,
            scopes: vec![("page".into(), 1)],
            up_to: 1,
            heard: None,
        };
        watches.show(key, Credential::Session("s1".into()), 1, live);
    }

    /// How many products the user finds, by the view that the filters are for; none when they may not.
    fn list(&self) -> Option<usize> {
        self.facade.find(VIEW).unwrap().list().map(|list| list.len()).ok()
    }

    fn told(&self) -> Told {
        let watches = self.facade.watches();
        // as the server does, on a thread with no context
        std::thread::scope(|scope| scope.spawn(|| watches.answer_asks(self.facade)).join().unwrap());
        let mut news = watches.take_news();
        if news.is_empty() {
            // a page is told to be read again at some moment of a minute
            news = watches.take_news_after(60_001);
        }
        let Some(scope) = news.first().and_then(|news| news.scopes.first()) else {
            return Told::Nothing;
        };
        assert!(news.len() == 1 && scope.lapsed != scope.changed, "{news:?}");
        if scope.lapsed {
            Told::Lapsed
        } else {
            Told::Changed
        }
    }

    fn make(&self, name: &str, fields: &[(&str, &str)]) -> Told {
        self.unfiltered(|| create(self.facade, name, fields));
        self.told()
    }

    fn make_product(&self, id: &str, owner: &str) -> Told {
        self.make(PRODUCT, &[("productId", id), ("ownerPartyId", owner)])
    }

    fn change(&self, name: &str, (key, id): (&str, &str), field: &str, value: &str) -> Told {
        self.unfiltered(|| {
            let row = self
                .facade
                .find(name)
                .unwrap()
                .eq(key, Value::string(id))
                .one()
                .unwrap();
            let mut row = row.unwrap();
            row.set(field, Value::string(value));
            row.update(self.facade).unwrap();
        });
        self.told()
    }

    fn delete(&self, name: &str, key: &str, id: &str) -> Told {
        self.unfiltered(|| {
            let row = self
                .facade
                .find(name)
                .unwrap()
                .eq(key, Value::string(id))
                .one()
                .unwrap();
            row.unwrap().delete(self.facade).unwrap();
        });
        self.told()
    }
}

/// The user hears of a row that comes into their list when they may see it, of one they may not see nothing, and once their
/// right to the list was taken away that the page is to be read again.
#[test]
fn a_page_hears_of_a_row_in_its_list_by_the_filter_of_its_user() {
    with_world("filter-list", |world| {
        let watches = world.facade.watches();
        world.unfiltered(|| {
            let of_books = [
                ("artifactGroupId", "TEST_ORG"),
                ("artifactName", BOOKS),
                ("artifactTypeEnumId", "AT_ENTITY"),
                ("nameIsPattern", "N"),
            ];
            create(world.facade, "moqui.security.ArtifactGroupMember", &of_books);
            let mut member = world.facade.make_value(MEMBER).unwrap();
            member.set("userGroupMemberId", Value::string("TEST_MEMBER"));
            member.set("userGroupId", Value::string("TEST_STAFF"));
            member.set("userId", Value::string(USER));
            member.set("fromDate", Value::Timestamp("2020-01-01T00:00:00Z".parse().unwrap()));
            member.create(world.facade).unwrap();
        });
        let authz = ("artifactAuthzId", "TEST_ORG_AUTHZ");
        world.change("moqui.security.ArtifactAuthz", authz, "userGroupId", "TEST_STAFF");
        world.set_organizations(&["ORG1", "ORG2"]);

        world.page(|| assert_eq!(world.list(), Some(0)));
        assert_eq!(watches.stats().lists, 1);
        let hidden = world.make_product("P1", "ORG9");
        assert_eq!(hidden, Told::Nothing, "of an organization that is not theirs");
        assert_eq!(world.make_product("P2", "ORG1"), Told::Changed);
        // where the filter goes by the owner of another record, the database says whether they may see the row
        world.page(|| assert!(world.facade.find(BOOKS).unwrap().list().unwrap().is_empty()));
        for (id, told) in [("P1", Told::Nothing), ("P2", Told::Changed)] {
            let book = [("productId", id), ("organizationPartyId", "ORG1")];
            assert_eq!(world.make("test.product.ProductBook", &book), told, "{id}");
        }
        let counts = watches.stats().of_lists;
        assert_eq!((counts.asked, counts.found), (2, 1));

        world.page(|| assert_eq!(world.list(), Some(1)));
        // the filter as it is when the page is made
        world.set_organizations(&["ORG9"]);
        world.page(|| assert_eq!(world.list(), Some(1)));
        assert_eq!(world.make_product("P3", "ORG1"), Told::Nothing);
        assert_eq!(world.make_product("P4", "ORG9"), Told::Changed);

        // what the page reads with authorization disabled is not the user's to hear of
        world.page(|| assert_eq!(world.unfiltered(|| world.list()), Some(4)));
        assert_eq!(watches.stats().lists, 0);
        assert_eq!(world.make_product("P5", "ORG9"), Told::Nothing);

        world.page(|| assert_eq!(world.list(), Some(3)));
        world.unfiltered(|| {
            let member = world.facade.find(MEMBER).unwrap();
            let member = member
                .eq("userGroupMemberId", Value::string("TEST_MEMBER"))
                .one()
                .unwrap();
            member.unwrap().delete(world.facade).unwrap();
            create(world.facade, PRODUCT, &[("productId", "P6"), ("ownerPartyId", "ORG9")]);
        });
        assert_eq!(world.told(), Told::Lapsed, "they are of the group no more");
        assert_eq!(world.make_product("P7", "ORG9"), Told::Nothing);
        // the page read again is refused the list, and goes on without it
        world.page(|| assert_eq!(world.list(), None));
        assert_eq!(watches.stats().lists, 0);
        assert_eq!(world.make_product("P8", "ORG9"), Told::Nothing);
    });
}

/// The map of a filter finds which organizations its user works for: the page goes by those as by any other right.
#[test]
fn a_right_that_a_filter_map_reads_ends_the_page_when_it_changes() {
    with_world("filter-map", |world| {
        let watches = world.facade.watches();
        let map = "({ownerPartyId: Array.from(ec.entity.find('test.product.ProductPlan').condition('planName', ec.user.userId)\
             .useCache(false).selectField('ownerPartyId').disableAuthz().list(), (row) => row.ownerPartyId)})";
        world.change(
            "moqui.security.EntityFilter",
            ("entityFilterId", "TEST_USER_ORG_A"),
            "filterMap",
            map,
        );
        let plan = |id: &str, owner: &str, user: &str| {
            world.make(PLAN, &[("planId", id), ("ownerPartyId", owner), ("planName", user)])
        };
        plan("M1", "ORG1", USER);
        plan("M2", "ORG2", USER);
        let tx = world.facade.transactions_for(PRODUCT).unwrap();
        // two finds of one transaction, as the lists of a page are: the second has the map that is kept from the first
        let page = |found: usize| {
            world.page(|| {
                let read = tx.run(TransactionAttribute::ForceNew, None, || {
                    assert_eq!(world.list(), Some(found));
                    let one = world
                        .facade
                        .find(VIEW)
                        .unwrap()
                        .eq("productId", Value::string("P0"))
                        .list();
                    assert!(one.unwrap().is_empty());
                    Ok(())
                });
                read.unwrap();
            });
            assert_eq!(watches.stats().lists, 3, "two lists and what their filter was made of");
        };
        page(0);
        assert_eq!(world.make_product("P1", "ORG9"), Told::Nothing);
        assert_eq!(plan("M3", "ORG9", "someone-else"), Told::Nothing);
        let asked = || watches.stats().of_lists.asked;
        assert_eq!(asked(), 0, "the values say that both concern nobody here");
        assert_eq!(world.make_product("P2", "ORG1"), Told::Changed);

        page(1);
        assert_eq!(world.delete(PLAN, "planId", "M1"), Told::Lapsed);
        assert_eq!(
            world.make_product("P3", "ORG1"),
            Told::Nothing,
            "their right to it is gone"
        );
        page(0);
        // one more is another filter too; a tab is told so once a minute
        let ended = watches.stats().of_lists.ended;
        assert_eq!(plan("M4", "ORG9", USER), Told::Nothing);
        assert_eq!(world.make_product("P4", "ORG2"), Told::Nothing);
        assert_eq!(watches.stats().of_lists.ended, ended);
    });
}

/// A filter that writes now by hand, as the filters of who works on what do: the time that the server gave its map goes on with
/// the clock, so a part that begins while the page is open counts, and one that ended does not.
#[test]
fn the_now_that_a_filter_map_asked_for_goes_on() {
    with_world("filter-now", |world| {
        let watches = world.facade.watches();
        let map = "(() => {
            const now = ec.user.nowTimestamp
            const open = {_join: 'or', _list: [{thruDate: null}, {thruDate: now, _comp: 'greater'}]}
            const begun = {_join: 'or', _list: [{fromDate: null}, {fromDate: now, _comp: 'less-equals'}]}
            const secret = Array.from(ec.entity.find('test.product.ProductPlan').condition('planName', 'secret')
                .conditionDate('fromDate', 'thruDate', ec.user.nowTimestamp).useCache(false).selectField('ownerPartyId')
                .disableAuthz().list(), (row) => row.ownerPartyId)
            const mine = {_exists: 'test.product.ProductPlan', _on: {ownerPartyId: 'ownerPartyId'},
                _where: {_list: [{planName: ec.user.userId}, begun, open]}}
            return secret.length ? {_list: [mine, {ownerPartyId: secret, _comp: 'not-in'}]} : mine
        })()";
        let filter = ("entityFilterId", "TEST_USER_ORG_A");
        world.change("moqui.security.EntityFilter", filter, "filterMap", map);
        let plan = |id: &str, owner: &str, user: &str| {
            world.unfiltered(|| {
                let mut row = world.facade.make_value(PLAN).unwrap();
                let pairs = [("planId", id), ("ownerPartyId", owner), ("planName", user)];
                for (name, value) in pairs {
                    row.set(name, Value::string(value));
                }
                row.set("fromDate", crate::user::now_value());
                row.create(world.facade).unwrap();
            });
        };
        let later = || std::thread::sleep(std::time::Duration::from_millis(3));
        world.page(|| assert_eq!(world.list(), Some(0)));
        assert_eq!(watches.stats().lists, 2, "a list and what its filter was made of");
        later();
        plan("M1", "ORG1", USER);
        assert_eq!(world.told(), Told::Nothing);
        assert_eq!(
            world.make_product("P1", "ORG1"),
            Told::Changed,
            "of a part that began since"
        );
        assert_eq!(world.make_product("P2", "ORG2"), Told::Nothing);

        // at another time it is the same filter, also for another part of the page
        later();
        world.page(|| {
            assert_eq!(world.list(), Some(1));
            later();
            assert_eq!(world.list(), Some(1));
        });
        assert_eq!(watches.stats().lists, 2);
        world.change(PLAN, ("planId", "M1"), "thruDate", "2020-01-01 00:00:00");
        assert_eq!(world.make_product("P3", "ORG1"), Told::Nothing, "it ended");

        // and what the map reads by it: the filter is another one from then on
        world.page(|| assert_eq!(world.list(), Some(0)));
        later();
        plan("M2", "ORG3", "secret");
        assert_eq!(world.make_product("P4", "ORG3"), Told::Nothing);
        // the database is asked for that find now when there is news that waits for it, and else some seconds later
        plan("M3", "ORG1", USER);
        assert_eq!(world.make_product("P5", "ORG1"), Told::Nothing);
        assert_eq!(world.told(), Told::Lapsed, "once the database was asked again");
    });
}

/// The organization someone works in changes after the page set up its filter and before it reads its list.
#[test]
fn rights_that_move_while_a_page_is_made_end_it() {
    with_world("filter-while", |world| {
        world.set_organizations(&["ORG1"]);
        let prefer = |org: &str| {
            world.unfiltered(|| {
                let _paused = read::pause();
                let mut row = world.facade.make_value("moqui.security.UserPreference").unwrap();
                row.set("userId", Value::string(USER));
                row.set("preferenceKey", Value::string("ACTIVE_ORGANIZATION"));
                row.set("preferenceValue", Value::string(org));
                row.create_or_update(world.facade).unwrap();
            });
        };
        world.page(|| {
            prefer("ORG2");
            assert_eq!(world.list(), Some(0));
        });
        world.unfiltered(|| create(world.facade, PRODUCT, &[("productId", "P1"), ("ownerPartyId", "ORG1")]));
        assert_eq!(world.told(), Told::Lapsed);
    });
}

/// A rule that runs after a write and writes the row again, in the same transaction, has the last word.
#[test]
fn a_rule_that_moves_the_row_on_is_what_the_page_hears_of() {
    with_world("filter-rule", |world| {
        world.facade.set_disable_entity_eca(false);
        let rules = r#"<eecas><eeca id="TestMoves" entity="test.product.Product" on-create="true"><actions><script>
            const row = ec.entity.find("test.product.Product").condition("productId", entityValue.productId).one();
            row.ownerPartyId = row.ownerPartyId === "ORG1" ? "ORG9" : "ORG1";
            row.update();
            </script></actions></eeca></eecas>"#;
        crate::entity::load_feed::add_eca_rules(world.facade, rules).unwrap();
        world.set_organizations(&["ORG1"]);
        let tx = world.facade.transactions_for(PRODUCT).unwrap();
        for (id, first, found, told) in [("P1", "ORG1", 0, Told::Nothing), ("P2", "ORG9", 1, Told::Changed)] {
            world.page(|| assert_eq!(world.list(), Some(0)));
            let made = tx.run(TransactionAttribute::ForceNew, None, || {
                world.unfiltered(|| create(world.facade, PRODUCT, &[("productId", id), ("ownerPartyId", first)]));
                Ok(())
            });
            made.unwrap();
            assert_eq!((world.list(), world.told()), (Some(found), told), "made of {first}");
        }
    });
}
