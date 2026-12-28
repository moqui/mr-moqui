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

//! `discover` (plans: assist agent security granularity, phase 4): what the agent and the user can do, and what
//! would grant the rest. `what=summary` answers "what can you do?": the apps the user may open, the tools on, how many
//! service tools are usable, that writes wait for approval, what the user turned off for agents in Assist settings, and
//! the user's capability bundles. `screens`, `actions`, `services` and `rest` find by words; each result has one
//! status, and the usable ones sort first ([`Status`]): ready, approval, off, agent, needs (the artifact group that
//! would grant it, from [`withhold::granting_groups`]), not_offered. With no `what`, no text is the summary, a text
//! under `/rest/` is REST and any other text is screens. A text that starts with a path looks under it
//! (`/apps/sales order`), as `under` does; `limit` is 10, at most 25. The schema lists `what` and `text` only: the tools
//! of a surface share one budget ([`crate::prompt::caps::TOOLS`]).
//!
//! Screens and actions come from the screen index under `/apps` ([`moqui_core::screen::index`]), ranked as `search`
//! ranks screens; only the best 3×limit are judged: the user's [`moqui_core::screen::path_decision`], asked again with
//! the narrowing lifted to tell "off" from "needs", and for a transition that writes the agent's policy and role group,
//! as the screen tool's held writes are checked. A screen is `agent` when the run has neither `screen` nor `data`, an
//! action when it has no `screen` (`off` when the user turned the tool off), and a screen behind a subscreens item of a
//! user group the user is not in is left out. Services are the run's catalog entries (also those the agent may not
//! run; the best 3×limit judged), then the defined services no exposure offers. REST operations are judged by their
//! path frames ([`moqui_core::service::rest_operation_decision`]) and name the catalog tool that runs their service.
//! `needs` names the groups of user groups the user is not in; when the user is in one, a deny or a condition applies.
//!
//! The tools a screen defines for agents are named with it when the user and the agent may run them, and match the words
//! as a service's do, in `services` and `screens` ([`super::screen_find`]).
//!
//! Discovery names artifacts, paths and the groups that would grant them, never record data, and runs nothing: every
//! decision is a check that is asked and not used, which records no `ArtifactAuthzFailure` and counts no tarpit
//! (`authorize_unrecorded`, the screens' isolated checks). An authorization service of a record still runs to decide,
//! as for a menu. The refusals of `data`, `screen` and `describe_tools` take their
//! "turned off" and "what grants it" words from here ([`path_access`], [`entry_status`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::Value as Json;

use super::apps::{self, ShellEntry};
use super::catalog::{self, Catalog, Entry};
use super::format::{cut, ToolError};
use super::schema::{object, Property};
use super::screen_find::Search;
use super::{caps, registered, AgentTool, Classification, ToolOutcome, ToolPolicy, ToolSpec};
use crate::conf::PromptVariant;
use crate::run::context::TurnContext;
use crate::skills::SkillIndex;
use moqui_core::context::{Error, ExecutionContextFactory};
use moqui_core::screen::{PathDecision, PathRefusal};
use moqui_core::service::call::ToolService;
use moqui_core::user::withhold::{self, ArtifactGroupRef, Withheld};

pub(super) const NAME: &str = "discover";
const DEFAULT_LIMIT: usize = 10;
const MAX_LIMIT: usize = 25;
/// The most characters of a summary.
pub const SUMMARY_CAP: usize = 1500;
/// The top of the agent's screens.
const APPS: &str = "/apps";
/// The tools that use a screen: `screen` opens, fills and presses; `data` reads a screen's list.
const SCREEN_TOOL: &str = "screen";
const DATA_TOOL: &str = "data";
/// The most characters of one result line.
const LINE_CAP: usize = 240;
/// The clause a refusal's message carries when the narrowing made it ([`withhold::turned_off`]).
const OFF_MARK: &str = " for agents in Assist settings";
/// The clause of a refusal a deny record made (`authz.rs` `denied`).
const DENY_MARK: &str = "because of a deny record";
/// What an approval line says when the agent's policy runs the write without asking (`ApprovalMode::Policy`).
const POLICY_RUNS: &str = "the agent's policy runs it without asking";

/// What a result comes to for the agent, in the order results sort.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    /// A read the agent may do now.
    Ready,
    /// A write the agent may propose; it waits for the user's OK.
    Approval,
    /// The user turned it off for agents in Assist settings.
    Off,
    /// The agent's role group or tool policy refuses it, whatever the user holds.
    Agent,
    /// The user lacks the access that grants it.
    Needs,
    /// No admin offers it to agents.
    NotOffered,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Ready => "ready",
            Status::Approval => "approval",
            Status::Off => "off",
            Status::Agent => "agent",
            Status::Needs => "needs",
            Status::NotOffered => "not_offered",
        }
    }

    /// What the status means, for the key under a list.
    fn meaning(self) -> &'static str {
        match self {
            Status::Ready => "you may use it now",
            Status::Approval => "a write; it waits for the user's OK",
            Status::Off => "the user turned it off for agents in Assist settings; they can turn it back on there, never work around it",
            Status::Agent => "this agent may not, whatever the user holds",
            Status::Needs => "the user lacks the access named",
            Status::NotOffered => "no admin offers it to agents",
        }
    }
}

/// One result: its status, what it is (a path, a tool or service name), its title and why it has its status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub status: Status,
    pub head: String,
    pub title: String,
    pub why: String,
}

impl Found {
    /// `[status] head — title; why`.
    pub fn line(&self) -> String {
        let mut line = format!("[{}] {}", self.status.word(), self.head);
        if !self.title.is_empty() {
            line.push_str(" — ");
            line.push_str(&cut(self.title.trim(), 90));
        }
        if !self.why.is_empty() {
            line.push_str("; ");
            line.push_str(&self.why);
        }
        cut(&line, LINE_CAP)
    }
}

/// What to list, `what`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Summary,
    Screens,
    Actions,
    Services,
    Rest,
}

impl What {
    fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "summary" => Some(What::Summary),
            "screens" | "screen" => Some(What::Screens),
            "actions" | "action" => Some(What::Actions),
            "services" | "service" => Some(What::Services),
            "rest" => Some(What::Rest),
            _ => None,
        }
    }

    /// With no `what`: the summary for no text, REST under `/rest`, else screens.
    fn by_default(text: &str, under: &str) -> Self {
        if text.is_empty() && under.is_empty() {
            What::Summary
        } else if under == "/rest" || under.starts_with("/rest/") {
            What::Rest
        } else {
            What::Screens
        }
    }
}

pub struct Discover(ToolSpec);

impl Default for Discover {
    fn default() -> Self {
        // `under` and `limit` are read but not listed (the module doc)
        Self(ToolSpec::new(
            NAME,
            "What you and the user may do, or screens, actions, services and REST by text, with status and what grants \
             it.",
            object(&[
                Property::optional("what", "string", "summary|screens|actions|services|rest"),
                Property::optional("text", "string", ""),
            ]),
            Classification::Read,
        ))
    }
}

