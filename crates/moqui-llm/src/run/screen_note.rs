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
//! How the agent learns of the tools a screen defines for it ([`moqui_core::screen::agent_tools`]): a block with the
//! screen's few words of skill and each tool with its parameters, so it calls `run_tool` with no look at the catalog.
//!
//! The block is told where the agent comes to the screen. For the user's page it is a note after their message, stored as
//! a mode's is ([`super::mode_note`]), and for a `go` of the agent's own it ends the answer ([`on_go`]). It is told once for
//! a screen in a conversation: later messages from there, and later `go`s, have one line with the names. Each carries its
//! mark in the metadata key [`TOOLS`], so what is still sent says what was told. Nothing sent before is changed, and a
//! compaction that took the block of the user's page or of the agent's own out has it told again at the end
//! ([`ScreenNotes::after_compaction`]).
//!
//! It names only what the user may run, the agent's policy and role offer and the user did not turn off for agents. The
//! words and the tools are those of a loaded component's files, so they are told as the server's own.

use std::collections::BTreeSet;
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_core::screen::agent_tools::{AgentSkill, ScreenTools, MAX_CHARACTERS, MAX_TOOLS};
use moqui_lib::error::Error;
use serde_json::{json, Value as Json};

use super::context::TurnContext;
use super::{mode_note, quietly, Holder, RunRow};
use crate::prompt::{one_line, Surface};
use crate::run::AgentDef;
use crate::skills::{content_hash, Audience, SkillIndex};
use crate::tools::catalog::{parameter_text, Catalog, Entry, Target};
use crate::tools::screen_tool::{self, ScreenBinding};
use crate::tools::title::without_secrets;
use crate::tools::{lazy, ToolPolicy};
use crate::window::{self, History};

/// The metadata key of what a message told of a screen's tools: `{path, block, message}`, `block` the hash of the block it
/// has (none for a line) and `message` the user's message it is a note of.
pub(crate) const TOOLS: &str = "screenTools";
/// The metadata key of the page a user's message was sent from, a [`ScreenBinding`].
pub(crate) const PAGE: &str = "page";
/// The tool that loads a skill.
const SKILL_TOOL: &str = "skill";

/// The most characters of a parameter's description.
const PARAMETER_CHARS: usize = 400;
/// The most characters of a page in the block's opening tag.
const PAGE_CHARS: usize = 600;

const INTRO: &str =
    "This screen has tools for you. Run one with run_tool, with its name and the parameters as they are \
here: without its screen it works on the page you were told of last. A write may ask the user first.";
/// The same for an MCP client, whose calls have no conversation that keeps the page.
const INTRO_MCP: &str =
    "This screen has tools for you. Run one with run_tool, with its name, the parameters as they are \
here and this page in screen. A write may ask the user first.";

/// What is told of a page's tools, and the mark that its message keeps under [`TOOLS`].
#[derive(Clone, Debug, PartialEq)]
pub struct Told {
    pub text: String,
    pub mark: Json,
}

/// Whose agent is told, and what it may use.
pub(crate) struct ScreenNotes<'a> {
    pub factory: &'a Arc<ExecutionContextFactory>,
    pub facade: &'a EntityFacade,
    pub conversation_id: Option<&'a str>,
    pub user_id: &'a str,
    pub agent: &'a AgentDef,
    pub surface: Surface,
    pub policy: &'a ToolPolicy,
    /// The tools of its list that it may call now.
    pub usable: BTreeSet<String>,
}

/// The tools of a page, as they are told.
struct Offered {
    page: ScreenBinding,
    /// The page as it is told: without the parameters whose values are secret.
    url: String,
    /// The names of the parameters the tools declare.
    takes: BTreeSet<String>,
    title: String,
    names: Vec<String>,
    intro: &'static str,
    body: String,
}

