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
use crate::tools::{ApprovalMode, ClientCaps, PolicyRule, ToolPolicy};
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
fn group(facade: &EntityFacade, id: &str, description: &str, member: (&str, &str, bool), user_group: &str) {
    group_of(facade, id, description, member, user_group, "AUTHZT_ALLOW");
}

/// An artifact group of one member, with a record of `authz_type` for `user_group`.
fn group_of(
    facade: &EntityFacade,
    id: &str,
    description: &str,
    (kind, name, pattern): (&str, &str, bool),
    user_group: &str,
    authz_type: &str,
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
            ("authzTypeEnumId", authz_type),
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
            <artifact-execution type="AT_XML_SCREEN" authz-enabled="true"/>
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
    let text = services_text(
        &catalog,
        &judge(&ToolPolicy::default(), &[], &[]),
        None,
        None,
        "enumeration status",
        25,
    );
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
        let text = services_text(
            &catalog,
            &judge(&ToolPolicy::default(), &[], &[]),
            None,
            None,
            "enumeration",
            25,
        );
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
    let text = services_text(
        &catalog,
        &judge(&ToolPolicy::default(), &[], &[]),
        None,
        None,
        "enumeration",
        25,
    );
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
        denied_by_record: false,
    };
    let above = rest_above(&refusal.name);
    assert_eq!(
        above,
        [
            ("AT_REST_PATH".to_string(), "/disc/enums".to_string()),
            ("AT_REST_PATH".to_string(), "/disc".to_string())
        ]
    );
    // the user is in DISC_USERS, which would grant it: a deny or a condition keeps them out, so no group is named
    let held = Access::Denied("a deny or a condition applies to the user".to_string());
    assert_eq!(refused_access(&refusal, &above, || true), held, "no narrowing");
    let secret = PathRefusal {
        artifact_type: "AT_REST_PATH".to_string(),
        name: "/disc/secret/{id}".to_string(),
        action: "view".to_string(),
        denied_by_record: false,
    };
    assert_eq!(
        refused_access(&secret, &rest_above(&secret.name), || true),
        Access::Needs("\"Secret API\" (via DISC_KEEPERS)".to_string()),
        "what grants it, from the resource above, by a member that passes it down"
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
        held,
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
    let text = rest_text(&catalog, &judge(&ToolPolicy::default(), &[], &[]), "", "", 25);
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
    let under = rest_text(
        &catalog,
        &judge(&ToolPolicy::default(), &[], &[]),
        "",
        "/rest/s1/disc/secret",
        25,
    );
    assert_eq!(statuses(&under), ["needs"], "{under}");
    let by_id = rest_text(
        &catalog,
        &judge(&ToolPolicy::default(), &[], &[]),
        "",
        "/rest/s1/disc/enums/E1",
        25,
    );
    assert_eq!(statuses(&by_id), ["approval"], "the PATCH of an id's value: {by_id}");
    moqui_core::user::logout().unwrap();
}