impl AgentTool for Discover {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        let (text, under) = text_and_under(args);
        let what = super::title::text(args, "what").unwrap_or(if text.is_empty() && under.is_empty() {
            "summary"
        } else {
            "screens"
        });
        Some(match super::title::text(args, "text") {
            Some(text) => format!("{what} \"{text}\""),
            None => what.to_string(),
        })
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let (text, under) = text_and_under(&args);
        let limit = args
            .get("limit")
            .and_then(Json::as_u64)
            .and_then(|limit| usize::try_from(limit).ok())
            .filter(|limit| *limit > 0)
            .map_or(DEFAULT_LIMIT, |limit| limit.min(MAX_LIMIT));
        let what = match args
            .get("what")
            .and_then(Json::as_str)
            .filter(|what| !what.trim().is_empty())
        {
            Some(what) => match What::parse(what) {
                Some(what) => what,
                None => {
                    return ToolError::new(
                        "bad_what",
                        "Call discover with what one of summary, screens, actions, services or rest.",
                    )
                    .outcome()
                }
            },
            None => What::by_default(&text, &under),
        };
        let factory = match apps::factory() {
            Ok(factory) => factory,
            Err(_) => return ToolError::new("unavailable", "Discovery is not available now.").outcome(),
        };
        let facade = match super::lazy::facade() {
            Ok(facade) => facade,
            Err(error) => return error.outcome(),
        };
        let policy = match super::lazy::policy_of(ctx, &facade) {
            Ok(policy) => policy,
            Err(error) => return error.outcome(),
        };
        let role_groups = ctx.agent.role_groups();
        let judge = Judge::of(ctx, &policy, &role_groups);
        let answer = match what {
            What::Screens | What::Actions => {
                let root = crate::screen::root_screen(&factory);
                let kind = if what == What::Actions {
                    Kind::Actions
                } else {
                    Kind::Screens
                };
                let place = Place {
                    root: &root,
                    top: APPS,
                    under: &under,
                };
                screens_text(&factory, &place, &judge, kind, &text, limit)
            }
            What::Summary | What::Services | What::Rest => {
                let catalog = match super::lazy::catalog_of(ctx, &facade) {
                    Ok(catalog) => catalog,
                    Err(error) => return error.outcome(),
                };
                let dev = DevTools::of(ctx, &factory, &facade);
                match what {
                    What::Services => {
                        let root = crate::screen::root_screen(&factory);
                        let search = Search::of(&judge, &factory, Place::apps(&root));
                        services_text(&catalog, &judge, dev.as_ref(), search.as_ref(), &text, limit)
                    }
                    What::Rest => rest_text(&catalog, &judge, &text, &under, limit),
                    _ => summary_text(&summary_parts(ctx, &judge, &catalog, dev)),
                }
            }
        };
        ToolOutcome::text(answer)
    }
}

crate::submit_tool!(Discover);

/// The words and the path prefix of a call: a `text` that starts with `/` gives its first word (`/apps/sales order` is
/// order under /apps/sales), and `under`, when given, is the prefix in its place. A path is written as `/apps/...`
/// ([`apps::app_path`]), a REST one as given.
fn text_and_under(args: &Json) -> (String, String) {
    let text = args.get("text").and_then(Json::as_str).unwrap_or_default().trim();
    let (text, leading) = if text.starts_with('/') {
        let (path, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        (rest.trim(), path)
    } else {
        (text, "")
    };
    let path = match args.get("under").and_then(Json::as_str).map(str::trim) {
        Some(under) if !under.is_empty() => under,
        _ => leading,
    };
    let under = if path.is_empty() {
        String::new()
    } else {
        apps::app_path(path).trim_end_matches('/').to_string()
    };
    (text.to_string(), under)
}

// ---- access: what the user may do, what they turned off, what would grant the rest ----

/// The user's access to an artifact path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    Permitted,
    /// The narrowing refused it and the user's own access permits it: what the user turned off
    /// (`the authorization "Orders"`).
    Off(String),
    /// What would grant it (`"Orders" (via SALES)`), empty when no authorization names it.
    Needs(String),
    /// The user is in a group that would grant it, yet is refused: why (a deny, a condition).
    Denied(String),
}

impl Access {
    /// The status and its words for a result line.
    fn status(&self) -> (Status, String) {
        match self {
            Access::Permitted => (Status::Ready, String::new()),
            Access::Off(what) => (Status::Off, format!("{what} turned off in Assist settings")),
            Access::Denied(why) => (Status::Needs, format!("{why}{}", key_note())),
            Access::Needs(grants) if grants.is_empty() => {
                (Status::Needs, format!("the user lacks access{}", key_note()))
            }
            Access::Needs(grants) => (Status::Needs, format!("needs {grants}{}", key_note())),
        }
    }
}

/// What a refusal says besides, where the run took input under a key made for one service: it holds no more than that key
/// does, whatever the user's groups grant. Empty for any other run.
pub(crate) fn key_note() -> &'static str {
    if withhold::floor_scope().is_none() {
        return "";
    }
    "; this run keeps to what a key made for one service may do, which may be why: a new message from a full sign-in, \
     as in the browser, has the user's own rights"
}

/// An artifact a refusal may be granted through: its type and name. The refusing frame comes first, then the ones above
/// it nearest first, whose groups count only when a member passes the grant down (an app's inheritable grant reaches
/// the screens under it).
type Candidate = (String, String);

/// The user's access to the screen or transition at `path` (from `root`): permitted, turned off in Assist settings
/// (the same decision with the narrowing lifted permits), or what would grant it.
///
/// # Errors
///
/// Returns `ErrorKind::NotFound` when the path matches no screen or transition.
pub fn path_access(factory: &ExecutionContextFactory, root: &str, path: &str) -> Result<Access, Error> {
    let decide = || moqui_core::screen::path_decision(factory, root, path);
    let PathDecision::Refused(refusal) = decide()? else {
        return Ok(Access::Permitted);
    };
    // the screens of the path, nearest first: an app's inheritable grant names what grants a screen under it
    let above: Vec<Candidate> = moqui_core::screen::ScreenUrlInfo::parse(factory, root, path, 0)
        .map(|info| {
            info.path_defs
                .iter()
                .rev()
                .map(|def| ("AT_XML_SCREEN".to_string(), def.location.clone()))
                .collect()
        })
        .unwrap_or_default();
    Ok(refused_access(&refusal, &above, || {
        matches!(decide(), Ok(PathDecision::Permitted))
    }))
}

/// A refusal's access: off when the decision with the narrowing lifted (`lifted`) permits, else what grants it.
fn refused_access(refusal: &PathRefusal, above: &[Candidate], lifted: impl FnOnce() -> bool) -> Access {
    if let Some(held) = withhold::withheld() {
        let open = {
            let _full = withhold::scoped_withheld(None);
            lifted()
        };
        if open {
            return Access::Off(off_what(&held, refusal, above));
        }
    }
    needs(refusal, above)
}

/// The groups of the first candidate with a group `keep` takes that would grant `refusal`'s action on it; a candidate
/// above the refusing frame counts only through a member that passes the grant down.
fn granting(
    refusal: &PathRefusal,
    above: &[Candidate],
    keep: impl Fn(&ArtifactGroupRef) -> bool,
) -> Vec<ArtifactGroupRef> {
    let own = (refusal.artifact_type.clone(), refusal.name.clone());
    let candidates = std::iter::once((&own, false)).chain(
        above
            .iter()
            .filter(|candidate| **candidate != own)
            .map(|candidate| (candidate, true)),
    );
    for ((artifact_type, name), is_above) in candidates {
        match withhold::granting_groups(artifact_type, name, &refusal.action) {
            Ok(groups) => {
                let kept: Vec<ArtifactGroupRef> = groups
                    .into_iter()
                    .filter(|group| (!is_above || group.inherits) && keep(group))
                    .collect();
                if !kept.is_empty() {
                    return kept;
                }
            }
            Err(error) => tracing::error!("what grants {artifact_type} {name} could not be read: {error}"),
        }
    }
    Vec::new()
}

/// What would grant `refusal`, from the first candidate with a granting group: a deny record that matched the refusing
/// frame keeps the user out whatever they hold; so does a deny or a condition when the user is already in an
/// unconditional group of that candidate; else its groups of user groups the user is not in (at most two, joined with
/// "or").
fn needs(refusal: &PathRefusal, above: &[Candidate]) -> Access {
    if refusal.denied_by_record {
        return Access::Denied("a deny record applies to the user".to_string());
    }
    let mine = moqui_core::user::current_user_groups().ok();
    let holds = |group: &ArtifactGroupRef| {
        mine.as_ref()
            .is_some_and(|mine| group.user_groups.iter().any(|user_group| mine.contains(user_group)))
    };
    let groups = granting(refusal, above, |_| true);
    if groups.iter().any(|group| !group.conditional && holds(group)) {
        return Access::Denied("a deny or a condition applies to the user".to_string());
    }
    Access::Needs(
        groups
            .iter()
            .filter(|group| !holds(group))
            .take(2)
            .map(group_label)
            .collect::<Vec<_>>()
            .join(" or "),
    )
}

