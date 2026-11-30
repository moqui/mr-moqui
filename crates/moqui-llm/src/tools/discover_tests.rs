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

//! `discover` (plans: assist agent security granularity, phase 4) on the in-memory database with service and REST path
//! authorization on: the statuses in their order, `needs` naming the artifact group that grants, `off` in a narrowed
//! session (an authorization and a tool), `agent` for what the policy refuses, `not_offered` for a defined service no
//! exposure offers, a REST operation with the tool that runs its service, and the summary within its cap.

use std::collections::BTreeSet;
use std::sync::Arc;

use moqui_lib::object::Value;

use super::*;
use crate::tools::catalog::{self, Catalog};
use crate::tools::{ClientCaps, ToolPolicy};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;

const USER: &str = "discover.tester";

struct Bed {
    ctx: ExecutionContext,
    facade: EntityFacade,
    _dir: DirGuard,
}

struct DirGuard(std::path::PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    value.create(facade).unwrap();
}

/// An artifact group of one member, allowed for `user_group`.
fn group(
    facade: &EntityFacade,
    id: &str,
    description: &str,
    (kind, name, pattern): (&str, &str, bool),
    user_group: &str,
) {
    row(
        facade,
        "moqui.security.ArtifactGroup",
        &[("artifactGroupId", id), ("description", description)],
    );
    row(
        facade,
        "moqui.security.ArtifactGroupMember",
        &[
            ("artifactGroupId", id),
            ("artifactName", name),
            ("artifactTypeEnumId", kind),
            ("nameIsPattern", if pattern { "Y" } else { "N" }),
            ("inheritAuthz", "Y"),
        ],
    );
    row(
        facade,
        "moqui.security.ArtifactAuthz",
        &[
            ("artifactAuthzId", &format!("{id}_{user_group}")),
            ("userGroupId", user_group),
            ("artifactGroupId", id),
            ("authzTypeEnumId", "AUTHZT_ALLOW"),
            ("authzActionEnumId", "AUTHZA_ALL"),
        ],
    );
}

/// The user, in `DISC_USERS`; the groups: reading enumerations for `DISC_USERS`, their parents only for
/// `DISC_KEEPERS` (an entity-auto service checks its entity, whose authorization is off here), the REST paths
/// `/disc/enums` for `DISC_USERS` and `/disc/secret` for `DISC_KEEPERS`; the exposures of five enumeration tools; the
/// REST file of `/disc`.
fn bed(name: &str) -> Bed {
    let conf = r#"<moqui-conf><artifact-execution-facade>
            <artifact-execution type="AT_SERVICE" authz-enabled="true"/>
            <artifact-execution type="AT_REST_PATH" authz-enabled="true"/>
        </artifact-execution-facade></moqui-conf>"#;
    let ctx = ExecutionContextFactory::test_context_in(
        conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    ctx.factory().set_entity(facade.clone());
    let dir = std::env::temp_dir().join(format!("moqui-discover-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let rest = dir.join("disc.rest.xml");
    std::fs::write(
        &rest,
        r#"<resource name="disc"><resource name="enums" description="Enumerations">
                <method type="get"><service name="org.moqui.impl.BasicServices.find#Enumeration"/></method>
                <method type="post"><entity name="moqui.basic.Enumeration" operation="list"/></method>
                <id name="enumId"><method type="patch"><entity name="moqui.basic.Enumeration" operation="update"/></method></id>
            </resource>
            <resource name="parents" description="Enumeration trees">
                <method type="get"><service name="org.moqui.impl.BasicServices.find#EnumerationByParent"/></method>
            </resource>
            <resource name="secret" description="Kept">
                <method type="get"><entity name="moqui.basic.EnumerationType" operation="list"/></method>
            </resource></resource>"#,
    )
    .unwrap();
    moqui_core::service::install_rest(ctx.factory(), &[rest]);
    row(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", USER), ("username", USER)],
    );
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userId", Value::string(USER));
    member.set("userGroupId", Value::string("DISC_USERS"));
    member.set(
        "fromDate",
        moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
    );
    member.create(&facade).unwrap();
    group(
        &facade,
        "DISC_READ",
        "Enumeration reading",
        ("AT_SERVICE", "org.moqui.impl.BasicServices.find#Enumeration", false),
        "DISC_USERS",
    );
    group(
        &facade,
        "DISC_PARENTS",
        "Enumeration parents",
        ("AT_SERVICE", ".*#EnumerationByParent", true),
        "DISC_KEEPERS",
    );
    group(
        &facade,
        "DISC_API",
        "Discovery API",
        ("AT_REST_PATH", "/disc/enums", false),
        "DISC_USERS",
    );
    group(
        &facade,
        "DISC_TREES",
        "Tree API",
        ("AT_REST_PATH", "/disc/parents", false),
        "DISC_USERS",
    );
    group(
        &facade,
        "DISC_SECRET",
        "Secret API",
        ("AT_REST_PATH", "/disc/secret", false),
        "DISC_KEEPERS",
    );
    for (tool, service, title) in [
        (
            "enum_find",
            "org.moqui.impl.BasicServices.find#Enumeration",
            "Find enumerations of a type",
        ),
        ("enum_create", "create#moqui.basic.Enumeration", "Add an enumeration"),
        ("enum_update", "update#moqui.basic.Enumeration", "Change an enumeration"),
        ("enum_delete", "delete#moqui.basic.Enumeration", "Remove an enumeration"),
        (
            "enum_parents",
            "org.moqui.impl.BasicServices.find#EnumerationByParent",
            "Find the enumerations under a parent",
        ),
    ] {
        row(
            &facade,
            catalog::EXPOSURE,
            &[
                ("toolName", tool),
                ("serviceName", service),
                ("title", title),
                ("description", title),
                ("lockVersion", "1"),
            ],
        );
    }
    Bed {
        ctx,
        facade,
        _dir: DirGuard(dir),
    }
}

fn catalog_of(bed: &Bed) -> Catalog {
    Catalog::for_run(
        &bed.facade,
        &ClientCaps::for_surface(crate::prompt::Surface::Drawer),
        &ToolPolicy::default(),
        &[],
    )
}

/// The status word of each result line, in order.
fn statuses(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.strip_prefix('['))
        .filter_map(|line| line.split_once(']'))
        .map(|(status, _)| status.to_string())
        .collect()
}

fn line_of<'a>(text: &'a str, head: &str) -> &'a str {
    text.lines()
        .find(|line| line.contains(&format!("] {head}")))
        .unwrap_or_else(|| panic!("no line for {head} in:\n{text}"))
}