#[test]
fn the_summary_says_what_is_on_and_off_within_its_cap() {
    let many = |prefix: &str, count: usize| (0..count).map(|n| format!("{prefix} {n} {}", "x".repeat(30))).collect();
    let parts = SummaryParts {
        apps: many("App", 60),
        tools: many("tool", 60),
        writes: Writes::Ask,
        usable_services: 12,
        off: many("permission", 60),
        groups: many("Group", 60),
        bundles: many("Bundle", 60),
        authz_off: true,
        dev_agents: vec!["Dev Assist".to_string()],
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
    assert!(
        text.contains("that one grant: what another of the user's grants opens"),
        "{text}"
    );
    assert!(text.contains("The user's groups: Group 0"), "{text}");
    assert!(text.contains("Capability bundles held"), "{text}");
    let none = summary_text(&SummaryParts {
        apps: vec!["System".to_string()],
        tools: vec!["discover".to_string(), "screen".to_string()],
        ..SummaryParts::default()
    });
    assert!(
        none.contains("Apps the user may open: System.\nTools on: discover, screen.")
            && none.contains("Nothing is turned off")
            && none.contains("every write"),
        "{none}"
    );
    let policy = summary_text(&SummaryParts {
        writes: Writes::Policy,
        ..SummaryParts::default()
    });
    assert!(
        policy.contains("this agent's policy runs its writes without asking"),
        "{policy}"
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
        9,
        4,
        "Next: use one.",
    );
    let heads: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with('['))
        .map(|line| line.rsplit(' ').next().unwrap())
        .collect();
    assert_eq!(heads, ["b", "d", "c", "a"], "{text}");
    assert!(text.starts_with("Things (best 4 of 9):"), "every match counts: {text}");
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
    assert_eq!(
        pair(serde_json::json!({"text": "/apps/x orders", "under": "/apps/sales"})),
        owned("orders", "/apps/sales"),
        "under wins, and the path leaves the words"
    );
    assert_eq!(What::by_default("", ""), What::Summary);
    assert_eq!(What::by_default("", "/rest"), What::Rest);
    assert_eq!(What::by_default("", "/rest/s1/moqui"), What::Rest);
    assert_eq!(What::by_default("orders", "/restaurants"), What::Screens);
    assert!(rest_under("/disc/enums/{enumId}", "/disc/enums/E1"), "an id's value");
    assert!(rest_under("/disc/enums/{enumId}", "/disc"));
    assert!(!rest_under("/disc/enums", "/disc/enums/E1"));
    assert!(!rest_under("/disc/parents", "/disc/enums"));
}

/// The fixture screen tree of moqui-core's screen tests, as a root location.
fn fixture_root() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../moqui-core/src/screen/testdata/Root.xml");
    std::fs::canonicalize(path).unwrap().to_string_lossy().into_owned()
}

/// A subscreens item of the fixture root, limited to `group`.
fn mount(bed: &Bed, root: &str, name: &str, group: &str) {
    let other = std::path::Path::new(root).with_file_name("Elsewhere/Other.xml");
    row(
        &bed.facade,
        "moqui.screen.SubscreensItem",
        &[
            ("screenLocation", root),
            ("subscreenName", name),
            ("userGroupId", group),
            ("subscreenLocation", &other.to_string_lossy()),
            ("menuInclude", "Y"),
        ],
    );
}

fn judge<'a>(policy: &'a ToolPolicy, offered: &[&str], off: &[&str]) -> Judge<'a> {
    Judge {
        policy,
        role_groups: &[],
        offered: offered.iter().map(|name| name.to_string()).collect(),
        tools_off: off.iter().map(|name| name.to_string()).collect(),
        background: false,
    }
}