fn group_name(group: &ArtifactGroupRef) -> &str {
    if group.description.trim().is_empty() {
        &group.artifact_group_id
    } else {
        group.description.trim()
    }
}

fn group_label(group: &ArtifactGroupRef) -> String {
    let via: Vec<&str> = group.user_groups.iter().take(3).map(String::as_str).collect();
    let mut notes = Vec::new();
    if !via.is_empty() {
        notes.push(format!("via {}", via.join(", ")));
    }
    if group.conditional {
        notes.push("under a condition".to_string());
    }
    if notes.is_empty() {
        format!("\"{}\"", group_name(group))
    } else {
        format!("\"{}\" ({})", group_name(group), notes.join(", "))
    }
}

/// The withheld authorizations that would grant `refusal`, by name.
fn off_what(held: &Withheld, refusal: &PathRefusal, above: &[Candidate]) -> String {
    let groups = granting(refusal, above, |group| {
        held.artifact_groups.contains(&group.artifact_group_id)
    });
    if groups.is_empty() {
        return "an authorization".to_string();
    }
    groups
        .iter()
        .take(2)
        .map(|group| format!("the authorization \"{}\"", group_name(group)))
        .collect::<Vec<_>>()
        .join(" and ")
}

/// The words of a ready line whose screen an authorization turned off covers while another of the user's grants opens it.
const OPENS_VIA: &str = "off; opens via";

/// For a screen path the user may use: the authorizations the user turned off that also cover a screen of the path, and
/// those of the user's that open it, as `"System App" off; opens via "IronStone Admin App"`, or `None`; the listing's
/// key says what it means.
fn also_off(factory: &ExecutionContextFactory, root: &str, path: &str) -> Option<String> {
    let held = withhold::withheld().filter(|held| !held.artifact_groups.is_empty())?;
    let info = moqui_core::screen::ScreenUrlInfo::parse(factory, root, path, 0).ok()?;
    let mine = moqui_core::user::current_user_groups().ok();
    let name_of = |group: &ArtifactGroupRef| {
        let description = group.description.trim();
        format!(
            "\"{}\"",
            if description.is_empty() {
                &group.artifact_group_id
            } else {
                description
            }
        )
    };
    let (mut covered, mut opening): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for def in &info.path_defs {
        for group in withhold::granting_groups("AT_XML_SCREEN", &def.location, "view").unwrap_or_default() {
            let name = name_of(&group);
            if held.artifact_groups.contains(&group.artifact_group_id) {
                if !covered.contains(&name) {
                    covered.push(name);
                }
            } else if group.inherits
                && mine
                    .as_ref()
                    .is_some_and(|mine| group.user_groups.iter().any(|user_group| mine.contains(user_group)))
                && !opening.contains(&name)
            {
                opening.push(name);
            }
        }
    }
    if covered.is_empty() {
        return None;
    }
    let off = format!("{} {OPENS_VIA}", covered.join(" and "));
    Some(if opening.is_empty() {
        format!("{off} another grant")
    } else {
        format!("{off} {}", opening.join(" and "))
    })
}

/// The clause a refusal of the screen or transition at `path` adds for the model: what the user turned off, or what
/// would grant it; `None` when the path is permitted, unknown or nothing names a grant.
pub fn refusal_note(factory: &ExecutionContextFactory, path: &str) -> Option<Access> {
    let root = crate::screen::root_screen(factory);
    match path_access(factory, &root, path) {
        Ok(Access::Permitted) | Err(_) => None,
        Ok(access) => Some(access),
    }
}

// ---- the agent's bounds ----

/// The agent's own bounds and the user's tool settings: its tool policy, its role groups (none is no bound), the
/// tools it is offered on this run before the user's settings, and the tools the user turned off.
pub(crate) struct Judge<'a> {
    pub policy: &'a ToolPolicy,
    pub role_groups: &'a [String],
    pub offered: BTreeSet<String>,
    pub tools_off: BTreeSet<String>,
    /// A background agent's run ([`crate::approval::is_background`]): only there does a policy rule run a write
    /// without asking.
    pub background: bool,
}

impl<'a> Judge<'a> {
    /// The bounds of the run of `ctx` in the standard variant, and what the session's narrowing turns off.
    pub(crate) fn of(ctx: &TurnContext<'_>, policy: &'a ToolPolicy, role_groups: &'a [String]) -> Self {
        let offered = super::offered(ctx.caps, PromptVariant::Standard, policy, role_groups, &[])
            .iter()
            .map(|offered| offered.tool.spec().name.clone())
            .collect();
        // what the run refuses as tool_off: the tools turned off now, and those the conversation started without
        // (its snapshot, AgentConversation.toolsWithheld), which stay out of its list though turned back on since
        let mut tools_off = withhold::withheld().map(|held| held.tools.clone()).unwrap_or_default();
        if let (Some(run), Some(facade)) = (ctx.run, crate::skills::facade()) {
            match crate::run::quietly(|| crate::prompt::frozen_tools_withheld(&facade, &run.conversation_id)) {
                Ok(snapshot) => tools_off.extend(snapshot.unwrap_or_default()),
                Err(error) => tracing::error!(
                    "the tools conversation {} started without could not be read: {error}",
                    run.conversation_id
                ),
            }
        }
        Self {
            policy,
            role_groups,
            offered,
            tools_off,
            background: crate::approval::is_background(ctx),
        }
    }

    /// Whether the agent may use the tool `name` here: offered, and not turned off by the user.
    pub(super) fn usable(&self, name: &str) -> bool {
        self.offered.contains(name) && !self.tools_off.contains(name)
    }

    /// Whether the agent may go to a screen and run the tools it has there.
    pub(super) fn searches_screens(&self) -> bool {
        self.usable(SCREEN_TOOL) && self.usable(super::lazy::RUN)
    }

    /// Why no tool here reads a screen (`screen` or `data`): the user turned them off, or the agent has neither.
    fn screens_refused(&self) -> Option<(Status, String)> {
        if self.usable(SCREEN_TOOL) || self.usable(DATA_TOOL) {
            return None;
        }
        // the offered tools the user turned off, by name; with none offered, the agent has neither
        let off: Vec<&str> = [SCREEN_TOOL, DATA_TOOL]
            .into_iter()
            .filter(|name| self.offered.contains(*name))
            .collect();
        Some(match off.as_slice() {
            [] => (Status::Agent, "this agent has no screen or data tool here".to_string()),
            [one] => (Status::Off, format!("the {one} tool turned off in Assist settings")),
            _ => (
                Status::Off,
                "the screen and data tools turned off in Assist settings".to_string(),
            ),
        })
    }

    /// Why no tool here presses a screen's button: the user turned the screen tool off, or the agent does not have it
    /// (its policy, or a surface with no screen sessions).
    fn actions_refused(&self) -> Option<(Status, String)> {
        if self.usable(SCREEN_TOOL) {
            None
        } else if self.offered.contains(SCREEN_TOOL) {
            Some((Status::Off, "the screen tool turned off in Assist settings".to_string()))
        } else {
            Some((Status::Agent, "this agent has no screen tool here".to_string()))
        }
    }

    /// Whether the agent's policy runs a write of `name` without asking: a policy rule, on a background agent's run, as
    /// `approval::request` decides.
    fn runs_writes(&self, name: &str, classification: Classification) -> bool {
        self.background && self.policy.rule_as(name, classification).mode == super::ApprovalMode::Policy
    }