impl Offered {
    /// The block, or a line when what is still sent (`marks`) has the same block.
    fn told(&self, marks: &[&Json], message_id: Option<&str>) -> Told {
        let hash = self.hash();
        let known = self.known(marks);
        let mut mark = json!({"path": self.page.path});
        if !known {
            mark["block"] = json!(hash);
        }
        if let Some(message_id) = message_id {
            mark["message"] = json!(message_id);
        }
        // a page comes from a browser: its path and its query are encoded, and on one line
        let page = one_line(&self.url, PAGE_CHARS);
        let text = if known {
            format!(
                "<screen-tools screen=\"{page}\">{}: as described before, with run_tool, on this page</screen-tools>",
                self.names.join(", ")
            )
        } else {
            format!(
                "<screen-tools screen=\"{page}\" title=\"{}\">\n{}\n\n{}\n</screen-tools>",
                one_line(&self.title, 80).replace('"', "'"),
                self.intro,
                self.body
            )
        };
        mark["length"] = json!(text.len());
        Told { text, mark }
    }

    fn known(&self, marks: &[&Json]) -> bool {
        let hash = self.hash();
        marks
            .iter()
            .any(|mark| mark["path"] == self.page.path.as_str() && mark["block"] == hash.as_str())
    }

    fn hash(&self) -> String {
        content_hash(&self.body).chars().take(16).collect()
    }
}

/// The length of what a tool result's metadata says it told, in bytes at the end of its text.
pub(crate) fn told_length(metadata: &serde_json::Map<String, Json>) -> usize {
    let length = metadata.get(TOOLS).and_then(|mark| mark["length"].as_u64());
    length.and_then(|length| usize::try_from(length).ok()).unwrap_or(0)
}

/// What the messages still sent told of screens' tools: not those summarized, nor a result sent as its digest.
fn marks(history: &History) -> Vec<&Json> {
    history
        .entries
        .iter()
        .filter(|entry| !entry.compacted && entry.digest.is_none())
        .filter_map(|entry| entry.metadata.get(TOOLS))
        .collect()
}