#[test]
fn services_sort_by_status_and_say_what_grants_or_why_not() {
    let bed = bed("services");
    let _entered = bed.ctx.enter();
    moqui_core::user::internal_login_user(USER).unwrap();
    let catalog = catalog_of(&bed);
    let text = services_text(&catalog, "enumeration status", 25);
    assert!(
        line_of(&text, "enum_find").starts_with("[ready] enum_find — Find enumerations of a type"),
        "{text}"
    );
    assert!(line_of(&text, "enum_create").starts_with("[approval]"), "{text}");
    let parents = line_of(&text, "enum_parents");
    assert!(
        parents.starts_with("[needs]") && parents.contains("needs \"Enumeration parents\" (via DISC_KEEPERS)"),
        "the group that would grant it: {text}"
    );
    let delete = line_of(&text, "enum_delete");
    assert!(
        delete.starts_with("[agent]") && delete.contains("this agent may not make destructive calls"),
        "{text}"
    );
    let not_offered = line_of(&text, "org.moqui.impl.BasicServices.find#StatusItem");
    assert!(
        not_offered.starts_with("[not_offered]"),
        "a defined service no exposure offers: {text}"
    );
    assert!(
        !text.contains("[not_offered] org.moqui.impl.BasicServices.find#Enumeration"),
        "an exposed service is not also not offered: {text}"
    );
    // the order of the statuses, and the key of those shown
    let order: Vec<String> = statuses(&text);
    let ranks: Vec<usize> = order
        .iter()
        .map(|word| {
            ["ready", "approval", "off", "agent", "needs", "not_offered"]
                .iter()
                .position(|known| known == word)
                .unwrap()
        })
        .collect();
    let mut sorted = ranks.clone();
    sorted.sort_unstable();
    assert_eq!(ranks, sorted, "{text}");
    assert!(
        text.contains("Key: approval: a write; it waits for the user's OK"),
        "{text}"
    );
    assert!(text.contains("not_offered: no admin offers it to agents"), "{text}");
    assert!(!text.contains("off: the user"), "no off result, no key for it: {text}");
    // describe_tools says why with the same words
    let described = super::super::lazy::describe_text(&catalog, &bed.facade, &["enum_parents".to_string()]);
    assert!(
        described.contains("enum_parents: not available (needs): needs \"Enumeration parents\" (via DISC_KEEPERS)."),
        "{described}"
    );
    moqui_core::user::logout().unwrap();
}