    /// Why the agent may not propose the write transition `name` of the screen at `location`, as the screen tool's held
    /// writes are checked: its policy for a screen write, and its role group on the transition.
    fn refuses_write(&self, location: &str, name: &str, action: &str) -> Option<String> {
        if !self.policy.rule_as("screen", Classification::Write).offered {
            return Some("this agent may not save on screens".to_string());
        }
        if self.role_groups.is_empty() {
            return None;
        }
        let artifact = format!("{location}/{name}");
        match moqui_core::user::group_permits(self.role_groups, "AT_XML_SCREEN_TRANS", &artifact, action) {
            Ok(true) => None,
            Ok(false) => Some("this agent's role does not permit it".to_string()),
            Err(error) => {
                tracing::error!("whether the role group permits {artifact} could not be read: {error}");
                Some("whether this agent may could not be checked".to_string())
            }
        }
    }
}

// ---- listing ----

/// The answer of a search: a header, the results sorted by status then rank (at most `limit`), and a key of the
/// statuses shown. `found` is in rank order, the best of the `total` that matched (those past it were not judged).
fn listing(header: &str, found: Vec<Found>, total: usize, limit: usize, next: &str) -> String {
    let total = total.max(found.len());
    let policy_runs = found
        .iter()
        .any(|found| found.status == Status::Approval && found.why.contains(POLICY_RUNS));
    let mut ranked: Vec<(usize, Found)> = found.into_iter().enumerate().collect();
    ranked.sort_by(|left, right| left.1.status.cmp(&right.1.status).then(left.0.cmp(&right.0)));
    ranked.truncate(limit);
    let mut lines = Vec::with_capacity(ranked.len() + 3);
    lines.push(if total > ranked.len() {
        format!("{header} (best {} of {total}):", ranked.len())
    } else {
        format!("{header}:")
    });
    let mut shown: BTreeSet<Status> = BTreeSet::new();
    for (_, found) in &ranked {
        shown.insert(found.status);
        lines.push(found.line());
    }
    let key: Vec<String> = shown
        .iter()
        .filter(|status| **status != Status::Ready)
        .map(|status| match status {
            Status::Approval if policy_runs => format!(
                "{}: a write; it waits for the user's OK, unless its line says {POLICY_RUNS}",
                status.word()
            ),
            _ => format!("{}: {}", status.word(), status.meaning()),
        })
        .collect();
    let mut key = key;
    if ranked.iter().any(|(_, found)| found.why.contains(OPENS_VIA)) {
        key.push(format!(
            "\"A\" {OPENS_VIA} \"B\": the user turned authorization A off in Assist settings, which is that one grant; \
             their grant B still opens it, so it is usable (turning B off too keeps the agent out)"
        ));
    }
    if !key.is_empty() {
        lines.push(format!("Key: {}.", key.join("; ")));
    }
    if !next.is_empty() && shown.iter().any(|status| *status <= Status::Approval) {
        lines.push(next.to_string());
    }
    lines.join("\n")
}

/// The lower-case words of `text`, a camel-case name split (`createUserAccount` is create, user, account).
pub(crate) fn name_words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut last_lower = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            if ch.is_uppercase() && last_lower && !word.is_empty() {
                out.push(std::mem::take(&mut word).to_lowercase());
            }
            last_lower = ch.is_lowercase() || ch.is_ascii_digit();
            word.push(ch);
        } else {
            if !word.is_empty() {
                out.push(std::mem::take(&mut word).to_lowercase());
            }
            last_lower = false;
        }
    }
    if !word.is_empty() {
        out.push(word.to_lowercase());
    }
    out
}

/// Words too common to match by, as `find_tools` leaves them out.
const STOP_WORDS: [&str; 12] = [
    "the", "and", "for", "with", "from", "into", "that", "this", "tool", "tools", "service", "services",
];

/// Words a person uses for a change, by the verb transitions and services are named with (`updateUserGroup`,
/// `create#Note`, `delete#Party`).
const VERBS: [(&str, &str); 13] = [
    ("edit", "update"),
    ("change", "update"),
    ("modify", "update"),
    ("rename", "update"),
    ("set", "update"),
    ("save", "update"),
    ("add", "create"),
    ("new", "create"),
    ("make", "create"),
    ("remove", "delete"),
    ("drop", "delete"),
    ("erase", "delete"),
    ("cancel", "delete"),
];

/// Words a person uses for a read, with the verbs services are named with (`get#File`, `find#Files`, `list#Directory`):
/// each matches besides the word itself.
const READS: [(&str, &[&str]); 8] = [
    ("read", &["get"]),
    ("show", &["get"]),
    ("view", &["get"]),
    ("open", &["get"]),
    ("fetch", &["get"]),
    ("load", &["get"]),
    ("list", &["find"]),
    ("search", &["find"]),
];

/// `text` with the verb transitions and services are named by in place of a person's word for it.
fn with_verbs(text: &str) -> String {
    text.split_whitespace()
        .map(|word| {
            let lower = word.to_lowercase();
            VERBS
                .iter()
                .find(|(said, _)| lower == *said || lower.strip_suffix('s') == Some(*said))
                .map_or(word, |(_, named)| *named)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The query's words and their forms, as `find_tools` matches them: three letters or more, no stop words.
pub(super) fn query_of(text: &str) -> Vec<Vec<String>> {
    name_words(text)
        .into_iter()
        .filter(|word| word.chars().count() >= 3 && !STOP_WORDS.contains(&word.as_str()))
        .map(|word| super::search::word_forms(&word))
        .collect()
}

/// [`query_of`] with the verbs of [`READS`] among the forms of a person's word for a read.
fn query_with_reads(text: &str) -> Vec<Vec<String>> {
    let mut query = query_of(text);
    for forms in &mut query {
        let verbs = READS
            .iter()
            .find(|(said, _)| forms.iter().any(|form| form == said))
            .map_or(&[][..], |(_, verbs)| *verbs);
        forms.extend(verbs.iter().map(|verb| (*verb).to_string()));
    }
    query
}

/// A score as `find_tools` scores: 4 for a word of the name, 3 of the title, 1 of the description, 10 more for the
/// whole text in the name or title; 0 is no match. A caller with no query words keeps everything.
pub(super) fn score(query: &[Vec<String>], whole: &str, name: &str, title: &str, description: &str) -> i64 {
    let (names, titles, descriptions) = (name_words(name), name_words(title), name_words(description));
    let mut score = 0;
    for forms in query {
        let has = |list: &[String]| list.iter().any(|word| forms.iter().any(|form| word == form));
        score += if has(&names) {
            4
        } else if has(&titles) {
            3
        } else if has(&descriptions) {
            1
        } else {
            0
        };
    }
    if score > 0 && whole.len() >= 3 && (name.to_lowercase().contains(whole) || title.to_lowercase().contains(whole)) {
        score += 10;
    }
    score
}

// ---- services ----

/// The catalog entries that match `text`, best first; no words is every entry. What
/// `find_tools` ranks, before it leaves out what the agent or the user may not run.
pub fn matching_entries<'a>(catalog: &'a Catalog, text: &str) -> Vec<&'a Entry> {
    ranked_entries(catalog, &query_of(text), &text.trim().to_lowercase())
        .into_iter()
        .map(|(_, entry)| entry)
        .collect()
}

/// [`matching_entries`] of a query, each with its score.
fn ranked_entries<'a>(catalog: &'a Catalog, query: &[Vec<String>], whole: &str) -> Vec<(i64, &'a Entry)> {
    let mut scored: Vec<(i64, &Entry)> = Vec::new();
    for entry in &catalog.entries {
        if query.is_empty() {
            scored.push((0, entry));
            continue;
        }
        let name = format!("{} {}", entry.name, entry.service_name().unwrap_or_default());
        let found = score(query, whole, &name, &entry.title, &entry.description);
        if found > 0 {
            scored.push((found, entry));
        }
    }
    scored.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.name.cmp(&right.1.name)));
    scored
}

/// The development tools this run has not, and the agents that have them: for a user who may use them, so an agent
/// without them says which agent to switch to instead of looking for another way to a file.
pub(crate) struct DevTools {
    /// The names of the agents, as the agent picker shows them.
    pub agents: Vec<String>,
    /// Each tool's name and description.
    pub tools: Vec<(String, String)>,
}