/// Screens and actions: a write is an approval and a read-only transition ready; the policy refusing screen writes is
/// `agent`; with no tool to use them they are `agent`, or `off` when the user turned the tool off; a screen behind a
/// subscreens item of a user group the user is not in is left out.
#[test]
fn screens_and_actions_say_whether_a_tool_here_can_use_them() {
    let bed = bed("screens");
    let root = fixture_root();
    mount(&bed, &root, "Shared", "DISC_USERS");
    mount(&bed, &root, "Kept", "DISC_KEEPERS");
    let _entered = bed.ctx.enter();
    moqui_core::user::internal_login_user(USER).unwrap();
    let factory = Arc::clone(bed.ctx.factory());
    let place = Place {
        root: &root,
        top: "",
        under: "",
    };
    let open = ToolPolicy::default();
    let actions = |judge: &Judge<'_>| screens_text(&factory, &place, judge, Kind::Actions, "", 25);
    let screens = |judge: &Judge<'_>, text: &str| screens_text(&factory, &place, judge, Kind::Screens, text, 25);

    let both = judge(&open, &["screen", "data"], &[]);
    let text = actions(&both);
    assert!(
        line_of(&text, "/okTx").starts_with("[approval] /okTx — Ok tx on"),
        "{text}"
    );
    assert!(line_of(&text, "/readTx").starts_with("[ready]"), "read-only: {text}");
    assert!(
        text.ends_with("Run one on its screen: screen go=<its screen>, then do its button."),
        "{text}"
    );
    let text = screens(&both, "shared");
    assert!(line_of(&text, "/Shared").starts_with("[ready]"), "{text}");
    assert!(text.ends_with("Open one with screen go=<path>."), "{text}");
    let kept = screens(&both, "kept");
    assert!(!kept.contains("/Kept"), "a group the user is not in hides it: {kept}");

    let reads_only = ToolPolicy {
        rules: vec![PolicyRule {
            sequence: 1,
            pattern: "screen".to_string(),
            ceiling: Some(Classification::Read),
            mode: ApprovalMode::Ask,
            allow_destructive: false,
            calls_per_run: None,
        }],
    };
    let text = actions(&judge(&reads_only, &["screen", "data"], &[]));
    assert!(
        line_of(&text, "/okTx").starts_with("[agent]") && text.contains("this agent may not save on screens"),
        "{text}"
    );
    assert!(line_of(&text, "/readTx").starts_with("[ready]"), "{text}");

    let data_only = judge(&open, &["data"], &[]);
    let text = actions(&data_only);
    assert!(
        line_of(&text, "/readTx").starts_with("[agent]") && text.contains("this agent has no screen tool here"),
        "{text}"
    );
    let text = screens(&data_only, "shared");
    assert!(
        line_of(&text, "/Shared").starts_with("[ready]"),
        "data reads it: {text}"
    );
    assert!(text.ends_with("Read a screen's list with data path=<path>."), "{text}");

    let screen_off = judge(&open, &["screen", "data"], &["screen"]);
    let text = actions(&screen_off);
    assert!(
        line_of(&text, "/okTx").starts_with("[off]") && text.contains("the screen tool turned off in Assist settings"),
        "{text}"
    );
    assert!(line_of(&screens(&screen_off, "shared"), "/Shared").starts_with("[ready]"));
    let both_off = screens(&judge(&open, &["screen", "data"], &["screen", "data"]), "shared");
    assert!(
        line_of(&both_off, "/Shared").contains("the screen and data tools turned off"),
        "{both_off}"
    );
    // only the offered tools the user turned off are named
    let screen_only_off = screens(&judge(&open, &["screen"], &["screen"]), "shared");
    assert!(
        line_of(&screen_only_off, "/Shared").contains("[off] /Shared — Other; the screen tool turned off in Assist"),
        "{screen_only_off}"
    );
    let neither = screens(&judge(&open, &[], &[]), "shared");
    assert!(
        line_of(&neither, "/Shared").contains("[agent] /Shared — Other; this agent has no screen or data tool here"),
        "{neither}"
    );
    moqui_core::user::logout().unwrap();
}

/// Discovery asks and does not use: refused services and REST paths, and describe_tools, write no failure row.
#[test]
fn discovery_records_no_failure_row() {
    let bed = bed("unrecorded");
    let _entered = bed.ctx.enter();
    moqui_core::user::internal_login_user(USER).unwrap();
    let catalog = catalog_of(&bed);
    let count = |entity: &str| {
        let _authz = bed.ctx.disable_authz();
        bed.facade.find(entity).unwrap().count().unwrap()
    };
    let services = services_text(
        &catalog,
        &judge(&ToolPolicy::default(), &[], &[]),
        None,
        None,
        "enumeration",
        25,
    );
    assert!(line_of(&services, "enum_parents").starts_with("[needs]"), "{services}");
    let rest = rest_text(&catalog, &judge(&ToolPolicy::default(), &[], &[]), "", "", 25);
    assert!(
        line_of(&rest, "GET /rest/s1/disc/secret").starts_with("[needs]"),
        "{rest}"
    );
    let described = super::super::lazy::describe_text(&catalog, &bed.facade, &["enum_parents".to_string()]);
    assert!(described.contains("not available (needs)"), "{described}");
    assert!(!catalog.get("enum_parents").unwrap().user_may_run());
    assert_eq!(count("moqui.security.ArtifactAuthzFailure"), 0);
    // a use, as run_tool's check is, records its refusal
    let service = ToolService::of("org.moqui.impl.BasicServices.find#EnumerationByParent").unwrap();
    assert!(catalog::user_permitted(&service).is_err());
    assert_eq!(count("moqui.security.ArtifactAuthzFailure"), 1, "the count sees a row");
    moqui_core::user::logout().unwrap();
}