/// In a narrowed session a service whose authorization the user turned off is `off`, naming it, as is a tool turned
/// off by name; lifting the narrowing makes them usable again. `find_tools` closes with how many it left out.
#[test]
fn what_the_user_turned_off_is_off_and_named() {
    let bed = bed("off");
    let _entered = bed.ctx.enter();
    moqui_core::user::internal_login_user(USER).unwrap();
    let catalog = catalog_of(&bed);
    let narrowing = withhold::Withheld {
        artifact_groups: BTreeSet::from(["DISC_READ".to_string()]),
        tools: BTreeSet::from(["enum_create".to_string()]),
        ..withhold::Withheld::default()
    };
    {
        let _narrowed = withhold::scoped_withheld(Some(Arc::new(narrowing)));
        let text = services_text(&catalog, "enumeration", 25);
        let find = line_of(&text, "enum_find");
        assert!(
            find.starts_with("[off]")
                && find.contains("the authorization \"Enumeration reading\" turned off in Assist settings"),
            "{text}"
        );
        assert!(
            line_of(&text, "enum_create")
                .contains("[off] enum_create — Add an enumeration; the tool enum_create turned off"),
            "{text}"
        );
        assert!(
            text.contains("off: the user turned it off for agents in Assist settings"),
            "{text}"
        );
        let found = super::super::lazy::find_text(&catalog, "enumeration");
        assert!(
            found.ends_with(
                "3 more matched but need a permission or are off: discover what=services text=\"enumeration\" says which."
            ),
            "find (off), parents (needs) and delete (agent); a tool turned off is the catalog's to leave out: {found}"
        );
    }
    let text = services_text(&catalog, "enumeration", 25);
    assert!(line_of(&text, "enum_find").starts_with("[ready]"), "{text}");
    assert!(line_of(&text, "enum_create").starts_with("[approval]"), "{text}");
    moqui_core::user::logout().unwrap();
}

/// A path refusal names the group that would grant it, or in a narrowed session what was turned off: the frame's own
/// groups first, else those of an artifact above it.
#[test]
fn a_refusal_names_the_group_that_grants_or_what_was_turned_off() {
    let bed = bed("refusal");
    let _entered = bed.ctx.enter();
    moqui_core::user::internal_login_user(USER).unwrap();
    let refusal = PathRefusal {
        artifact_type: "AT_REST_PATH".to_string(),
        name: "/disc/enums/{enumId}".to_string(),
        action: "update".to_string(),
    };
    let above = rest_above(&refusal.name);
    assert_eq!(
        above,
        [
            ("AT_REST_PATH".to_string(), "/disc/enums".to_string()),
            ("AT_REST_PATH".to_string(), "/disc".to_string())
        ]
    );
    assert_eq!(
        refused_access(&refusal, &above, || true),
        Access::Needs("\"Discovery API\" (via DISC_USERS)".to_string()),
        "no narrowing: what grants it, from the resource above"
    );
    let narrowing = withhold::Withheld {
        artifact_groups: BTreeSet::from(["DISC_API".to_string()]),
        ..withhold::Withheld::default()
    };
    let narrowed = withhold::scoped_withheld(Some(Arc::new(narrowing)));
    assert_eq!(
        refused_access(&refusal, &above, || true),
        Access::Off("the authorization \"Discovery API\"".to_string())
    );
    assert_eq!(
        refused_access(&refusal, &above, || false),
        Access::Needs("\"Discovery API\" (via DISC_USERS)".to_string()),
        "refused without the narrowing too"
    );
    drop(narrowed);
    moqui_core::user::logout().unwrap();
}