impl DevTools {
    /// `None` when the run has the tools, the user may not use them, or no other agent on this surface has them.
    fn of(
        ctx: &TurnContext<'_>,
        factory: &ExecutionContextFactory,
        facade: &moqui_core::entity::EntityFacade,
    ) -> Option<Self> {
        if ctx.caps.has(caps::DEV) || !moqui_core::devtools::dev_aide_user(factory, &ctx.user.user_id) {
            return None;
        }
        let tools: Vec<(String, String)> = registered()
            .iter()
            .map(|tool| tool.spec())
            .filter(|spec| spec.needs.iter().any(|need| need == caps::DEV))
            .map(|spec| (spec.name.clone(), spec.description.clone()))
            .collect();
        let agents = crate::assist::surface_agents(facade, ctx.surface, &ctx.user.user_id)
            .ok()?
            .into_iter()
            .map(|(agent, _)| agent)
            // one the picker does not show is no agent to switch to
            .filter(|agent| !agent.unlisted && agent.agent_id != ctx.agent.agent_id)
            .filter(|agent| {
                crate::run::quietly(|| ToolPolicy::load(facade, &agent.agent_id))
                    .is_ok_and(|policy| tools.iter().any(|(name, _)| policy.pins(name)))
            })
            .map(|agent| {
                if agent.name.is_empty() {
                    agent.agent_id
                } else {
                    agent.name
                }
            })
            .collect::<Vec<_>>();
        (!agents.is_empty()).then_some(Self { agents, tools })
    }

    /// The tools that match at least half of the query's words, best first.
    fn matching(&self, query: &[Vec<String>]) -> Vec<(i64, Found)> {
        let mut out: Vec<(i64, Found)> = self
            .tools
            .iter()
            .filter_map(|(name, description)| {
                let words: BTreeSet<String> = name_words(&format!("{name} {description}")).into_iter().collect();
                let held = query
                    .iter()
                    .filter(|forms| forms.iter().any(|form| words.contains(form)))
                    .count();
                (held > 0 && held * 2 >= query.len()).then(|| {
                    let found = Found {
                        status: Status::Agent,
                        head: name.clone(),
                        title: description.clone(),
                        why: format!("{} has it: the user switches to that agent", self.agents.join(" or ")),
                    };
                    (score(query, "", name, "", description), found)
                })
            })
            .collect();
        out.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        out
    }
}

/// The places of a list kept for results the agent may not use that match better than every one it may.
const BETTER_PLACES: usize = 3;

/// The best `places` of what is done elsewhere, in rank order, with one at least for the best of `of_agents`, the tools of
/// other agents: many screens have a tool named by one of the words, and which agent to switch to is no such match.
fn shared(mut of_agents: Vec<(i64, Found)>, of_screens: Vec<(i64, Found)>, places: usize) -> Vec<(i64, Found)> {
    let rank = |found: &mut Vec<(i64, Found)>| found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    rank(&mut of_agents);
    let kept = (places > 0 && !of_agents.is_empty()).then(|| of_agents.remove(0));
    let mut others = of_agents;
    others.extend(of_screens);
    rank(&mut others);
    others.truncate(places - usize::from(kept.is_some()));
    others.extend(kept);
    rank(&mut others);
    others
}

/// The best `limit` of `found` (each with its score, in rank order): those the agent may use first, but with up to
/// [`BETTER_PLACES`] places for others that score higher than all of them. A service named by the words asked for is
/// then told of, though many usable ones match one word each.
fn best_of(found: Vec<(i64, Found)>, limit: usize) -> Vec<Found> {
    let usable = |found: &Found| found.status <= Status::Approval;
    let best_usable = found
        .iter()
        .filter(|(_, found)| usable(found))
        .map(|(score, _)| *score)
        .max()
        .unwrap_or(0);
    let mut better: Vec<usize> = (0..found.len())
        .filter(|at| !usable(&found[*at].1) && found[*at].0 > best_usable)
        .collect();
    better.sort_by_key(|at| std::cmp::Reverse(found[*at].0));
    better.truncate(BETTER_PLACES.min(limit.saturating_sub(1)));
    let mut others: Vec<usize> = (0..found.len()).filter(|at| !better.contains(at)).collect();
    others.sort_by_key(|at| found[*at].1.status);
    others.truncate(limit - better.len().min(limit));
    found
        .into_iter()
        .enumerate()
        .filter(|(at, _)| better.contains(at) || others.contains(at))
        .map(|(_, (_, found))| found)
        .collect()
}

/// A catalog entry's status for this run and why: the user turned it off; the agent may not run it; the user may not
/// (turned off by the narrowing, or what grants it); else ready for a read, approval for a write.
pub fn entry_status(entry: &Entry) -> (Status, String) {
    let held = withhold::withheld();
    let tool_off = entry.refusal_kind() == Some(catalog::RefusalKind::TurnedOff)
        || held.as_ref().is_some_and(|held| held.tools.contains(&entry.name));
    if tool_off {
        return (
            Status::Off,
            format!("the tool {} turned off in Assist settings", entry.name),
        );
    }
    if !entry.allowed {
        return (
            Status::Agent,
            entry
                .refusal
                .clone()
                .unwrap_or_else(|| "this agent may not run it".to_string()),
        );
    }
    if let Some(service) = entry.service_name() {
        // asked and not used: looking records no failure row
        let checked = ToolService::of(service).and_then(|service| catalog::user_may_permitted(&service));
        if let Err(error) = checked {
            let (status, why) = user_refusal(&error);
            return (status, why);
        }
    }
    match entry.classification {
        Classification::Read => (Status::Ready, String::new()),
        Classification::Write => (Status::Approval, String::new()),
        other => (Status::Approval, other.as_str().to_string()),
    }
}

/// What a refusal of the user's own check says: off with what was turned off, a deny that applies, else what would
/// grant the artifact it names.
fn user_refusal(error: &Error) -> (Status, String) {
    let message = error.message();
    if let Some((before, _)) = message.split_once(OFF_MARK) {
        let what = before
            .rsplit_once("the user turned off ")
            .map_or("an authorization", |(_, what)| what);
        return (Status::Off, format!("{what} turned off in Assist settings"));
    }
    if message.contains(DENY_MARK) {
        return Access::Denied("a deny record applies to the user".to_string()).status();
    }
    let Some(denied) = error.denied() else {
        return (Status::Needs, "the user lacks access".to_string());
    };
    let refusal = PathRefusal {
        artifact_type: denied.artifact_type.clone(),
        name: denied.name.clone(),
        action: denied.action.clone(),
        denied_by_record: false,
    };
    needs(&refusal, &[]).status()
}

/// What an entry does, in one line.
fn entry_title(entry: &Entry) -> String {
    let what = if entry.description.is_empty() {
        &entry.title
    } else {
        &entry.description
    };
    what.split(['\n', '\r']).next().unwrap_or_default().trim().to_string()
}

/// [`entry_status`], with an approval the agent's policy runs without asking said so.
fn entry_status_for(entry: &Entry, judge: &Judge<'_>) -> (Status, String) {
    let (status, why) = entry_status(entry);
    if status == Status::Approval && judge.runs_writes(&entry.name, entry.classification) {
        let why = if why.is_empty() {
            POLICY_RUNS.to_string()
        } else {
            format!("{why}; {POLICY_RUNS}")
        };
        return (status, why);
    }
    (status, why)
}