impl ScreenNotes<'_> {
    /// The tools of `page` for this user and agent; None when there is none, or the page cannot be read.
    fn offered(&self, page: &ScreenBinding) -> Option<Offered> {
        // the user's page may be one its own screen may not be at (`screenPaths`)
        if !self.agent.may_be_at(&page.path) {
            return None;
        }
        let screen = match page.tools(self.factory) {
            Ok(screen) => screen,
            Err(error) => {
                tracing::debug!("the tools of the page {} are not told: {}", page.url(), error.message());
                return None;
            }
        };
        if screen.tools.is_empty() || !self.usable.contains(lazy::RUN) {
            return None;
        }
        let entries: Vec<Entry> = Catalog::default()
            .with_screens(self.factory, [page], self.policy, &self.agent.role_groups())
            .entries
            .into_iter()
            .filter(|entry| entry.allowed)
            .collect();
        // in the screen's order, which the catalog does not keep
        let tools: Vec<&Entry> = screen
            .tools
            .iter()
            .filter_map(|tool| entries.iter().find(|entry| entry.name == tool.name))
            .collect();
        if tools.is_empty() {
            return None;
        }
        let file = screen
            .skill
            .as_ref()
            .and_then(|skill| skill.skill.as_deref())
            .filter(|name| self.usable.contains(SKILL_TOOL) && self.has_skill(name));
        Some(Offered {
            page: page.clone(),
            url: self.shown_url(page, &screen),
            takes: screen.parameters,
            title: screen.title,
            names: tools.iter().map(|entry| entry.name.clone()).collect(),
            intro: match self.surface {
                Surface::Mcp => INTRO_MCP,
                _ => INTRO,
            },
            body: body(screen.skill.as_ref(), file, &tools),
        })
    }

    /// The page's URL without the parameters whose value is shaped like a secret, or whose name is a secret's when neither the
    /// screen nor its tools declare it.
    fn shown_url(&self, page: &ScreenBinding, screen: &ScreenTools) -> String {
        let llm = crate::facade(self.factory);
        let keys = &llm.conf().content_log.redact_keys;
        let mut shown = page.clone();
        shown.parameters.retain(|name, value| {
            let declared = screen.parameters.contains(name) || screen.screen_parameters.contains(name);
            (declared || !crate::assist::state::secret_field(name, keys)) && without_secrets(value, keys) == *value
        });
        shown.url()
    }

    /// Whether the agent may load the skill `name` here.
    fn has_skill(&self, name: &str) -> bool {
        let audience = Audience {
            user_id: Some(self.user_id),
            agent_id: Some(&self.agent.agent_id),
            surface: Some(self.surface),
        };
        SkillIndex::for_audience(self.factory, self.facade, &audience)
            .get(name)
            .is_some()
    }

    /// Keep that the conversation's agent is told of the page now, for a call that names none.
    fn offer(&self, offered: &Offered) -> Result<(), Error> {
        match self.conversation_id {
            Some(id) => screen_tool::offer(
                self.facade,
                id,
                &offered.page,
                offered.names.clone(),
                offered.takes.clone(),
            ),
            None => Ok(()),
        }
    }

    /// Tell the tools of the page that the newest message of the user's was sent from, as a note at the end of `history`,
    /// stored too. Out: whether there was something to tell. It is told once for a message, whatever step comes to it.
    ///
    /// # Errors
    ///
    /// Returns an error when it cannot be stored.
    pub(crate) fn tell(&self, history: &mut History, run: &RunRow, holder: &Holder) -> Result<bool, Error> {
        let Some((message_id, page)) = user_page(history) else {
            return Ok(false);
        };
        let of_message = |mark: &&Json| mark["message"] == message_id.as_str();
        if marks(history).iter().any(of_message) {
            return Ok(false);
        }
        let Some(offered) = self.offered(&page) else {
            return Ok(false);
        };
        let told = offered.told(&marks(history), Some(&message_id));
        self.offer(&offered)?;
        self.append(history, run, holder, told)?;
        Ok(true)
    }

    /// A compaction took blocks out: those of the user's page and of the page the agent's own screen is on are told again
    /// at the end of `history`, stored too. The page a call without one works on stays the one told last, so it stays last
    /// here: the pages are told in the order they were before, with a line for one whose block is still there.
    ///
    /// # Errors
    ///
    /// Returns an error when they cannot be stored.
    pub(crate) fn after_compaction(&self, history: &mut History, run: &RunRow, holder: &Holder) -> Result<(), Error> {
        let Some(id) = self.conversation_id else {
            return Ok(());
        };
        let offers = quietly(|| screen_tool::offered(self.facade, id))?;
        if offers.is_empty() {
            return Ok(());
        }
        let own = quietly(|| crate::screen::load_state(self.facade, id))?
            .and_then(|state| ScreenBinding::new(&state.path, &state.parameters));
        let pages: Vec<ScreenBinding> = user_page(history)
            .map(|(_, page)| page)
            .into_iter()
            .chain(own)
            .collect();
        let last = offers.len() - 1;
        let mut again = false;
        for (index, offer) in offers.iter().enumerate() {
            let here = pages.iter().any(|page| offer.binding.same(page, &offer.takes));
            if !here && !(again && index == last) {
                continue;
            }
            let Some(offered) = self.offered(&offer.binding) else {
                continue;
            };
            let marks = marks(history);
            if again || !offered.known(&marks) {
                let told = offered.told(&marks, None);
                self.append(history, run, holder, told)?;
                again = true;
            }
        }
        Ok(())
    }

    fn append(&self, history: &mut History, run: &RunRow, holder: &Holder, told: Told) -> Result<(), Error> {
        let metadata = serde_json::Map::from_iter([(TOOLS.to_string(), told.mark)]);
        mode_note::append(self.facade, run, holder, history, told.text, metadata)
    }
}

/// The newest message of the user's and the page it was sent from.
fn user_page(history: &History) -> Option<(String, ScreenBinding)> {
    let newest = history.user_turns().pop()?;
    let entry = &history.entries[newest];
    let page = serde_json::from_value(entry.metadata.get(PAGE)?.clone()).ok()?;
    Some((entry.message_id.clone(), page))
}