/// A REST operation whose service a catalog tool runs says so, with that tool's status; one the agent cannot run is
/// REST only, with whether the user may call it.
#[test]
fn rest_operations_name_the_tool_that_runs_them() {
    let bed = bed("rest");
    let _entered = bed.ctx.enter();
    moqui_core::user::internal_login_user(USER).unwrap();
    let catalog = catalog_of(&bed);
    let text = rest_text(&catalog, "", "", 25);
    let get = line_of(&text, "GET /rest/s1/disc/enums");
    assert!(
        get.starts_with("[ready]") && get.contains("Enumerations; the agent runs it as tool enum_find"),
        "{text}"
    );
    let patch = line_of(&text, "PATCH /rest/s1/disc/enums/{enumId}");
    assert!(
        patch.starts_with("[approval]") && patch.ends_with("; the agent runs it as tool enum_update"),
        "an entity write runs its entity-auto service: {text}"
    );
    let parents = line_of(&text, "GET /rest/s1/disc/parents");
    assert!(
        parents.starts_with("[needs]")
            && parents
                .contains("needs \"Enumeration parents\" (via DISC_KEEPERS); the agent runs it as tool enum_parents"),
        "the tool's status, whatever the REST path allows: {text}"
    );
    let post = line_of(&text, "POST /rest/s1/disc/enums");
    assert!(
        post.starts_with("[not_offered]") && post.ends_with("REST only: a client calls it, not the agent"),
        "{text}"
    );
    let secret = line_of(&text, "GET /rest/s1/disc/secret");
    assert!(
        secret.starts_with("[needs]") && secret.contains("needs \"Secret API\" (via DISC_KEEPERS); REST only"),
        "{text}"
    );
    let under = rest_text(&catalog, "", "/rest/s1/disc/secret", 25);
    assert_eq!(statuses(&under), ["needs"], "{under}");
    moqui_core::user::logout().unwrap();
}

#[test]
fn the_summary_says_what_is_on_and_off_within_its_cap() {
    let many = |prefix: &str, count: usize| (0..count).map(|n| format!("{prefix} {n} {}", "x".repeat(30))).collect();
    let parts = SummaryParts {
        apps: many("App", 60),
        tools: many("tool", 60),
        usable_services: 12,
        off: many("permission", 60),
        bundles: many("Bundle", 60),
    };
    let text = summary_text(&parts);
    assert!(text.chars().count() <= SUMMARY_CAP, "{}", text.chars().count());
    assert!(text.starts_with("Apps the user may open: App 0"), "{text}");
    assert!(
        text.contains("more.\nTools on: tool 0"),
        "a long list says how many more: {text}"
    );
    assert!(text.contains("Service tools usable: 12"), "{text}");
    assert!(text.contains("every write"), "{text}");
    assert!(text.contains("Turned off for agents in Assist settings"), "{text}");
    assert!(text.contains("The user's capabilities: Bundle 0"), "{text}");
    let none = summary_text(&SummaryParts {
        apps: vec!["System".to_string()],
        tools: vec!["discover".to_string(), "screen".to_string()],
        ..SummaryParts::default()
    });
    assert!(
        none.contains("Apps the user may open: System.\nTools on: discover, screen.")
            && none.contains("Nothing is turned off"),
        "{none}"
    );
}

#[test]
fn a_listing_sorts_by_status_then_rank_and_keeps_the_limit() {
    let found = |status, head: &str| Found {
        status,
        head: head.to_string(),
        title: String::new(),
        why: String::new(),
    };
    let text = listing(
        "Things",
        vec![
            found(Status::Needs, "a"),
            found(Status::Ready, "b"),
            found(Status::Off, "c"),
            found(Status::Ready, "d"),
            found(Status::NotOffered, "e"),
        ],
        4,
        "Next: use one.",
    );
    let heads: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with('['))
        .map(|line| line.rsplit(' ').next().unwrap())
        .collect();
    assert_eq!(heads, ["b", "d", "c", "a"], "{text}");
    assert!(text.starts_with("Things (best 4 of 5):"), "{text}");
    assert!(text.ends_with("Next: use one."), "{text}");
    assert_eq!(humanized("createPartyRole"), "Create party role");
}

/// `under` is read though not listed; a text that starts with a path looks under it.
#[test]
fn a_leading_path_of_the_text_is_where_to_look() {
    let pair = |args: serde_json::Value| text_and_under(&args);
    let owned = |text: &str, under: &str| (text.to_string(), under.to_string());
    assert_eq!(
        pair(serde_json::json!({"text": "/qapps/sales/ order lines"})),
        owned("order lines", "/apps/sales")
    );
    assert_eq!(
        pair(serde_json::json!({"text": "/rest/s1/moqui"})),
        owned("", "/rest/s1/moqui")
    );
    assert_eq!(
        pair(serde_json::json!({"text": "orders", "under": "apps/sales"})),
        owned("orders", "/apps/sales")
    );
    assert_eq!(pair(serde_json::json!({"text": " users "})), owned("users", ""));
}