/// `discover what=services`: the catalog's matches with their status (the best 3×limit judged), then the defined
/// services no exposure offers that match the words, the development tools another agent has (`dev`) and the tools of
/// screens (`screens`).
pub(super) fn services_text(
    catalog: &Catalog,
    judge: &Judge<'_>,
    dev: Option<&DevTools>,
    screens: Option<&Search<'_>>,
    text: &str,
    limit: usize,
) -> String {
    // a person's word for a change matches the verb services are named by (edit is update); find_tools and its
    // count of what more matched keep the words as given
    let text = &with_verbs(text);
    let query = query_with_reads(text);
    let whole = text.trim().to_lowercase();
    let matched = ranked_entries(catalog, &query, &whole);
    let mut total = matched.len();
    let mut scored: Vec<(i64, Found)> = matched
        .into_iter()
        .take(limit * 3)
        .map(|(score, entry)| {
            let (status, why) = entry_status_for(entry, judge);
            let found = Found {
                status,
                head: entry.name.clone(),
                title: entry_title(entry),
                why,
            };
            (score, found)
        })
        .collect();
    let mut elsewhere = Vec::new();
    if !query.is_empty() {
        let offered: BTreeSet<&str> = catalog.entries.iter().filter_map(Entry::service_name).collect();
        let mut others: Vec<(i64, String)> = moqui_core::service::info::known_service_names()
            .into_iter()
            .filter(|name| !offered.contains(name.as_str()))
            .filter_map(|name| {
                let found = score(&query, &whole, &name, "", "");
                (found > 0).then_some((found, name))
            })
            .collect();
        others.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
        total += others.len();
        scored.extend(others.into_iter().take(limit).map(|(score, name)| {
            let found = Found {
                status: Status::NotOffered,
                head: name,
                title: String::new(),
                why: String::new(),
            };
            (score, found)
        }));
        // the tool that does it, in another agent, is the answer rather than one more match: it keeps its place
        let of_agents = dev.map(|dev| dev.matching(&query)).unwrap_or_default();
        let of_screens: Vec<(i64, Found)> = screens
            .map(|screens| screens.matching(text, BETTER_PLACES, |name| catalog.get(name).is_some()))
            .unwrap_or_default()
            .into_iter()
            .map(|found| {
                let line = Found {
                    status: entry_status_for(&found.entry, judge).0,
                    head: found.entry.name.clone(),
                    title: entry_title(&found.entry).trim_end_matches('.').to_string(),
                    why: format!("a tool of {}: screen go there first", found.paths.join(", ")),
                };
                (found.score, line)
            })
            .collect();
        total += of_agents.len() + of_screens.len();
        elsewhere = shared(of_agents, of_screens, BETTER_PLACES.min(limit.saturating_sub(1)));
    }
    let mut found = best_of(scored, limit - elsewhere.len());
    found.extend(elsewhere.into_iter().map(|(_, found)| found));
    if found.is_empty() {
        return format!("No service matches \"{text}\". Try other words, or discover screens.");
    }
    let header = if text.is_empty() {
        "Services".to_string()
    } else {
        format!("Services for \"{text}\"")
    };
    listing(
        &header,
        found,
        total,
        limit,
        "Next: describe_tools with the names you need, then run_tool.",
    )
}

// ---- REST ----

/// `discover what=rest`: the REST operations that match the words (under a path), each with the catalog tool that
/// runs its service and that tool's status, or for an operation the agent cannot run, whether the user may call it.
pub(crate) fn rest_text(catalog: &Catalog, judge: &Judge<'_>, text: &str, under: &str, limit: usize) -> String {
    let operations = match moqui_core::service::rest_operations() {
        Ok(operations) => operations,
        Err(error) => return format!("The REST operations could not be read: {error}"),
    };
    let under = under
        .strip_prefix("/rest/s1")
        .or_else(|| under.strip_prefix("/rest"))
        .unwrap_or(under);
    let query = query_of(text);
    let whole = text.trim().to_lowercase();
    let mut scored: Vec<(i64, usize)> = Vec::new();
    for (at, operation) in operations.iter().enumerate() {
        if !rest_under(&operation.path, under) {
            continue;
        }
        if query.is_empty() {
            scored.push((0, at));
            continue;
        }
        let name = format!("{} {}", operation.path, operation.runs.name());
        let found = score(&query, &whole, &name, &operation.description, "");
        if found > 0 {
            scored.push((found, at));
        }
    }
    scored.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    if scored.is_empty() {
        return format!("No REST operation matches \"{text}\". Try other words, or discover services.");
    }
    let total = scored.len();
    let mut found = Vec::new();
    for (_, at) in scored.into_iter().take(limit * 3) {
        let operation = &operations[at];
        let tool = operation
            .runs
            .service_name()
            .and_then(|service| catalog.get(&service))
            .filter(|entry| entry.service_name().is_some());
        let (status, why) = match tool {
            Some(entry) => {
                let (status, why) = entry_status_for(entry, judge);
                let runs = format!("the agent runs it as tool {}", entry.name);
                (status, if why.is_empty() { runs } else { format!("{why}; {runs}") })
            }
            None => {
                let decide = || moqui_core::service::rest_operation_decision(&operation.path, &operation.method);
                let access = match decide() {
                    Ok(PathDecision::Permitted) => Access::Permitted,
                    Ok(PathDecision::Refused(refusal)) => {
                        refused_access(&refusal, &rest_above(&operation.path), || {
                            matches!(decide(), Ok(PathDecision::Permitted))
                        })
                    }
                    Err(error) => {
                        tracing::debug!("REST {} {} not judged: {error}", operation.method, operation.path);
                        continue;
                    }
                };
                let only = "REST only: a client calls it, not the agent";
                match access.status() {
                    (Status::Ready, _) => (Status::NotOffered, only.to_string()),
                    (status, why) => (status, format!("{why}; {only}")),
                }
            }
        };
        found.push(Found {
            status,
            head: format!("{} /rest/s1{}", operation.method.to_ascii_uppercase(), operation.path),
            title: operation.description.clone(),
            why,
        });
    }
    let header = if text.is_empty() {
        "REST operations".to_string()
    } else {
        format!("REST operations for \"{text}\"")
    };
    listing(&header, found, total, limit, "")
}

/// Whether the operation at `path` (its ids as `{name}`) is at or under `under` (below `/rest/s1`, its ids as `{name}`
/// or as values): segment by segment, a `{name}` of the path takes any value.
fn rest_under(path: &str, under: &str) -> bool {
    let mut path = path.split('/').filter(|part| !part.is_empty());
    for wanted in under.split('/').filter(|part| !part.is_empty()) {
        match path.next() {
            Some(part) if part == wanted || (part.starts_with('{') && part.ends_with('}')) => {}
            _ => return false,
        }
    }
    true
}

/// The resources above a REST path, nearest first.
fn rest_above(path: &str) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut rest = path;
    while let Some((parent, _)) = rest.rsplit_once('/') {
        if parent.is_empty() {
            break;
        }
        out.push(("AT_REST_PATH".to_string(), parent.to_string()));
        rest = parent;
    }
    out
}

// ---- screens and actions ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Screens,
    Actions,
}

/// A transition's name as words: `createPartyRole` is "Create party role".
fn humanized(name: &str) -> String {
    let words = name_words(name).join(" ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => words,
    }
}

/// Where a screen search looks: the root, the top of the index (`/apps`) and the path prefix under it.
pub(crate) struct Place<'a> {
    pub root: &'a str,
    pub top: &'a str,
    pub under: &'a str,
}

impl<'a> Place<'a> {
    /// All the agent's screens.
    pub fn apps(root: &'a str) -> Self {
        Self {
            root,
            top: APPS,
            under: "",
        }
    }

    /// Whether `path` is at or below the prefix.
    pub fn within(&self, path: &str) -> bool {
        self.under.is_empty() || path == self.under || path.starts_with(&format!("{}/", self.under))
    }
}

/// The user's groups, for the screens whose subscreens items are limited to some.
pub(super) struct Reach(Option<std::sync::Arc<std::collections::HashSet<String>>>);

impl Reach {
    pub fn now() -> Self {
        Self(moqui_core::user::current_user_groups().ok())
    }

    /// Whether the user is in every one of `groups`, those the items of a screen's path are limited to.
    pub fn to(&self, groups: &[String]) -> bool {
        groups.is_empty()
            || self
                .0
                .as_ref()
                .is_some_and(|mine| groups.iter().all(|group| mine.contains(group)))
    }
}