/// What the answer that came to `page` ends with, by a go (`went`) or a press: the tools of that screen, or their names when
/// the conversation has the block. None for a screen with no tools for this user and agent, and for the page told last while
/// the conversation has its block.
pub(crate) fn on_go(ctx: &TurnContext<'_>, page: &ScreenBinding, went: bool) -> Option<Box<Told>> {
    let factory = crate::tools::apps::factory().ok()?;
    // most screens have none: nothing else is read for them
    if page.tools(&factory).ok()?.tools.is_empty() {
        return None;
    }
    let facade = factory.entity()?;
    let policy = lazy::policy_of(ctx, &facade).ok()?;
    let role_groups = ctx.agent.role_groups();
    let judge = crate::tools::discover::Judge::of(ctx, &policy, &role_groups);
    let notes = ScreenNotes {
        factory: &factory,
        facade: &facade,
        conversation_id: ctx.run.map(|run| run.conversation_id.as_str()),
        user_id: &ctx.user.user_id,
        agent: ctx.agent,
        surface: ctx.surface,
        policy: &policy,
        usable: judge.offered.difference(&judge.tools_off).cloned().collect(),
    };
    let offered = notes.offered(page)?;
    let told = || -> Result<Option<Told>, Error> {
        let Some(id) = notes.conversation_id else {
            return Ok(Some(offered.told(&[], None)));
        };
        let history = quietly(|| window::load(&facade, id))?;
        let marks = marks(&history);
        let before = quietly(|| screen_tool::offered(&facade, id))?;
        let last = before
            .last()
            .is_some_and(|offer| offer.binding.same(page, &offered.takes));
        // also for the page told last: its other parameters may be new
        notes.offer(&offered)?;
        // an MCP client's context is its own: no message of ours has the block, so a go there has it each time
        let lost = match ctx.surface {
            Surface::Mcp => went,
            _ => !offered.known(&marks),
        };
        Ok((!last || lost).then(|| offered.told(&marks, None)))
    };
    told()
        .map_err(|error| tracing::error!("the tools of the page {} could not be told: {error}", page.url()))
        .ok()
        .flatten()
        .map(Box::new)
}

/// The screen's words, then each tool: at most [`MAX_TOOLS`] of them and [`MAX_CHARACTERS`] in all, as `moqui check` holds a
/// screen to. Past that the words are cut to half and the last tools are left out, which the end says.
fn body(skill: Option<&AgentSkill>, file: Option<&str>, tools: &[&Entry]) -> String {
    let mut words = skill.map(|skill| skill.text.clone()).unwrap_or_default();
    let mut blocks: Vec<String> = tools.iter().take(MAX_TOOLS).map(|entry| tool_text(entry)).collect();
    let length = |text: &str| text.chars().count();
    let size = |words: &str, blocks: &[String]| length(words) + blocks.iter().map(|block| length(block)).sum::<usize>();
    if size(&words, &blocks) > MAX_CHARACTERS && length(&words) > MAX_CHARACTERS / 2 {
        words = words.chars().take(MAX_CHARACTERS / 2).collect();
        words.push_str(" … (cut)");
    }
    while size(&words, &blocks) > MAX_CHARACTERS {
        blocks.pop();
    }
    let left: Vec<&str> = tools[blocks.len()..].iter().map(|entry| entry.name.as_str()).collect();
    let mut parts = Vec::new();
    if !words.is_empty() {
        parts.push(words);
    }
    if let Some(file) = file {
        parts.push(format!(
            "The skill {file} has the rest: load it before longer work here."
        ));
    }
    parts.append(&mut blocks);
    if !left.is_empty() {
        parts.push(format!(
            "Not described here, for room: {}. describe_tools gives their parameters.",
            left.join(", ")
        ));
    }
    parts.join("\n\n")
}