/// A check asked again with the narrowing lifted puts the narrowing back.
#[test]
fn the_narrowing_is_put_back_after_a_lift() {
    let bed = bed("lift");
    let _entered = bed.ctx.enter();
    moqui_core::user::internal_login_user(USER).unwrap();
    let catalog = catalog_of(&bed);
    let narrowing = Arc::new(withhold::Withheld {
        artifact_groups: BTreeSet::from(["DISC_API".to_string()]),
        ..withhold::Withheld::default()
    });
    let _narrowed = withhold::scoped_withheld(Some(Arc::clone(&narrowing)));
    let text = rest_text(
        &catalog,
        &judge(&ToolPolicy::default(), &[], &[]),
        "",
        "/rest/s1/disc/enums",
        25,
    );
    let post = line_of(&text, "POST /rest/s1/disc/enums");
    assert!(
        post.starts_with("[off]") && post.contains("the authorization \"Discovery API\" turned off in Assist settings"),
        "{text}"
    );
    assert_eq!(withhold::withheld(), Some(narrowing), "the narrowing is back");
    assert!(
        !moqui_core::service::rest_operation_permitted("/disc/enums", "post").unwrap(),
        "and decides again"
    );
}

/// A policy rule runs a write without asking only on a background agent's run (`approval::request`): on the drawer the
/// same rule's writes still wait for the user.
#[test]
fn a_policy_rule_runs_writes_only_for_a_background_agent() {
    let bed = bed("policy");
    let _entered = bed.ctx.enter();
    moqui_core::user::internal_login_user(USER).unwrap();
    let catalog = catalog_of(&bed);
    let policy = ToolPolicy {
        rules: vec![PolicyRule {
            sequence: 1,
            pattern: "enum_create".to_string(),
            ceiling: None,
            mode: ApprovalMode::Policy,
            allow_destructive: false,
            calls_per_run: None,
        }],
    };
    let mut drawer = judge(&policy, &[], &[]);
    let text = services_text(&catalog, &drawer, None, None, "enumeration", 25);
    assert_eq!(
        line_of(&text, "enum_create"),
        "[approval] enum_create — Add an enumeration",
        "{text}"
    );
    assert!(
        text.contains("approval: a write; it waits for the user's OK;"),
        "{text}"
    );
    drawer.background = true;
    let text = services_text(&catalog, &drawer, None, None, "enumeration", 25);
    assert!(
        line_of(&text, "enum_create").ends_with("; the agent's policy runs it without asking"),
        "{text}"
    );
    moqui_core::user::logout().unwrap();
}

/// A screen refused by a deny record on a group the user is in says a deny applies, and does not name the group that
/// would allow it to others; a screen allowed only to a group the user is not in names that group.
#[test]
fn a_screen_denied_to_the_users_group_says_so_instead_of_naming_a_group() {
    let bed = bed("deny");
    let dir = bed._dir.0.join("screens");
    std::fs::create_dir_all(&dir).unwrap();
    let base = dir.to_string_lossy().into_owned();
    std::fs::write(
        dir.join("Root.xml"),
        format!(
            r#"<screen require-authentication="false"><subscreens>
                <subscreens-item name="Locked" location="{base}/Locked.xml"/>
                <subscreens-item name="Kept" location="{base}/Kept.xml"/>
            </subscreens><widgets><subscreens-active/></widgets></screen>"#
        ),
    )
    .unwrap();
    for name in ["Locked", "Kept"] {
        std::fs::write(
            dir.join(format!("{name}.xml")),
            r#"<screen require-authentication="true"><widgets/></screen>"#,
        )
        .unwrap();
    }
    let root = format!("{base}/Root.xml");
    let locked = format!("{base}/Locked.xml");
    let kept = format!("{base}/Kept.xml");
    let screen = |location: &str| ("AT_XML_SCREEN", location.to_string(), false);
    let (kind, name, pattern) = screen(&locked);
    group_of(
        &bed.facade,
        "LOCK_DENY",
        "Locked out",
        (kind, &name, pattern),
        "DISC_USERS",
        "AUTHZT_DENY",
    );
    group(
        &bed.facade,
        "LOCK_KEEP",
        "Locked keepers",
        (kind, &name, pattern),
        "DISC_KEEPERS",
    );
    let (kind, name, pattern) = screen(&kept);
    group(
        &bed.facade,
        "KEPT_KEEP",
        "Kept keepers",
        (kind, &name, pattern),
        "DISC_KEEPERS",
    );
    let _entered = bed.ctx.enter();
    moqui_core::user::internal_login_user(USER).unwrap();
    let factory = Arc::clone(bed.ctx.factory());
    assert_eq!(
        path_access(&factory, &root, "/Locked").unwrap(),
        Access::Denied("a deny record applies to the user".to_string())
    );
    assert_eq!(
        path_access(&factory, &root, "/Kept").unwrap(),
        Access::Needs("\"Kept keepers\" (via DISC_KEEPERS)".to_string())
    );
    moqui_core::user::logout().unwrap();
}