/// The tools of the screens the current user may open, each with the title of its screen, the first of a name.
pub(crate) fn screen_tools(
    factory: &std::sync::Arc<ExecutionContextFactory>,
) -> Vec<(moqui_core::screen::index::IndexedTool, String)> {
    let root = crate::screen::root_screen(factory);
    let index = match moqui_core::screen::index::screen_index(factory, &root, APPS) {
        Ok(index) => index,
        Err(error) => {
            tracing::error!("the tools of the screens could not be read: {error}");
            return Vec::new();
        }
    };
    let reach = Reach::now();
    let mut out: Vec<(moqui_core::screen::index::IndexedTool, String)> = Vec::new();
    for screen in index.screens.iter().filter(|screen| !screen.tools.is_empty()) {
        let opens = || matches!(path_access(factory, &root, &screen.path), Ok(Access::Permitted));
        if !reach.to(&screen.user_groups) || !opens() {
            continue;
        }
        for tool in &screen.tools {
            if !out.iter().any(|(known, _)| known.name == tool.name) {
                out.push((tool.clone(), screen.title.clone()));
            }
        }
    }
    out
}

/// `discover what=screens|actions`: the screens (or the transitions that run something) of the index under the top,
/// ranked by `text` as `search` ranks screens, the best 3×limit judged. A screen behind a subscreens item limited to
/// a user group the user is not in is left out, as a render refuses it and the menu hides it.
fn screens_text(
    factory: &std::sync::Arc<ExecutionContextFactory>,
    place: &Place<'_>,
    judge: &Judge<'_>,
    kind: Kind,
    text: &str,
    limit: usize,
) -> String {
    let index = match moqui_core::screen::index::screen_index(factory, place.root, place.top) {
        Ok(index) => index,
        Err(error) => {
            tracing::error!("the screen index for discover could not be built: {error}");
            return "The screens could not be read now.".to_string();
        }
    };
    let under = place.under;
    let within = |path: &str| place.within(path);
    let reach = Reach::now();
    // each entry, and for an action the screen and transition it is
    let mut entries: Vec<ShellEntry> = Vec::new();
    let mut targets: HashMap<String, (usize, Option<usize>)> = HashMap::new();
    for (at, screen) in index.screens.iter().enumerate() {
        if !reach.to(&screen.user_groups) {
            continue;
        }
        match kind {
            Kind::Screens => {
                // with no words, the menu's screens; with words, any
                if !within(&screen.path) || (text.is_empty() && !screen.in_menu) {
                    continue;
                }
                targets.insert(screen.path.clone(), (at, None));
                entries.push(ShellEntry {
                    title: screen.title.clone(),
                    trail: screen.trail.clone(),
                    path: screen.path.clone(),
                });
            }
            Kind::Actions => {
                for (number, transition) in screen.transitions.iter().enumerate() {
                    let path = format!("{}/{}", screen.path.trim_end_matches('/'), transition.name);
                    if !within(&path) || targets.contains_key(&path) {
                        continue;
                    }
                    targets.insert(path.clone(), (at, Some(number)));
                    let trail: Vec<&str> = [screen.trail.as_str(), screen.title.as_str()]
                        .into_iter()
                        .filter(|part| !part.is_empty())
                        .collect();
                    entries.push(ShellEntry {
                        title: humanized(&transition.name),
                        trail: trail.join(" › "),
                        path,
                    });
                }
            }
        }
    }
    let mut ranked: Vec<String> = if text.is_empty() {
        entries.iter().map(|entry| entry.path.clone()).collect()
    } else {
        let aliases = SkillIndex::with_aliases(factory);
        // an action is named by its transition's verb: "edit the description" finds updateUserGroup
        let text = if kind == Kind::Actions {
            with_verbs(text)
        } else {
            text.to_string()
        };
        let mut hits = super::search::rank(&entries, &text, &aliases);
        if hits.is_empty() {
            hits = super::search::closest(&entries, &text, &aliases);
        }
        hits.into_iter().map(|hit| hit.path).collect()
    };
    // a screen whose own tools are what was asked for keeps a place though its title says nothing of it
    let tools = (kind == Kind::Screens)
        .then(|| Search::of(judge, factory, Place { ..*place }))
        .flatten();
    if let Some(tools) = tools.as_ref().filter(|_| !text.is_empty()) {
        for found in tools.matching(text, BETTER_PLACES, |_| false) {
            for path in found.paths {
                if !ranked.iter().take(limit).any(|known| *known == path) {
                    ranked.retain(|known| *known != path);
                    ranked.insert(ranked.len().min(limit.saturating_sub(BETTER_PLACES)), path);
                }
            }
        }
    }
    let label = if kind == Kind::Actions { "Actions" } else { "Screens" };
    if ranked.is_empty() {
        return format!(
            "No {} match \"{text}\"{}. Try other words, or discover services.",
            label.to_lowercase(),
            under_words(under)
        );
    }
    // the tool that would use them, once for all
    let tool_refused = match kind {
        Kind::Screens => judge.screens_refused(),
        Kind::Actions => judge.actions_refused(),
    };
    let policy_runs = judge.runs_writes(SCREEN_TOOL, Classification::Write);
    let total = ranked.len();
    let mut found = Vec::new();
    for path in ranked.into_iter().take(limit * 3) {
        let Some(&(at, transition)) = targets.get(&path) else {
            continue;
        };
        let screen = &index.screens[at];
        let transition = transition.and_then(|number| screen.transitions.get(number));
        let (status, why) = if let Some((status, why)) = &tool_refused {
            (*status, why.clone())
        } else if let Some(refused) = transition
            .filter(|transition| transition.writes)
            .and_then(|transition| judge.refuses_write(&screen.location, &transition.name, &transition.authz_action))
        {
            (Status::Agent, refused)
        } else {
            match path_access(factory, place.root, &path) {
                Ok(Access::Permitted) if transition.is_some_and(|transition| transition.writes) => {
                    let why = if policy_runs { POLICY_RUNS } else { "" };
                    (Status::Approval, why.to_string())
                }
                Ok(access) => access.status(),
                Err(error) => {
                    tracing::debug!("discover could not judge {path}: {error}");
                    continue;
                }
            }
        };
        // usable through another grant while one the user turned off covers it too: an authorization turned off is that
        // one grant, so say which, lest the model take the screen to be off
        let why = match (status <= Status::Approval)
            .then(|| also_off(factory, place.root, &path))
            .flatten()
        {
            Some(note) if why.is_empty() => note,
            Some(note) => format!("{why}; {note}"),
            None => why,
        };
        // what it has for an agent, which a go there describes
        let own = (tools.as_ref())
            .filter(|_| status == Status::Ready && !screen.tools.is_empty())
            .map(|tools| tools.of_screen(&path))
            .unwrap_or_default();
        let why = if own.is_empty() {
            why
        } else {
            let names: Vec<&str> = own.iter().map(|entry| entry.name.as_str()).collect();
            let has = format!("tools: {}", names.join(", "));
            if why.is_empty() {
                has
            } else {
                format!("{has}; {why}")
            }
        };
        let title = match transition {
            Some(transition) => format!("{} on {}", humanized(&transition.name), screen.title),
            None if screen.trail.is_empty() => screen.title.clone(),
            None => format!("{} ({})", screen.title, screen.trail),
        };
        found.push(Found {
            status,
            head: path,
            title,
            why,
        });
    }
    let header = if text.is_empty() {
        format!("{label}{}", under_words(under))
    } else {
        format!("{label} for \"{text}\"{}", under_words(under))
    };
    let next = match kind {
        Kind::Screens if judge.usable(SCREEN_TOOL) => "Open one with screen go=<path>.",
        Kind::Screens => "Read a screen's list with data path=<path>.",
        Kind::Actions => "Run one on its screen: screen go=<its screen>, then do its button.",
    };
    listing(&header, found, total, limit, next)
}

fn under_words(under: &str) -> String {
    if under.is_empty() {
        String::new()
    } else {
        format!(" under {under}")
    }
}

// ---- summary ----

/// What becomes of the agent's writes, by its tool policy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Writes {
    /// Each waits for the user's approval.
    #[default]
    Ask,
    /// The policy runs them without asking (a background agent's).
    Policy,
    /// The policy offers no write.
    Never,
}