/// A tool as the block has it: its name and class, what it does, and its parameters.
fn tool_text(entry: &Entry) -> String {
    let title = entry.title.trim().trim_end_matches('.');
    let what = match entry.description.trim() {
        "" => title.to_string(),
        description => format!("{title}. {description}"),
    };
    let mut lines = vec![format!("{} ({}): {what}", entry.name, entry.class_word())];
    if let Target::ScreenTool(target) = &entry.target {
        let schema = moqui_lib::json::to_json(&target.tool.input_schema);
        lines.extend(parameter_text(&schema, PARAMETER_CHARS));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use moqui_core::screen::agent_tools::{AgentSkill, ScreenTool, MAX_CHARACTERS, MAX_TOOLS};
    use serde_json::json;

    use super::{body, marks, History, TOOLS};
    use crate::provider::Message;
    use crate::tools::catalog::{Entry as Tool, Target};
    use crate::tools::screen_tool::{ScreenBinding, ScreenTarget};
    use crate::tools::Classification;
    use crate::window::Entry;

    fn tool(name: &str, description: &str, parameters: usize) -> Tool {
        let properties: serde_json::Map<String, serde_json::Value> = (0..parameters)
            .map(|n| {
                (
                    format!("parameter{n}"),
                    json!({"type": "string", "description": "What it is."}),
                )
            })
            .collect();
        let schema = json!({"type": "object", "properties": properties, "required": ["parameter0"]});
        Tool {
            name: name.to_string(),
            title: "Do it".to_string(),
            description: description.to_string(),
            classification: Classification::Read,
            allowed: true,
            refusal: None,
            target: Target::ScreenTool(Box::new(ScreenTarget {
                binding: ScreenBinding::default(),
                location: "component://x/screen/X.xml".to_string(),
                screen_title: "X".to_string(),
                tool: ScreenTool {
                    name: name.to_string(),
                    title: "Do it".to_string(),
                    description: description.to_string(),
                    artifact: format!("component://x/screen/X.xml/{name}"),
                    authz_action: "view".to_string(),
                    read_only: true,
                    document: None,
                    has_preview: false,
                    readers: None,
                    mermaid: None,
                    has_take_back: false,
                    service: None,
                    input_schema: moqui_lib::json::from_json(&schema),
                },
            })),
        }
    }

    fn skill(characters: usize) -> AgentSkill {
        AgentSkill {
            text: "w".repeat(characters),
            skill: None,
        }
    }

    /// What a message told counts while it is sent whole: not once it is summarized, nor when a result is sent as its digest.
    #[test]
    fn what_a_compaction_took_out_is_no_longer_told() {
        let entry = || {
            let mut entry = Entry::new(Message::tool_result("c", "screen", "Board"), "M", 1);
            entry
                .metadata
                .insert(TOOLS.to_string(), json!({"path": "/apps/Board", "block": "h"}));
            entry
        };
        let (mut digested, mut summarized) = (entry(), entry());
        digested.digest = Some("[digest] screen".to_string());
        summarized.compacted = true;
        let told = |entries: Vec<Entry>| {
            let history = History {
                entries,
                ..History::default()
            };
            marks(&history).len()
        };
        assert_eq!((told(vec![entry()]), told(vec![digested, summarized])), (1, 0));
    }

    /// A screen within the budget that `moqui check` holds it to is told whole, since the lines of a parameter take less than
    /// its schema; past 8 tools or 4,000 characters the last tools are left out by name.
    #[test]
    fn a_block_keeps_to_the_budget_and_says_what_is_left_out() {
        let full: Vec<Tool> = (0..MAX_TOOLS)
            .map(|n| tool(&format!("tool{n}"), "It does.", 5))
            .collect();
        let full: Vec<&Tool> = full.iter().collect();
        let size: usize = full
            .iter()
            .map(|entry| match &entry.target {
                Target::ScreenTool(target) => {
                    let schema = moqui_lib::json::to_json(&target.tool.input_schema).to_string();
                    entry.name.len() + entry.title.len() + entry.description.len() + schema.len()
                }
                _ => 0,
            })
            .sum();
        let whole = body(Some(&skill(MAX_CHARACTERS - size)), None, &full);
        assert!(whole.contains("\ntool7 (read): Do it. It does.\n- parameter0: string, required: What it is.\n"));
        assert!(!whole.contains("Not described here"), "{whole}");

        let many: Vec<Tool> = (0..MAX_TOOLS + 2)
            .map(|n| tool(&format!("tool{n}"), "It does.", 1))
            .collect();
        let text = body(None, None, &many.iter().collect::<Vec<_>>());
        assert!(
            text.contains("tool7 (read)") && !text.contains("tool8 (read)"),
            "{text}"
        );
        assert!(
            text.ends_with("Not described here, for room: tool8, tool9. describe_tools gives their parameters."),
            "{text}"
        );

        let long = [
            tool("small", "It does.", 1),
            tool("big", &"d".repeat(3_000), 1),
            tool("last", "It does.", 1),
        ];
        let text = body(Some(&skill(3_900)), None, &long.iter().collect::<Vec<_>>());
        assert!(text.contains(" … (cut)") && text.contains("small (read)"), "{text}");
        assert!(text.contains("for room: big, last."), "{text}");
        assert!(text.chars().count() < MAX_CHARACTERS + 200);
    }
}