#[test]
fn a_screen_another_grant_opens_names_the_authorization_off_and_the_grant_that_opens_it() {
    let bed = bed("also");
    let dir = bed._dir.0.join("screens");
    std::fs::create_dir_all(&dir).unwrap();
    let base = dir.to_string_lossy().into_owned();
    // Inner is an app of its own and is also mounted in Outer, as an application's admin app mounts the System screens
    std::fs::write(
        dir.join("Root.xml"),
        format!(
            r#"<screen require-authentication="false"><subscreens>
                <subscreens-item name="Inner" location="{base}/Inner.xml"/>
                <subscreens-item name="Outer" location="{base}/Outer.xml"/>
            </subscreens><widgets><subscreens-active/></widgets></screen>"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("Outer.xml"),
        format!(
            r#"<screen require-authentication="true"><subscreens>
                <subscreens-item name="Inner" location="{base}/Inner.xml"/>
            </subscreens><widgets><subscreens-active/></widgets></screen>"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("Inner.xml"),
        r#"<screen require-authentication="true"><widgets/></screen>"#,
    )
    .unwrap();
    let root = format!("{base}/Root.xml");
    let inner = format!("{base}/Inner.xml");
    let outer = format!("{base}/Outer.xml");
    group(
        &bed.facade,
        "ALSO_INNER",
        "Inner app",
        ("AT_XML_SCREEN", &inner, false),
        "DISC_USERS",
    );
    group_of(
        &bed.facade,
        "ALSO_OUTER",
        "Outer app",
        ("AT_XML_SCREEN", &outer, false),
        "DISC_USERS",
        "AUTHZT_ALWAYS",
    );
    let _entered = bed.ctx.enter();
    moqui_core::user::internal_login_user(USER).unwrap();
    let factory = Arc::clone(bed.ctx.factory());
    assert_eq!(also_off(&factory, &root, "/Outer/Inner"), None, "nothing is off");
    withhold::set_withheld(Some(Arc::new(withhold::Withheld {
        artifact_groups: ["ALSO_INNER".to_string()].into(),
        ..withhold::Withheld::default()
    })));
    // the app's own path is off; its mount in Outer opens under Outer's grant, and says so
    assert!(matches!(
        path_access(&factory, &root, "/Inner").unwrap(),
        Access::Off(_)
    ));
    assert_eq!(path_access(&factory, &root, "/Outer/Inner").unwrap(), Access::Permitted);
    let note = also_off(&factory, &root, "/Outer/Inner").unwrap();
    assert!(note == "\"Inner app\" off; opens via \"Outer app\"", "{note}");
    withhold::set_withheld(None);
    moqui_core::user::logout().unwrap();
}

#[test]
fn the_key_says_what_a_ready_line_opened_through_another_grant_means() {
    let text = listing(
        "Screens",
        vec![Found {
            status: Status::Ready,
            head: "/apps/Admin/System/Access".to_string(),
            title: "Access".to_string(),
            why: "\"System App\" off; opens via \"Admin App\"".to_string(),
        }],
        1,
        10,
        "",
    );
    assert!(
        text.contains("[ready] /apps/Admin/System/Access — Access; \"System App\" off; opens via \"Admin App\"")
            && text.contains("Key: \"A\" off; opens via \"B\": the user turned authorization A off"),
        "{text}"
    );
}

#[test]
fn a_persons_word_for_a_change_matches_the_verb_names_use() {
    assert_eq!(
        with_verbs("Edit the user group description"),
        "update the user group description"
    );
    assert_eq!(
        with_verbs("add a note, remove the tag"),
        "create a note, delete the tag"
    );
    assert_eq!(with_verbs("changes"), "update");
    assert_eq!(with_verbs("settings"), "settings");
}

/// What the agent may not use but matches better than all it may is told of, in a few places of the list.
#[test]
fn a_better_match_that_is_not_usable_keeps_a_place() {
    let found = |score: i64, status, head: &str| {
        let found = Found {
            status,
            head: head.to_string(),
            title: String::new(),
            why: String::new(),
        };
        (score, found)
    };
    let heads = |found: Vec<(i64, Found)>, limit| -> Vec<String> {
        best_of(found, limit).into_iter().map(|found| found.head).collect()
    };
    let mut many: Vec<(i64, Found)> = (0..10).map(|n| found(4, Status::Ready, &format!("r{n}"))).collect();
    many.push(found(12, Status::NotOffered, "get#File"));
    many.push(found(8, Status::NotOffered, "find#Files"));
    many.push(found(4, Status::NotOffered, "other"));
    assert_eq!(heads(many, 5), ["r0", "r1", "r2", "get#File", "find#Files"]);
    // a match no better than the usable ones waits behind them, and one place always stays theirs
    let even = vec![found(4, Status::NotOffered, "n"), found(4, Status::Ready, "r")];
    assert_eq!(heads(even, 1), ["r"]);
    let one = vec![found(9, Status::Needs, "n"), found(4, Status::Ready, "r")];
    assert_eq!(heads(one, 1), ["r"]);
}

/// Screens whose tools match a word better do not take the place of the agent to switch to.
#[test]
fn the_agent_that_has_the_tool_keeps_a_place_among_the_screens() {
    let found = |score: i64, status, head: &str| {
        let found = Found {
            status,
            head: head.to_string(),
            title: String::new(),
            why: String::new(),
        };
        (score, found)
    };
    let screens = || -> Vec<(i64, Found)> { (0..4).map(|n| found(5, Status::Ready, &format!("s{n}"))).collect() };
    let agents = || vec![found(1, Status::Agent, "check"), found(3, Status::Agent, "source")];
    let heads = |agents, screens, places| -> Vec<String> {
        let shared = shared(agents, screens, places);
        shared.into_iter().map(|(_, found)| found.head).collect()
    };
    assert_eq!(heads(agents(), screens(), 3), ["s0", "s1", "source"]);
    assert_eq!(heads(agents(), Vec::new(), 3), ["source", "check"]);
    assert_eq!(heads(Vec::new(), screens(), 3), ["s0", "s1", "s2"]);
    assert_eq!(heads(agents(), screens(), 1), ["source"]);
    assert!(heads(agents(), screens(), 0).is_empty());
}

/// A user of Dev AIDE asking an agent without its tools for a file is told of the agent that has them; a read's words
/// match the verbs services are named with.
#[test]
fn a_dev_tool_of_another_agent_is_named_with_the_agent() {
    let dev = DevTools {
        agents: vec!["Dev Assist".to_string()],
        tools: vec![
            (
                "source".to_string(),
                "Read a workspace file: lines (from, to)".to_string(),
            ),
            ("propose_edit".to_string(), "Propose a change set".to_string()),
        ],
    };
    let bed = bed("devtools");
    let _entered = bed.ctx.enter();
    moqui_core::user::internal_login_user(USER).unwrap();
    let catalog = catalog_of(&bed);
    let policy = ToolPolicy::default();
    let judge = judge(&policy, &[], &[]);
    let text = services_text(&catalog, &judge, Some(&dev), None, "read file workspace", 5);
    let line = line_of(&text, "source");
    assert!(line.starts_with("[agent] source — Read a workspace file"), "{text}");
    assert!(
        line.ends_with("Dev Assist has it: the user switches to that agent"),
        "{text}"
    );
    assert!(!text.contains("propose_edit"), "{text}");
    assert!(!services_text(&catalog, &judge, None, None, "read file workspace", 5).contains("] source "));

    let query = query_with_reads("read file");
    assert_eq!(
        score(&query, "", "org.moqui.devaide.WorkspaceServices.get#File", "", ""),
        8
    );
    assert_eq!(score(&query_of("read file"), "", "x.get#File", "", ""), 4);
}