/// What a summary says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SummaryParts {
    /// The titles of the apps the user may open.
    pub apps: Vec<String>,
    /// The names of the tools on in this run.
    pub tools: Vec<String>,
    /// What becomes of a write: the agent's tool policy for a screen's save.
    pub writes: Writes,
    /// How many service and connected tools the agent and the user may run.
    pub usable_services: usize,
    /// What the user turned off for agents, by name.
    pub off: Vec<String>,
    /// The user's groups that grant permissions, by description (`Administrators (full access)`), `ALL_USERS` left out.
    pub groups: Vec<String>,
    /// The user's capability bundles, with their kinds (`Sales (view, edit)`).
    pub bundles: Vec<String>,
    /// Whether an authorization is among what is turned off: what another of the user's grants opens stays usable.
    pub authz_off: bool,
    /// The agents that have the development tools, when this one has not and the user may use them.
    pub dev_agents: Vec<String>,
}

/// The parts of the run's summary: the shell's apps, the offered tools without those turned off, the catalog's usable
/// entries, the narrowing by name and the bundles of the user's permissions.
fn summary_parts(ctx: &TurnContext<'_>, judge: &Judge<'_>, catalog: &Catalog, dev: Option<DevTools>) -> SummaryParts {
    let held = withhold::withheld();
    let apps = apps::shell_entries(ctx)
        .screens
        .into_iter()
        .filter(|entry| entry.trail.is_empty())
        .map(|entry| entry.title)
        .collect();
    let tools = judge
        .offered
        .iter()
        .filter(|name| !judge.tools_off.contains(*name))
        .cloned()
        .collect();
    let rule = judge.policy.rule_as(SCREEN_TOOL, Classification::Write);
    let writes = if !rule.offered {
        Writes::Never
    } else if judge.runs_writes(SCREEN_TOOL, Classification::Write) {
        Writes::Policy
    } else {
        Writes::Ask
    };
    let usable_services = catalog
        .entries
        .iter()
        .filter(|entry| entry_status(entry).0 <= Status::Approval)
        .count();
    let permissions = withhold::held_permissions(&ctx.user.user_id).unwrap_or_else(|error| {
        tracing::error!("the permissions of {} could not be read: {error}", ctx.user.user_id);
        Vec::new()
    });
    let mut off = Vec::new();
    if let Some(held) = &held {
        for id in &held.permissions {
            let description = permissions
                .iter()
                .find(|permission| &permission.id == id)
                .map(|permission| permission.description.trim())
                .filter(|description| !description.is_empty());
            off.push(match description {
                Some(description) => format!("permission {id} ({description})"),
                None => format!("permission {id}"),
            });
        }
        if !held.artifact_groups.is_empty() {
            let authorizations = withhold::held_authorizations(&ctx.user.user_id).unwrap_or_default();
            for id in &held.artifact_groups {
                let description = authorizations
                    .iter()
                    .find(|authz| &authz.artifact_group_id == id)
                    .map(|authz| authz.description.trim())
                    .filter(|description| !description.is_empty());
                off.push(format!("authorization \"{}\"", description.unwrap_or(id)));
            }
        }
        off.extend(held.tools.iter().map(|tool| format!("tool {tool}")));
    }
    SummaryParts {
        apps,
        tools,
        writes,
        usable_services,
        off,
        groups: groups_of(&permissions),
        bundles: bundles_of(&permissions),
        dev_agents: dev.map(|dev| dev.agents).unwrap_or_default(),
        authz_off: held.as_ref().is_some_and(|held| !held.artifact_groups.is_empty()),
    }
}

/// The groups that grant the user's permissions, each once by its description (else its id), `ALL_USERS` left out.
fn groups_of(permissions: &[withhold::HeldPermission]) -> Vec<String> {
    let mut groups = BTreeSet::new();
    for group in permissions.iter().flat_map(|permission| &permission.groups) {
        if group.user_group_id == "ALL_USERS" {
            continue;
        }
        let description = group.description.trim();
        groups.insert(if description.is_empty() {
            group.user_group_id.clone()
        } else {
            description.to_string()
        });
    }
    groups.into_iter().collect()
}

/// The capability bundles of the user's permissions, each once with its kinds: `Sales (view, edit)`.
fn bundles_of(permissions: &[withhold::HeldPermission]) -> Vec<String> {
    let mut kinds: BTreeMap<String, BTreeSet<&'static str>> = BTreeMap::new();
    for permission in permissions {
        let Some(bundle) = &permission.bundle else {
            continue;
        };
        let name = [bundle.description.trim(), bundle.app_name.trim()]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or(&bundle.user_group_id)
            .to_string();
        let kind = match bundle.kind_enum_id.as_str() {
            "CpkView" => Some("view"),
            "CpkEdit" => Some("edit"),
            "CpkExport" => Some("export"),
            "CpkSensitive" => Some("sensitive"),
            _ => None,
        };
        kinds.entry(name).or_default().extend(kind);
    }
    kinds
        .into_iter()
        .map(|(name, kinds)| {
            if kinds.is_empty() {
                name
            } else {
                format!("{name} ({})", kinds.into_iter().collect::<Vec<_>>().join(", "))
            }
        })
        .collect()
}

/// A list within `max` characters, with how many more were left out.
fn capped_list(items: &[String], max: usize) -> String {
    let mut out = String::new();
    for (at, item) in items.iter().enumerate() {
        let piece = if out.is_empty() {
            item.clone()
        } else {
            format!(", {item}")
        };
        if out.chars().count() + piece.chars().count() > max {
            return format!("{out} and {} more", items.len() - at);
        }
        out.push_str(&piece);
    }
    out
}

/// `discover what=summary`, within [`SUMMARY_CAP`] characters.
pub fn summary_text(parts: &SummaryParts) -> String {
    let mut lines = Vec::new();
    lines.push(if parts.apps.is_empty() {
        "Apps: none the user may open was found.".to_string()
    } else {
        format!("Apps the user may open: {}.", capped_list(&parts.apps, 300))
    });
    lines.push(format!("Tools on: {}.", capped_list(&parts.tools, 200)));
    lines.push(format!(
        "Service tools usable: {} (find_tools by words; discover services shows the rest).",
        parts.usable_services
    ));
    lines.push(
        match parts.writes {
            Writes::Ask => {
                "Reads run now; every write (a save, a service that changes data) waits for the user's approval."
            }
            Writes::Policy => "Reads run now; this agent's policy runs its writes without asking the user.",
            Writes::Never => "Reads run now; this agent may not write.",
        }
        .to_string(),
    );
    if parts.off.is_empty() {
        lines.push("Nothing is turned off for agents in Assist settings.".to_string());
    } else {
        lines.push(format!(
            "Turned off for agents in Assist settings (the user can turn them back on there): {}.",
            capped_list(&parts.off, 220)
        ));
        if parts.authz_off {
            lines.push(
                "An authorization turned off is that one grant: what another of the user's grants opens stays usable \
                 (discover says ready)."
                    .to_string(),
            );
        }
    }
    if !parts.groups.is_empty() {
        lines.push(format!("The user's groups: {}.", capped_list(&parts.groups, 160)));
    }
    if !parts.bundles.is_empty() {
        lines.push(format!(
            "Capability bundles held (a part of what the groups grant): {}.",
            capped_list(&parts.bundles, 160)
        ));
    }
    if !parts.dev_agents.is_empty() {
        lines.push(format!(
            "Workspace files and code: {} has the tools that read and change them; the user switches to that agent.",
            parts.dev_agents.join(" or ")
        ));
    }
    lines.push("Find more: discover what=screens|actions|services|rest with text.".to_string());
    let text = lines.join("\n");
    if text.chars().count() <= SUMMARY_CAP {
        return text;
    }
    let mut kept: String = text.chars().take(SUMMARY_CAP - 1).collect();
    kept.push('…');
    kept
}

#[cfg(test)]
#[path = "discover_tests.rs"]
mod tests;
