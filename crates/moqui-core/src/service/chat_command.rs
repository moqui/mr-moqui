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

//! Chat commands (plans/archive/Chat-Mesh.md §4.5, docs/tools/Chat-Commands.md): a direct room of a user with the
//! node's user ([`NODE_USER_ID`], "Node") takes each line as a command and answers in the room, from any network whose
//! sender is verified. It knows nothing of meshes.
//!
//! - **Dispatch.** `ChatCommand.secas.xml` calls `queue#NodeLine` after a message is sent; for a room the node is a
//!   member of, that has `handle#NodeLine` ([`handle_node_line`]) run once the message commits. The handler reads the
//!   message, its room, its members and its origin from the database, never from its parameters.
//! - **Who.** [`verdict`]: the node's own messages are ignored (no loop), and so is a room that is not a direct room
//!   of the node. A room of more than the two is refused, as is a sender with no local user (an external actor of a
//!   bridge), and a message that came in through a bridge (its `ChatEventExternal` is `CeoInbound`) is taken only when
//!   the bridge's adapter declares its sender verified (`Capabilities::sender_verified`). A message from a local session
//!   (the web, the apps, an XMPP client of a local user) is verified.
//! - **What.** [`parse`] and [`route`]: `more`; `assist <instructions>`, a run of an Assist agent as the user
//!   (`AgentServices.start#ChatCommandAssist` in moqui-llm); a registered command (`moqui.chat.ChatCommand`, listed by
//!   `find#ChatCommands`), run as the user under its service's own authorization; or one of the command line's
//!   commands (`service`, `entity`, `js`, `cache clear`, `status`), which the host runs through
//!   [`crate::extension::Extension::chat_command_line`] with the `moqui>` prompt's gates (`SSH_SHELL`,
//!   `terminal@command-line`) and audit. From a bridged sender every command waits on `chat/mesh@admin-commands`, and
//!   the command line's commands and `assist` on an unlocked admin session of a registered address, with a
//!   confirmation for a changing command (§4.6, CM6: [`super::mesh_admin`], whose [`super::mesh_admin::gate`] holds
//!   the checks).
//! - **Answers.** One message of the node in the room, which goes to a bridge only as the answer to a line that came from
//!   there (`append#Event` `answersEventSeq`), cut to the origin's text limit ([`cut`]); `more` gives the next part, kept
//!   per room for [`MORE_KEEP_MINUTES`] (`moqui.chat.ChatCommandMore`), over a bridge only of what was asked from the
//!   same place ([`Node::more_open`]). A refusal is one vague line
//!   ([`REFUSED`]); the audit row (`moqui.terminal.TerminalSession` of kind `chat`) says why.

use std::collections::BTreeMap;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};

use super::chat_bridge::{capabilities_of, current_factory, int_of, millis_of, now_millis, param, stamp, text_of};
use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, queue_node_line)?;
    rust_service!(map, handle_node_line)?;
    rust_service!(map, run_help)?;
    rust_service!(map, run_status)?;
    Ok(())
}

/// The node's user: a service user with no password, the other member of every user's command room (seeded in
/// `framework/data/ChatCommandData.xml`).
pub const NODE_USER_ID: &str = "_NODE_";
/// The one answer of every refusal, whatever the reason, as the terminal gives.
pub const REFUSED: &str = "That is not available here.";
/// The most characters of an answer in one message to a local session (the web, the apps, XMPP): a bridge's adapter
/// sets its own ([`Origin::text_max`]).
pub const LOCAL_TEXT_MAX: usize = 4000;
/// How long the rest of a cut answer is kept for `more`.
pub const MORE_KEEP_MINUTES: i64 = 30;
/// The most characters of an answer kept for `more`; past it the answer says it was cut.
const MORE_KEEP_CHARS: usize = 262_144;

/// The command line's commands offered in chat, with the `moqui>` prompt's grammar.
pub const COMMAND_LINE: [&str; 5] = ["service", "entity", "js", "cache", "status"];
/// The prompt's commands chat does not offer: a shell, a session, a program, or anything that waits for more.
const NOT_OFFERED: [&str; 14] = [
    "sh",
    "attach",
    "apps",
    "agent-apps",
    "profiles",
    "sessions",
    "capture",
    "send",
    "wait",
    "leases",
    "lease",
    "exit",
    "quit",
    "logout",
];

const SERVICES: &str = "org.moqui.chat.ChatCommandServices";
const ASSIST_SERVICE: &str = "org.moqui.agent.AgentServices.start#ChatCommandAssist";
/// Decides an approval by its confirmation from a mesh admin session (moqui-llm's `Decider::mesh`).
const DECIDE_MESH_SERVICE: &str = "org.moqui.agent.AgentServices.decide#MeshApproval";
const EVENT: &str = "moqui.chat.ChatEvent";
const ROOM: &str = "moqui.chat.ChatRoom";
const MEMBER: &str = "moqui.chat.ChatRoomMember";
const EXTERNAL_EVENT: &str = "moqui.chat.ChatEventExternal";
const MORE: &str = "moqui.chat.ChatCommandMore";

// ---- the host's hook ----

/// One line of the command line's commands, as chat hands it to the host.
#[derive(Clone, Copy, Debug)]
pub struct CommandLineCall<'a> {
    /// The user it runs as; the host logs them in.
    pub username: &'a str,
    /// The whole line (`service org.moqui.Foo.get#Bar {"a": 1}`). An empty line asks only whether the command line is
    /// open to the user (for `help`): [`CommandLineAnswer::Done`] when it is.
    pub line: &'a str,
    /// The room, for the audit.
    pub chat_room_id: &'a str,
    /// The bridge the line came through, None from a local session: `js` is then refused outright, as its answer cannot
    /// be checked for a sealed value by field names, unless `admin_session`.
    pub chat_bridge_id: Option<&'a str>,
    /// The line came from a bridge inside an unlocked admin session of a registered address (plans/archive/Chat-Mesh.md
    /// §4.6), whose gate it passed: `js` is offered then, its answer checked as far as it can be.
    pub admin_session: bool,
}

/// What the host did with a [`CommandLineCall`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandLineAnswer {
    /// Not open to this user here: no `SSH_SHELL`, `terminal@command-line` off, a build without the dev tools, a
    /// command that is not offered, `js` from a bridge. Nothing ran and nothing was audited: the caller audits it.
    NotAvailable,
    /// Refused by what it would show: an entity with an encrypted field, or an answer with a field that names a secret.
    /// The host wrote the command's one audit row, with the refusal.
    Withheld,
    /// It ran: its answer, and whether it worked.
    Done { text: String, ok: bool },
}

/// The host's runner of the command line's commands for chat ([`crate::extension::Extension::chat_command_line`]):
/// called in a context logged in as the user, with authorization on. It checks the prompt's gates and writes the
/// prompt's audit row itself (kind `chat`).
pub type CommandLineFn = fn(&ExecutionContextFactory, &CommandLineCall<'_>) -> CommandLineAnswer;

/// Whether the `moqui>` prompt's place rule lets the current request open the command line
/// ([`crate::extension::Extension::chat_command_place`]): this machine, or `terminal@remote` with HTTPS and a recent
/// sign-in, by the request in place when the message is sent. False with no HTTP request in place (an XMPP app password,
/// an API key, a scheduled send).
pub type CommandLinePlaceFn = fn(&ExecutionContextFactory) -> bool;

/// The linked host's runner, if any.
fn command_line_hook() -> Option<CommandLineFn> {
    crate::extension::linked().find_map(|extension| extension.chat_command_line)
}

fn command_line_place_hook() -> Option<CommandLinePlaceFn> {
    crate::extension::linked().find_map(|extension| extension.chat_command_place)
}

// ---- who may send a command ----

/// Where a line came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A local session: the web, the apps, an XMPP client of a local user.
    Local,
    /// Through a bridge (`ChatEventExternal` `CeoInbound`), with what its adapter declares.
    Bridged {
        chat_bridge_id: String,
        /// The room or address on the network it came from, which its answers go back to.
        external_room_id: String,
        verified: bool,
        text_max: u32,
    },
}

impl Origin {
    /// The most characters of one answer message: the adapter's limit, else [`LOCAL_TEXT_MAX`].
    pub fn text_max(&self) -> usize {
        match self {
            Origin::Bridged { text_max, .. } if *text_max > 0 => {
                usize::try_from(*text_max).unwrap_or(LOCAL_TEXT_MAX).min(LOCAL_TEXT_MAX)
            }
            _ => LOCAL_TEXT_MAX,
        }
    }

    fn bridge(&self) -> Option<&str> {
        match self {
            Origin::Local => None,
            Origin::Bridged { chat_bridge_id, .. } => Some(chat_bridge_id),
        }
    }

    /// The bridge and the place on its network it came from; both empty for a local session.
    fn place(&self) -> (&str, &str) {
        match self {
            Origin::Local => ("", ""),
            Origin::Bridged {
                chat_bridge_id,
                external_room_id,
                ..
            } => (chat_bridge_id, external_room_id),
        }
    }

    /// The audit's name of it (`TerminalSession.clientIp`).
    fn audit_name(&self) -> String {
        match self {
            Origin::Local => "chat".to_string(),
            Origin::Bridged { chat_bridge_id, .. } => format!("chat bridge {chat_bridge_id}"),
        }
    }
}

/// What the handler knows of a message, for [`verdict`].
#[derive(Clone, Debug)]
pub struct LineFacts {
    /// The room is a direct room (`CrtDirect`).
    pub direct: bool,
    /// The node is a member of it.
    pub node_member: bool,
    /// Its members, current or not.
    pub members: usize,
    /// The member who is not the node, in a room of two.
    pub other_member: Option<String>,
    /// The sender's local user; None for an external actor of a bridge.
    pub sender_user_id: Option<String>,
    /// The sender holds `CHAT_COMMAND` or `SSH_SHELL`.
    pub sender_allowed: bool,
    pub origin: Origin,
}

/// Whether a line is a command to take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Not for the node: no answer at all.
    Ignore,
    /// For no one the node answers here (a room of the node with more than one other member): no answer, logged.
    Quiet(&'static str),
    /// For the node, but not from a sender it takes commands from: one vague answer; the reason is the audit's.
    Refuse(&'static str),
    /// A command of this user.
    Take { user_id: String },
}

/// The sender rule of §4.5: commands only from a verified sender, and never from a room with more than the two.
pub fn verdict(facts: &LineFacts) -> Verdict {
    // the node's own answers start nothing
    if facts.sender_user_id.as_deref() == Some(NODE_USER_ID) {
        return Verdict::Ignore;
    }
    if !facts.direct || !facts.node_member {
        return Verdict::Ignore;
    }
    // not every message of a room someone made with the node and others: one vague answer each would be noise
    if facts.members != 2 {
        return Verdict::Quiet("a room of the node with more than one other member");
    }
    let Some(user_id) = facts.sender_user_id.clone().filter(|id| !id.is_empty()) else {
        return Verdict::Refuse("a sender with no local user");
    };
    if facts.other_member.as_deref() != Some(user_id.as_str()) {
        return Verdict::Quiet("a sender who is not the room's member");
    }
    if let Origin::Bridged { verified: false, .. } = &facts.origin {
        return Verdict::Refuse("a bridge whose adapter does not verify its sender");
    }
    // the room alone opens nothing: a direct room anyone made with the node (create#Room) is answered only for a user
    // allowed commands, as open#NodeRoom is
    if !facts.sender_allowed {
        return Verdict::Refuse(NOT_ALLOWED);
    }
    Verdict::Take { user_id }
}

/// The refusal of a sender who holds neither `CHAT_COMMAND` nor `SSH_SHELL`: answered once in a room, then logged only.
pub const NOT_ALLOWED: &str = "a sender without CHAT_COMMAND or SSH_SHELL";

/// Whether the command line's commands and `assist` are open to a line from `origin` without an admin session: from a
/// local session only. A bridged line goes through [`super::mesh_admin::gate`] (plans/archive/Chat-Mesh.md §4.6).
pub fn admin_open(origin: &Origin) -> bool {
    matches!(origin, Origin::Local)
}

// ---- the line ----

/// A line as the node reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Empty,
    /// More than one line that is not `assist`: one command, one answer.
    MultiLine,
    More,
    /// `assist <instructions>`, which may run over several lines.
    Assist(String),
    Command {
        verb: String,
        args: String,
    },
}

/// Read a message's text as a command.
pub fn parse(text: &str) -> Line {
    let text = text.trim();
    if text.is_empty() {
        return Line::Empty;
    }
    let (first, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let verb = first.to_lowercase();
    if verb == "assist" {
        return Line::Assist(rest.trim().to_string());
    }
    if text.contains('\n') {
        return Line::MultiLine;
    }
    if verb == "more" && rest.trim().is_empty() {
        return Line::More;
    }
    Line::Command {
        verb,
        args: rest.trim().to_string(),
    }
}

/// A registered command, as `find#ChatCommands` lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registered {
    pub verb: String,
    pub service_name: String,
    pub required_permission: String,
    pub description: String,
    pub args_hint: String,
    /// It changes something (`ChatCommand.changing`): over a mesh it runs once confirmed.
    pub changing: bool,
}

/// Where a command goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route<'a> {
    Registered(&'a Registered),
    CommandLine,
    /// A command of the prompt that chat does not offer (a shell, a session).
    NotOffered,
    /// A registered command whose permission the user lacks.
    Refused,
    Unknown,
}

/// The route of `verb` for a user whose permissions `permitted` answers: a registered command the user may use first,
/// then the command line's (so a user without the registered `status` may still have the prompt's).
pub fn route<'a>(verb: &str, registered: &'a [Registered], permitted: &dyn Fn(&str) -> bool) -> Route<'a> {
    let command_line = COMMAND_LINE.contains(&verb);
    if let Some(command) = registered.iter().find(|command| command.verb == verb) {
        if permitted(&command.required_permission) {
            return Route::Registered(command);
        }
        if !command_line {
            return Route::Refused;
        }
    }
    if command_line {
        Route::CommandLine
    } else if NOT_OFFERED.contains(&verb) {
        Route::NotOffered
    } else {
        Route::Unknown
    }
}

// ---- answers ----

/// An answer cut to fit one message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    /// What goes in the message, with the note of what is left when there is more.
    pub shown: String,
    /// What `more` gives next.
    pub rest: Option<String>,
}

/// Cut `text` to `max` characters, at a line end or a space in its second half where there is one, with a note of
/// the characters left and of `total`, the whole answer's size (more than `text` when `text` is itself a rest).
pub fn cut(text: &str, max: usize, total: usize) -> Cut {
    if text.chars().count() <= max {
        return Cut {
            shown: text.to_string(),
            rest: None,
        };
    }
    let note = |left: usize| format!("\n(more: {left} of {total} chars)");
    let budget = max.saturating_sub(note(total).chars().count()).max(1);
    let head_end = text.char_indices().nth(budget).map_or(text.len(), |(at, _)| at);
    let head = text.get(..head_end).unwrap_or(text);
    let half = head.len() / 2;
    let at = head
        .rfind('\n')
        .filter(|at| *at >= half && *at > 0)
        .or_else(|| head.rfind(' ').filter(|at| *at >= half && *at > 0))
        .unwrap_or(head.len());
    let (shown, rest) = text.split_at(at);
    let rest = rest.trim_start_matches([' ', '\n', '\r']);
    if rest.is_empty() {
        return Cut {
            shown: shown.to_string(),
            rest: None,
        };
    }
    Cut {
        shown: format!("{}{}", shown.trim_end(), note(rest.chars().count())),
        rest: Some(rest.to_string()),
    }
}

/// Escape text for a chat body: in `<pre>` for the command line's answers (JSON keeps its indent), else paragraphs.
fn html_of(text: &str, preformatted: bool) -> String {
    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    if preformatted {
        return format!("<pre>{escaped}</pre>");
    }
    escaped
        .split("\n\n")
        .filter(|paragraph| !paragraph.trim().is_empty())
        .map(|paragraph| format!("<p>{}</p>", paragraph.trim().replace('\n', "<br>")))
        .collect()
}

/// A word of the sender's shown back in an answer: short, one line, no markup.
fn shown_word(word: &str) -> String {
    word.chars().filter(|c| !c.is_control()).take(40).collect()
}

// ---- the handler ----

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, LibError>;

fn add_error(text: impl Into<String>) {
    let text = text.into();
    ExecutionContext::with_current(|ec| ec.message().add_error(text));
}

/// A message of a room the node may be in, as read from the database.
struct Message {
    facts: LineFacts,
    text: String,
    /// The id the bridge posted it under (its `CeoInbound` mapping), by which an accepted mesh line is found.
    external_event_id: Option<String>,
}

/// Whether `room_id` is a user's room with the node: a direct room of exactly two members, the node one of them. The
/// one check of it, which moqui-llm's `assist` answers ask too.
///
/// # Errors
///
/// When the rows cannot be read.
pub fn is_node_room(facade: &EntityFacade, room_id: &str) -> Result<bool, LibError> {
    let direct = facade
        .find(ROOM)?
        .eq("chatRoomId", Value::string(room_id))
        .disable_authz()
        .one()?
        .and_then(|room| text_of(&room, "roomTypeEnumId"))
        .as_deref()
        == Some("CrtDirect");
    if !direct {
        return Ok(false);
    }
    let members = facade
        .find(MEMBER)?
        .eq("chatRoomId", Value::string(room_id))
        .disable_authz()
        .list()?;
    Ok(members.values().len() == 2
        && members
            .values()
            .iter()
            .any(|row| text_of(row, "userId").as_deref() == Some(NODE_USER_ID)))
}

/// The message `seq` of `room_id`, when it is a plain message: None for any other event, a redacted, an encrypted or a
/// forwarded one (a forward's text is another person's, never a command).
fn read_message(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    room_id: &str,
    seq: i64,
) -> Result<Option<Message>, LibError> {
    let Some(event) = facade
        .find(EVENT)?
        .eq("chatRoomId", Value::string(room_id))
        .eq("eventSeq", Value::I64(seq))
        .disable_authz()
        .one()?
    else {
        return Ok(None);
    };
    if text_of(&event, "eventTypeEnumId").as_deref() != Some("CetMessage")
        || text_of(&event, "redactedDate").is_some()
        || text_of(&event, "encrypted").as_deref() == Some("Y")
    {
        return Ok(None);
    }
    let forwarded = text_of(&event, "contentJson")
        .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
        .is_some_and(|content| content.get("forwardOf").is_some_and(|forward| !forward.is_null()));
    if forwarded {
        return Ok(None);
    }
    let room = facade
        .find(ROOM)?
        .eq("chatRoomId", Value::string(room_id))
        .disable_authz()
        .one()?;
    let direct = room
        .as_ref()
        .and_then(|room| text_of(room, "roomTypeEnumId"))
        .as_deref()
        == Some("CrtDirect");
    let members = facade
        .find(MEMBER)?
        .eq("chatRoomId", Value::string(room_id))
        .disable_authz()
        .list()?;
    let node_member = members
        .values()
        .iter()
        .any(|row| text_of(row, "userId").as_deref() == Some(NODE_USER_ID));
    let other_member = (members.values().len() == 2)
        .then(|| {
            members
                .values()
                .iter()
                .filter_map(|row| text_of(row, "userId"))
                .find(|user_id| user_id != NODE_USER_ID)
        })
        .flatten();
    let sender_user_id = text_of(&event, "senderUserId");
    let sender_allowed = sender_user_id.as_deref().is_some_and(|user_id| {
        ["CHAT_COMMAND", "SSH_SHELL"]
            .iter()
            .any(|permission| crate::user::user_has_permission(user_id, permission).unwrap_or(false))
    });
    let inbound = facade
        .find(EXTERNAL_EVENT)?
        .eq("chatRoomId", Value::string(room_id))
        .eq("eventSeq", Value::I64(seq))
        .eq("originEnumId", Value::string("CeoInbound"))
        .limit(1)
        .disable_authz()
        .list()?;
    let external_event_id = inbound.values().first().and_then(|row| text_of(row, "externalEventId"));
    let origin = match inbound.values().first().and_then(|row| text_of(row, "chatBridgeId")) {
        None => Origin::Local,
        Some(chat_bridge_id) => {
            // no adapter of the bridge in this build, or one that cannot be read: not verified
            let caps = capabilities_of(factory, facade, &chat_bridge_id).unwrap_or_else(|error| {
                tracing::error!("chat command: the capabilities of bridge {chat_bridge_id} were not read: {error}");
                None
            });
            Origin::Bridged {
                chat_bridge_id,
                external_room_id: inbound
                    .values()
                    .first()
                    .and_then(|row| text_of(row, "externalRoomId"))
                    .unwrap_or_default(),
                verified: caps.as_ref().is_some_and(|caps| caps.sender_verified),
                text_max: caps.as_ref().map_or(0, |caps| caps.text_max),
            }
        }
    };
    Ok(Some(Message {
        facts: LineFacts {
            direct,
            node_member,
            members: members.values().len(),
            other_member,
            sender_user_id,
            sender_allowed,
            origin,
        },
        text: text_of(&event, "bodyText").unwrap_or_default(),
        external_event_id,
    }))
}

/// `queue#NodeLine`, from the SECA on `send#Message`, in the sender's own context: when the node is a member of the
/// room, have `handle#NodeLine` run the message once it commits, with whether the request in place meets the `moqui>`
/// prompt's place rule (`commandLinePlace`, decided here at send time, where the request is; the commit hook runs on a
/// worker with none). Nothing for a message an agent's run sent: a run never posts a command as its user.
fn queue_node_line(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let (Some(room_id), Some(seq), Some(factory)) = (
        param(parameters, "chatRoomId"),
        param(parameters, "eventSeq").and_then(|text| text.parse::<i64>().ok()),
        current_factory(),
    ) else {
        return Ok(BTreeMap::new());
    };
    // an agent's run, and a command over a mesh, never post a command as its user
    if crate::user::withhold::agent_at_work().is_some()
        || ExecutionContext::with_current(|ec| ec.mesh_origin().is_some()).unwrap_or(false)
    {
        return Ok(BTreeMap::new());
    }
    let node = facade
        .find(MEMBER)?
        .eq("chatRoomId", Value::string(&room_id))
        .eq("userId", Value::string(NODE_USER_ID))
        .disable_authz()
        .one()?;
    if node.is_none() {
        return Ok(BTreeMap::new());
    }
    // the request is the sender's own: a message sent as another (senderUserId, an agent's reply, the node) is no line
    // of the request's user
    let sender = facade
        .find(EVENT)?
        .eq("chatRoomId", Value::string(&room_id))
        .eq("eventSeq", Value::I64(seq))
        .disable_authz()
        .one()?
        .and_then(|event| text_of(&event, "senderUserId"));
    let current = crate::user::current_user_id().ok().flatten();
    let own = sender.is_some() && sender == current;
    let place = own && command_line_place_hook().is_some_and(|hook| hook(&factory));
    let handler = BTreeMap::from([
        ("chatRoomId".to_string(), Value::string(&room_id)),
        ("eventSeq".to_string(), Value::I64(seq)),
        ("commandLinePlace".to_string(), Value::Bool(place)),
    ]);
    crate::service::call::register_on_end(
        &format!("{SERVICES}.handle#NodeLine"),
        &handler,
        crate::service::OnEnd::Commit,
    )?;
    Ok(BTreeMap::new())
}

/// `handle#NodeLine`: message `eventSeq` of room `chatRoomId` was sent; when it is a line for the node, run it and
/// answer in the room. Everything but the room, the message's number and the place `queue#NodeLine` decided is read
/// from the database.
fn handle_node_line(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let (Some(room_id), Some(seq), Some(factory)) = (
        param(parameters, "chatRoomId"),
        param(parameters, "eventSeq").and_then(|text| text.parse::<i64>().ok()),
        current_factory(),
    ) else {
        add_error("handle#NodeLine needs chatRoomId and eventSeq");
        return Ok(BTreeMap::new());
    };
    // the node's answers are written as the node, whoever queued the line
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some(message) = read_message(&factory, facade, &room_id, seq)? else {
        return Ok(BTreeMap::new());
    };
    // a line a mesh adapter accepted (its replay checks passed), from an address of the sender
    let mesh = match (
        &message.facts.origin,
        &message.external_event_id,
        &message.facts.sender_user_id,
    ) {
        (Origin::Bridged { chat_bridge_id, .. }, Some(event_id), Some(user_id)) => {
            super::mesh_admin::line_of(facade, chat_bridge_id, event_id, user_id).unwrap_or_else(|error| {
                tracing::error!("chat command: the mesh line of {room_id}::{seq} was not read: {error}");
                None
            })
        }
        _ => None,
    };
    let node = Node {
        factory: &factory,
        facade,
        room_id: &room_id,
        seq,
        origin: &message.facts.origin,
        place: flag(parameters, "commandLinePlace"),
        mesh: mesh.as_ref(),
        confirmed: false,
    };
    match verdict(&message.facts) {
        Verdict::Ignore => {}
        Verdict::Quiet(why) => {
            tracing::debug!("chat command: message {room_id}::{seq} not answered: {why}");
        }
        // a user not allowed commands is told once in a room, not at every message
        Verdict::Refuse(NOT_ALLOWED) if node.refused_before(NOT_ALLOWED) => {
            tracing::debug!("chat command: message {room_id}::{seq} not answered: {NOT_ALLOWED}, told before");
        }
        Verdict::Refuse(why) => {
            node.audit(None, &format!("refused: {why}"), 2);
            node.answer(REFUSED, false, None);
        }
        Verdict::Take { user_id } => node.run(&user_id, &message.text),
    }
    Ok(BTreeMap::new())
}

/// The node at work on one line of a room.
#[derive(Clone, Copy)]
struct Node<'a> {
    factory: &'a ExecutionContextFactory,
    facade: &'a EntityFacade,
    room_id: &'a str,
    /// The line's message.
    seq: i64,
    origin: &'a Origin,
    /// The request the line was sent in met the `moqui>` prompt's place rule (`queue#NodeLine`).
    place: bool,
    /// The mesh line the adapter accepted, for a bridged line from a registered address.
    mesh: Option<&'a super::mesh_admin::LineRef>,
    /// This run is the one a confirmation number asked for.
    confirmed: bool,
}

/// The user a command runs as.
struct User {
    user_id: String,
    username: String,
}

impl User {
    /// Run `work` as the user with no more than the line's own sign-in had: what a narrow credential or a narrowing
    /// withholds, which this context carries from the request that sent the line (`queue#NodeLine`), is withheld there.
    fn act<T>(&self, work: impl FnOnce() -> T) -> Option<T> {
        let origin = crate::service::pool::current_origin();
        crate::user::as_user(&self.user_id, || {
            if origin.is_some() {
                ExecutionContext::with_current(|ec| ec.set_agent_origin(origin));
            }
            work()
        })
    }

    /// Whether the user holds `permission`, with what is withheld from the line's sign-in left out.
    fn holds(&self, permission: &str) -> bool {
        self.act(|| crate::user::has_permission(permission).unwrap_or(false))
            .unwrap_or(false)
    }
}

/// What an answer is, for who may have the rest of it (`more`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnswerKind {
    /// The node's own words, or a registered command's.
    Registered,
    /// The command line's commands', open only where they are.
    CommandLine,
}

impl AnswerKind {
    /// `ChatCommandMore.answerKind`.
    fn id(self) -> &'static str {
        match self {
            AnswerKind::Registered => "registered",
            AnswerKind::CommandLine => "commandLine",
        }
    }
}

/// The kept rest of an answer.
struct Kept {
    rest: String,
    total: usize,
    kind: AnswerKind,
    /// The bridge and the place on its network its command came from, both empty for a local session.
    bridge: String,
    external_room: String,
}

impl Node<'_> {
    fn run(&self, user_id: &str, text: &str) {
        let username = self
            .facade
            .find("moqui.security.UserAccount")
            .and_then(|find| find.eq("userId", Value::string(user_id)).disable_authz().one())
            .ok()
            .flatten()
            .and_then(|row| text_of(&row, "username"));
        let user = match username {
            Some(username) if crate::user::account_may_sign_in(&username).unwrap_or(false) => User {
                user_id: user_id.to_string(),
                username,
            },
            _ => {
                self.audit(None, "refused: an account that may not sign in", 2);
                self.answer(REFUSED, false, Some(user_id));
                return;
            }
        };
        if self.origin.bridge().is_some() {
            // from a bridge every command waits on the instance's switch (plans/archive/Chat-Mesh.md §4.6 item 1)
            if super::mesh_admin::level(self.factory) == super::mesh_admin::Level::Off {
                self.refuse(&user, "line", "chat/mesh@admin-commands is off");
                return;
            }
            // a confirmation number, when one waits for the address
            if let (Some(line), Some((yes, number))) = (self.mesh, super::mesh_admin::confirmation_of(text)) {
                if self.confirmation(&user, line, yes, &number) {
                    return;
                }
            }
        }
        self.dispatch(&user, text);
    }

    fn dispatch(&self, user: &User, text: &str) {
        match parse(text) {
            Line::Empty => {}
            Line::MultiLine => self.answer(
                "One line, one command: send help for the commands.",
                false,
                Some(&user.user_id),
            ),
            Line::More => self.more(user),
            Line::Assist(instructions) => self.assist(user, &instructions),
            Line::Command { verb, args } => self.command(user, &verb, &args),
        }
    }

    /// The vague refusal of a bridged line, audited with `why`; any refusal ends the address's admin session (§4.6).
    fn refuse(&self, user: &User, what: &str, why: &str) {
        self.audit(Some(user), &format!("{what} refused: {why}"), 2);
        if let Some(line) = self.mesh {
            super::mesh_admin::end_sessions(self.facade, &line.address, "refused", now_millis());
        }
        self.answer(REFUSED, false, Some(&user.user_id));
    }

    /// What the gate of §4.6 says of a bridged line of `kind`; None from a local session.
    fn mesh_gate(&self, user: &User, kind: super::mesh_admin::Kind) -> Option<super::mesh_admin::Gate> {
        let Origin::Bridged { verified, .. } = self.origin else {
            return None;
        };
        let facts = super::mesh_admin::gate_facts(
            self.factory,
            self.facade,
            &user.user_id,
            *verified,
            self.mesh,
            self.confirmed,
            now_millis(),
        );
        Some(super::mesh_admin::gate(kind, &facts))
    }

    /// Mark the context a bridged command runs in as a command over a mesh (`ExecutionContext::set_mesh_origin`): under
    /// it nothing widens the session's own access (`mesh_admin::guarded_write`, the conf, the mesh admin switches),
    /// whatever its script does with authorization. Nothing from a local session.
    fn mark(&self) {
        let Origin::Bridged { chat_bridge_id, .. } = self.origin else {
            return;
        };
        let session = self
            .mesh
            .and_then(|line| {
                super::mesh_admin::open_session(self.facade, &line.address.chat_address_id, now_millis())
                    .ok()
                    .flatten()
            })
            .map_or_else(|| format!("bridge {chat_bridge_id}"), |session| session.session_id);
        ExecutionContext::with_current(|ec| ec.set_mesh_origin(&session));
    }

    /// Ask the address to confirm `text` (`summary` shown): `confirm <n>: <summary>`.
    fn ask_confirm(&self, user: &User, text: &str, summary: &str) {
        let Some(line) = self.mesh else {
            self.refuse(user, summary, "a changing command from a line that met no replay check");
            return;
        };
        let now = now_millis();
        let session = super::mesh_admin::open_session(self.facade, &line.address.chat_address_id, now)
            .ok()
            .flatten()
            .map(|session| session.session_id);
        let shown: String = summary.chars().filter(|c| !c.is_control()).take(100).collect();
        match super::mesh_admin::new_confirm(
            self.factory,
            self.facade,
            &line.address,
            self.room_id,
            session.as_deref(),
            "command",
            text,
            &shown,
            None,
            now,
        ) {
            Ok(number) => self.answer(&format!("confirm {number}: {shown}"), false, Some(&user.user_id)),
            Err(error) => {
                tracing::error!(
                    "chat command: a confirmation in room {} was not kept: {error}",
                    self.room_id
                );
                self.answer(REFUSED, false, Some(&user.user_id));
            }
        }
    }

    /// `<n>` or `no <n>` from the address a confirmation waits for: true when it was one (handled here).
    fn confirmation(&self, user: &User, line: &super::mesh_admin::LineRef, yes: bool, number: &str) -> bool {
        use super::mesh_admin::{settle_confirm, take_confirm, Taken};
        let taken = match take_confirm(self.facade, &line.address, self.room_id, number, now_millis()) {
            Ok(taken) => taken,
            Err(error) => {
                tracing::error!(
                    "chat command: the confirmations in room {} were not read: {error}",
                    self.room_id
                );
                Taken::Lapsed
            }
        };
        match taken {
            Taken::NothingWaiting => return false,
            Taken::Wrong => {
                super::mesh_admin::count_failure(self.facade, &line.address, "a wrong confirmation number");
                self.audit(Some(user), "confirm refused: a wrong number", 2);
                self.answer(REFUSED, false, Some(&user.user_id));
            }
            Taken::Lapsed => self.refuse(user, "confirm", "its time or its session ended"),
            Taken::Found(confirm) if confirm.kind == "approval" => {
                // the gate of an assist line again: a trusted link, the instance, MESH_ADMIN, admin on, the session
                if let Some(super::mesh_admin::Gate::Refuse(why)) =
                    self.mesh_gate(user, super::mesh_admin::Kind::Assist)
                {
                    settle_confirm(self.facade, &confirm.confirm_id, "refused");
                    self.refuse(user, "approval", why);
                    return true;
                }
                let decision = if yes { "approve" } else { "reject" };
                let parameters = BTreeMap::from([
                    ("approvalId".to_string(), Value::string(&confirm.approval_id)),
                    ("decision".to_string(), Value::string(decision)),
                    ("meshAdminSessionId".to_string(), Value::string(&confirm.session_id)),
                ]);
                let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
                let called = crate::service::sync(DECIDE_MESH_SERVICE, &parameters);
                let errors = mark
                    .and_then(|mark| ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark)))
                    .unwrap_or_default();
                if called.is_err() || !errors.is_empty() {
                    tracing::info!(
                        "chat command: approval {} was not decided from the mesh: {}",
                        confirm.approval_id,
                        called
                            .err()
                            .map(|error| error.message().to_string())
                            .unwrap_or_else(|| errors.join("; "))
                    );
                    settle_confirm(self.facade, &confirm.confirm_id, "refused");
                    self.refuse(user, "approval", "it could not be decided");
                } else {
                    settle_confirm(
                        self.facade,
                        &confirm.confirm_id,
                        if yes { "approved" } else { "denied" },
                    );
                    self.audit(Some(user), &format!("approval {decision}d by its confirmation"), 0);
                    self.answer(
                        if yes { "Approved." } else { "Not approved." },
                        false,
                        Some(&user.user_id),
                    );
                }
            }
            Taken::Found(confirm) => {
                if !yes {
                    settle_confirm(self.facade, &confirm.confirm_id, "denied");
                    self.audit(Some(user), "confirm declined", 0);
                    self.answer("Not run.", false, Some(&user.user_id));
                    return true;
                }
                // of two answers at once, as one heard by two radios, one runs it
                if !settle_confirm(self.facade, &confirm.confirm_id, "ran") {
                    self.refuse(user, "confirm", "it was answered already");
                    return true;
                }
                self.audit(Some(user), "confirmed", 0);
                Node {
                    confirmed: true,
                    ..*self
                }
                .dispatch(user, &confirm.line_text);
            }
        }
        true
    }

    fn command(&self, user: &User, verb: &str, args: &str) {
        let registered = registered_commands();
        let permitted = |permission: &str| user.holds(permission);
        match route(verb, &registered, &permitted) {
            Route::Registered(command) => {
                let kind = super::mesh_admin::Kind::Registered {
                    changing: command.changing,
                };
                match self.mesh_gate(user, kind) {
                    None | Some(super::mesh_admin::Gate::Run) => {}
                    Some(super::mesh_admin::Gate::Confirm) => {
                        // the verb, never its arguments' values, as the audit
                        let line = format!("{verb} {args}");
                        let summary = if args.trim().is_empty() {
                            verb.to_string()
                        } else {
                            format!("{verb} ...")
                        };
                        self.ask_confirm(user, line.trim(), &summary);
                        return;
                    }
                    Some(super::mesh_admin::Gate::Refuse(why)) => {
                        self.refuse(user, &command.verb, why);
                        return;
                    }
                }
                let (text, ok) = self.run_registered(user, command, args);
                self.audit(Some(user), &command.verb, if ok { 0 } else { 1 });
                self.answer(&text, false, Some(&user.user_id));
            }
            Route::CommandLine => self.command_line(user, verb, args),
            Route::NotOffered => {
                self.audit(Some(user), &format!("{verb} (not offered)"), 2);
                self.answer(
                    &format!(
                        "{} is not offered in chat: one command, one answer, nothing interactive.",
                        shown_word(verb)
                    ),
                    false,
                    Some(&user.user_id),
                );
            }
            // a refusal from a bridge also ends the address's admin session
            Route::Refused => self.refuse(user, verb, "no permission"),
            Route::Unknown => {
                self.audit(Some(user), &format!("{} (unknown)", shown_word(verb)), 1);
                self.answer(
                    &format!("Unknown command {}: send help for the commands.", shown_word(verb)),
                    false,
                    Some(&user.user_id),
                );
            }
        }
    }

    /// A registered command as the user, under its service's own authorization. A refusal before the call (the user
    /// may not run the service) is the vague answer; the service's own errors are its answer.
    fn run_registered(&self, user: &User, command: &Registered, args: &str) -> (String, bool) {
        let command_line = self.command_line_open(user);
        let mut parameters = BTreeMap::new();
        parameters.insert("args".to_string(), Value::string(args));
        parameters.insert("chatRoomId".to_string(), Value::string(self.room_id));
        parameters.insert("bridged".to_string(), Value::Bool(self.origin.bridge().is_some()));
        parameters.insert("commandLine".to_string(), Value::Bool(command_line));
        let ran = user.act(|| {
            self.mark();
            let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
            let called = crate::service::sync(&command.service_name, &parameters);
            let errors = mark
                .and_then(|mark| ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark)))
                .unwrap_or_default();
            match called {
                Ok(_) if !errors.is_empty() => (errors.join("\n"), false),
                Ok(out) => {
                    let text = out.get("text").map(to_plain_string).unwrap_or_default();
                    (
                        if text.trim().is_empty() {
                            "Done.".to_string()
                        } else {
                            text
                        },
                        true,
                    )
                }
                Err(error) => {
                    tracing::info!(
                        "chat command {} of {} refused: {}",
                        command.verb,
                        user.username,
                        error.message()
                    );
                    (REFUSED.to_string(), false)
                }
            }
        });
        ran.unwrap_or_else(|| (REFUSED.to_string(), false))
    }

    /// Whether the command line's commands are open to the user from here, for `help`.
    fn command_line_open(&self, user: &User) -> bool {
        // from a bridge: inside an unlocked admin session (§4.6), which stands for the place rule
        let admin_session = match self.mesh_gate(user, super::mesh_admin::Kind::CommandLine { changing: false }) {
            None => false,
            Some(super::mesh_admin::Gate::Refuse(_)) => return false,
            Some(_) => true,
        };
        if !admin_session && (!self.place || !admin_open(self.origin)) {
            return false;
        }
        let Some(hook) = command_line_hook() else {
            return false;
        };
        let call = CommandLineCall {
            username: &user.username,
            line: "",
            chat_room_id: self.room_id,
            chat_bridge_id: self.origin.bridge(),
            admin_session,
        };
        user.act(|| hook(self.factory, &call))
            .is_some_and(|answer| matches!(answer, CommandLineAnswer::Done { ok: true, .. }))
    }

    fn command_line(&self, user: &User, verb: &str, args: &str) {
        let line = format!("{verb} {args}");
        let line = line.trim();
        // from a bridge, the gate of §4.6 stands for the prompt's place rule: an unlocked admin session of the address,
        // and a confirmation for a changing command
        let kind = super::mesh_admin::Kind::CommandLine {
            changing: super::mesh_admin::command_line_changing(verb),
        };
        let admin_session = match self.mesh_gate(user, kind) {
            None => false,
            Some(super::mesh_admin::Gate::Run) => true,
            Some(super::mesh_admin::Gate::Confirm) => {
                // the summary names the command and its target, as the audit does, never its arguments' values
                let summary = shell_summary(verb, args);
                self.ask_confirm(user, line, &summary);
                return;
            }
            Some(super::mesh_admin::Gate::Refuse(why)) => {
                self.refuse(user, verb, why);
                return;
            }
        };
        let refuse = |why: &str| {
            if admin_session {
                self.refuse(user, verb, why);
            } else {
                self.audit(Some(user), &format!("{verb} refused: {why}"), 2);
                self.answer(REFUSED, false, Some(&user.user_id));
            }
        };
        if !admin_session && !admin_open(self.origin) {
            refuse("from a bridge, with no unlocked admin session");
            return;
        }
        let Some(hook) = command_line_hook() else {
            refuse("not in this build");
            return;
        };
        // the user's own gates first (SSH_SHELL, terminal@command-line), so the row names the reason that holds for them
        let probe = CommandLineCall {
            username: &user.username,
            line: "",
            chat_room_id: self.room_id,
            chat_bridge_id: self.origin.bridge(),
            admin_session,
        };
        let open = user
            .act(|| hook(self.factory, &probe))
            .is_some_and(|answer| matches!(answer, CommandLineAnswer::Done { ok: true, .. }));
        if !open {
            refuse("the command line is not open to the user (SSH_SHELL, terminal@command-line)");
            return;
        }
        // the prompt's place rule, decided when the line was sent (queue#NodeLine): an XMPP client, an API key or a
        // scheduled send has no request that meets it; a bridged line has its admin session instead
        if !self.place && !admin_session {
            refuse("not from a place or a session the command line is open to");
            return;
        }
        let call = CommandLineCall {
            username: &user.username,
            line,
            chat_room_id: self.room_id,
            chat_bridge_id: self.origin.bridge(),
            admin_session,
        };
        // the host writes the audit row of a command it ran, as the prompt's
        match user.act(|| {
            self.mark();
            hook(self.factory, &call)
        }) {
            Some(CommandLineAnswer::Done { text, .. }) => {
                let text = if text.trim().is_empty() {
                    "(no output)".to_string()
                } else {
                    text
                };
                let total = text.chars().count();
                self.post_cut(&text, total, true, Some(&user.user_id), AnswerKind::CommandLine);
            }
            // the host audited the command and what it withheld: one row a command; a refusal ends an admin session
            Some(CommandLineAnswer::Withheld) => {
                if let (true, Some(mesh)) = (admin_session, self.mesh) {
                    super::mesh_admin::end_sessions(self.facade, &mesh.address, "refused", now_millis());
                }
                self.answer(REFUSED, false, Some(&user.user_id));
            }
            Some(CommandLineAnswer::NotAvailable) | None => refuse("not offered here"),
        }
    }

    /// Whether the node already refused a line of this room for `why` (its audit row).
    fn refused_before(&self, why: &str) -> bool {
        self.facade
            .find("moqui.terminal.TerminalSession")
            .and_then(|find| {
                find.eq("kind", Value::string("chat"))
                    .eq("label", Value::string(format!("chat room {}", self.room_id)))
                    .eq("commandLine", Value::string(format!("refused: {why}")))
                    .disable_authz()
                    .count()
            })
            .is_ok_and(|count| count > 0)
    }

    /// `assist <instructions>`: a run of an Assist agent as the user, which answers in the room when it ends.
    fn assist(&self, user: &User, instructions: &str) {
        // from a bridge: inside an unlocked admin session (§4.6); the writes the agent asks for are each confirmed
        match self.mesh_gate(user, super::mesh_admin::Kind::Assist) {
            None | Some(super::mesh_admin::Gate::Run | super::mesh_admin::Gate::Confirm) => {}
            Some(super::mesh_admin::Gate::Refuse(why)) => {
                self.refuse(user, "assist", why);
                return;
            }
        }
        if instructions.is_empty() {
            self.answer(
                "assist <instructions>: what the agent is to do.",
                false,
                Some(&user.user_id),
            );
            return;
        }
        let mut parameters = BTreeMap::new();
        parameters.insert("chatRoomId".to_string(), Value::string(self.room_id));
        parameters.insert("eventSeq".to_string(), Value::I64(self.seq));
        parameters.insert("userId".to_string(), Value::string(&user.user_id));
        parameters.insert("nodeUserId".to_string(), Value::string(NODE_USER_ID));
        parameters.insert("text".to_string(), Value::string(instructions));
        if let Some(line) = self.mesh {
            parameters.insert("meshLineHash".to_string(), Value::string(&line.line_hash));
        }
        let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
        let called = crate::service::sync(ASSIST_SERVICE, &parameters);
        let errors = mark
            .and_then(|mark| ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark)))
            .unwrap_or_default();
        self.audit(Some(user), "assist", u32::from(called.is_err() || !errors.is_empty()));
        let message = match called {
            // a build without the agents
            Err(error) => {
                tracing::info!(
                    "chat command assist of {} not started: {}",
                    user.username,
                    error.message()
                );
                Some("No model is reachable for assist here.".to_string())
            }
            Ok(_) if !errors.is_empty() => {
                tracing::error!("chat command assist of {} failed: {}", user.username, errors.join("; "));
                Some("Assist could not start on that.".to_string())
            }
            Ok(out) => {
                // the run's approvals come back to the address as confirmations
                if let (Some(line), Some(run_id)) = (self.mesh, param(&out, "runId")) {
                    super::mesh_admin::note_run(self.facade, &line.line_hash, &run_id);
                }
                out.get("message")
                    .map(to_plain_string)
                    .filter(|text| !text.trim().is_empty())
            }
        };
        if let Some(message) = message {
            self.answer(&message, false, Some(&user.user_id));
        }
    }

    fn more(&self, user: &User) {
        let open = |kept: &Kept| self.more_open(user, kept);
        match take_more(self.facade, self.room_id, &user.user_id, &open) {
            Ok(More::Rest(kept)) => self.post_cut(&kept.rest, kept.total, true, Some(&user.user_id), kept.kind),
            // it stays for the session it is open to, so this answer is not one of the room's
            Ok(More::NotHere) => {
                self.audit(
                    Some(user),
                    "more refused: the rest of an answer that is not open here",
                    2,
                );
                self.answer(
                    "Nothing more here: ask for the rest where the command was sent.",
                    false,
                    None,
                );
            }
            Ok(More::None) => self.answer("Nothing more.", false, Some(&user.user_id)),
            Err(error) => {
                tracing::error!("chat command more in room {}: {error}", self.room_id);
                self.answer("Nothing more.", false, Some(&user.user_id));
            }
        }
    }

    /// Whether the rest `kept` may go where this line came from: over a bridge only what was asked from the same place,
    /// and of the command line's commands only where one would run now (an unlocked admin session of the address, the
    /// user's `SSH_SHELL`).
    fn more_open(&self, user: &User, kept: &Kept) -> bool {
        let (bridge, external_room) = self.origin.place();
        if !bridge.is_empty() && (bridge != kept.bridge || external_room != kept.external_room) {
            return false;
        }
        if kept.kind == AnswerKind::Registered {
            return true;
        }
        let gate = self.mesh_gate(user, super::mesh_admin::Kind::CommandLine { changing: false });
        matches!(gate, None | Some(super::mesh_admin::Gate::Run)) && user.holds("SSH_SHELL")
    }

    /// Post an answer, cut to the origin's limit with the rest kept for `more` (for `user_id`, when there is one).
    fn answer(&self, text: &str, preformatted: bool, user_id: Option<&str>) {
        self.post_cut(
            text,
            text.chars().count(),
            preformatted,
            user_id,
            AnswerKind::Registered,
        );
    }

    fn post_cut(&self, text: &str, total: usize, preformatted: bool, user_id: Option<&str>, kind: AnswerKind) {
        let piece = cut(text, self.origin.text_max(), total);
        if let Some(user_id) = user_id {
            let kept = match &piece.rest {
                Some(rest) => {
                    let (bridge, external_room) = self.origin.place();
                    let kept = Kept {
                        rest: rest.clone(),
                        total,
                        kind,
                        bridge: bridge.to_string(),
                        external_room: external_room.to_string(),
                    };
                    keep_more(self.facade, self.room_id, user_id, &kept)
                }
                None => clear_more(self.facade, self.room_id),
            };
            if let Err(error) = kept {
                tracing::error!(
                    "chat command: the rest of an answer in room {} was not kept: {error}",
                    self.room_id
                );
            }
        }
        if let Err(error) = post(self.room_id, &piece.shown, preformatted, Some(self.seq)) {
            tracing::error!(
                "chat command: the node could not answer in room {}: {error}",
                self.room_id
            );
        }
    }

    /// An audit row of a line the node took or refused, as the terminal's (`TerminalSession` of kind `chat`): the
    /// command's name, never its arguments. A row that cannot be written is logged.
    fn audit(&self, user: Option<&User>, text: &str, status: u32) {
        let username = user.map_or("", |user| user.username.as_str());
        tracing::info!(
            "chat command in room {} from {}{}: {text} (exit {status})",
            self.room_id,
            self.origin.audit_name(),
            if username.is_empty() {
                String::new()
            } else {
                format!(" by {username}")
            }
        );
        let written = (|| -> Result<(), LibError> {
            let mut row = self.facade.make_value("moqui.terminal.TerminalSession")?;
            row.set("terminalSessionId", Value::string(crate::user::random_string(22)?));
            if let Some(user) = user {
                row.set("userId", Value::string(&user.user_id));
                row.set("username", Value::string(&user.username));
            }
            row.set("kind", Value::string("chat"));
            row.set("commandLine", Value::string(text));
            row.set("clientIp", Value::string(self.origin.audit_name()));
            row.set("label", Value::string(format!("chat room {}", self.room_id)));
            row.set(
                "remote",
                Value::string(if self.origin.bridge().is_some() { "Y" } else { "N" }),
            );
            let now = crate::user::now_value();
            row.set("fromDate", now.clone());
            row.set("thruDate", now);
            row.set("exitStatus", Value::I64(i64::from(status)));
            row.create(self.facade)?;
            Ok(())
        })();
        if let Err(error) = written {
            tracing::error!(
                "chat command: the audit row of '{text}' in room {} was not written: {error}",
                self.room_id
            );
        }
    }
}

/// The registered commands, validated (`find#ChatCommands`); none when they cannot be read (logged).
fn registered_commands() -> Vec<Registered> {
    let called = crate::service::sync(&format!("{SERVICES}.find#ChatCommands"), &BTreeMap::new());
    let list = match called {
        Ok(out) => out.get("commandList").cloned(),
        Err(error) => {
            tracing::error!(
                "chat command: the registered commands were not read: {}",
                error.message()
            );
            None
        }
    };
    let Some(Value::List(rows)) = list else {
        return Vec::new();
    };
    let field = |row: &Value, name: &str| match row {
        Value::Map(map) => map.get(name).map(to_plain_string).unwrap_or_default(),
        _ => String::new(),
    };
    rows.iter()
        .map(|row| Registered {
            verb: field(row, "verb"),
            service_name: field(row, "serviceName"),
            required_permission: field(row, "requiredPermission"),
            description: field(row, "description"),
            args_hint: field(row, "argsHint"),
            changing: matches!(field(row, "changing").as_str(), "true" | "Y"),
        })
        .filter(|command| !command.verb.is_empty())
        .collect()
}

/// What a confirmation of a command line's command shows and audits: the command and its target, never its arguments'
/// values (a service's name, a cache's, and only the size of a `js` line).
fn shell_summary(verb: &str, args: &str) -> String {
    let first = args.split_whitespace().next().unwrap_or_default();
    let first: String = first.chars().filter(|c| !c.is_control()).take(80).collect();
    match verb {
        "js" => format!("js, {} chars", args.chars().count()),
        "service" if args.trim() != first => format!("service {first} ..."),
        "cache" => format!(
            "cache {}",
            args.split_whitespace().take(2).collect::<Vec<_>>().join(" ")
        ),
        _ => format!("{verb} {first}").trim().to_string(),
    }
}

/// A line of the node in room `room_id`, as its answers are posted (private: no snippet, push text or search
/// document): a mesh admin confirmation's ask, for the line `answers` of the room.
///
/// # Errors
///
/// Why it was not posted.
pub fn post_node_line(room_id: &str, text: &str, answers: Option<i64>) -> Result<(), String> {
    post(room_id, text, false, answers)
}

/// A message of the node in the room, the answer to the line `answers`: it goes to the bridge that line came through, and to
/// no other.
fn post(room_id: &str, text: &str, preformatted: bool, answers: Option<i64>) -> Result<(), String> {
    let mut parameters = BTreeMap::new();
    parameters.insert("chatRoomId".to_string(), Value::string(room_id));
    parameters.insert("senderUserId".to_string(), Value::string(NODE_USER_ID));
    parameters.insert("body".to_string(), Value::string(html_of(text, preformatted)));
    // an answer may hold what a command read: shown in the room only, never in a snippet, a push or the search index
    parameters.insert("privateText".to_string(), Value::Bool(true));
    parameters.insert("answersEventSeq".to_string(), answers.map_or(Value::Null, Value::I64));
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    // Only the server can send private text as the node. The command itself runs as its sender.
    let options = super::call::CallOptions {
        disable_authz: true,
        no_remember_parameters: true,
        ..super::call::CallOptions::default()
    };
    let called = super::call::sync_with("org.moqui.chat.ChatServices.send#Message", &parameters, &options);
    let errors = mark
        .and_then(|mark| ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark)))
        .unwrap_or_default();
    match called {
        Err(error) => Err(error.message().to_string()),
        Ok(_) if !errors.is_empty() => Err(errors.join("; ")),
        Ok(_) => Ok(()),
    }
}

// ---- more ----

/// Keep the rest of a cut answer for the room's next `more`, in place of any kept before.
fn keep_more(facade: &EntityFacade, room_id: &str, user_id: &str, kept: &Kept) -> Result<(), LibError> {
    let total = kept.total;
    let rest: String = if kept.rest.chars().count() > MORE_KEEP_CHARS {
        let head: String = kept.rest.chars().take(MORE_KEEP_CHARS).collect();
        format!("{head}\n(the answer was cut here: {total} chars in all)")
    } else {
        kept.rest.clone()
    };
    let mut row = facade.make_value(MORE)?;
    row.set("chatRoomId", Value::string(room_id));
    row.set("userId", Value::string(user_id));
    row.set("answerKind", Value::string(kept.kind.id()));
    row.set("chatBridgeId", Value::string(&kept.bridge));
    row.set("externalRoomId", Value::string(&kept.external_room));
    row.set("restText", Value::string(rest));
    row.set("totalChars", Value::I64(i64::try_from(total).unwrap_or(i64::MAX)));
    row.set("expireDate", stamp(now_millis() + MORE_KEEP_MINUTES * 60_000));
    row.create_or_update(facade)?;
    Ok(())
}

fn clear_more(facade: &EntityFacade, room_id: &str) -> Result<(), LibError> {
    let found = facade
        .find(MORE)?
        .eq("chatRoomId", Value::string(room_id))
        .disable_authz()
        .one()?;
    if let Some(row) = found {
        row.delete(facade)?;
    }
    Ok(())
}

/// What `more` finds.
enum More {
    /// Nothing: none kept, another user's, or past its time.
    None,
    /// A rest that is not open to where the line came from; it stays.
    NotHere,
    Rest(Kept),
}

/// The kept rest of the room's last answer to `user_id`, taken when `open` lets it.
fn take_more(
    facade: &EntityFacade,
    room_id: &str,
    user_id: &str,
    open: &dyn Fn(&Kept) -> bool,
) -> Result<More, LibError> {
    let Some(row) = facade
        .find(MORE)?
        .eq("chatRoomId", Value::string(room_id))
        .disable_authz()
        .one()?
    else {
        return Ok(More::None);
    };
    let fresh = millis_of(&row, "expireDate").is_some_and(|expire| expire > now_millis());
    let rest = text_of(&row, "restText").unwrap_or_default();
    if !fresh || rest.is_empty() || text_of(&row, "userId").as_deref() != Some(user_id) {
        row.delete(facade)?;
        return Ok(More::None);
    }
    let total = int_of(&row, "totalChars")
        .and_then(|total| usize::try_from(total).ok())
        .unwrap_or_else(|| rest.chars().count());
    let kept = Kept {
        rest,
        total,
        kind: if text_of(&row, "answerKind").as_deref() == Some(AnswerKind::Registered.id()) {
            AnswerKind::Registered
        } else {
            AnswerKind::CommandLine
        },
        bridge: text_of(&row, "chatBridgeId").unwrap_or_default(),
        external_room: text_of(&row, "externalRoomId").unwrap_or_default(),
    };
    if !open(&kept) {
        return Ok(More::NotHere);
    }
    row.delete(facade)?;
    Ok(More::Rest(kept))
}

// ---- the framework's registered commands ----

fn flag(parameters: &Parameters, key: &str) -> bool {
    matches!(parameters.get(key), Some(Value::Bool(true)))
        || param(parameters, key).is_some_and(|text| text == "true" || text == "Y")
}

/// `run#Help`: the commands this user may use here: the registered ones whose permission they hold, `more`, `assist`
/// from a local session for a user of the agents, and the command line's when it is open to them.
fn run_help(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let bridged = flag(parameters, "bridged");
    let permitted = |permission: &str| crate::user::has_permission(permission).unwrap_or(false);
    let mut lines: Vec<String> = Vec::new();
    for command in registered_commands() {
        if !permitted(&command.required_permission) {
            continue;
        }
        let usage = if command.args_hint.is_empty() {
            command.verb.clone()
        } else {
            format!("{} {}", command.verb, command.args_hint)
        };
        lines.push(format!("{usage}: {}", command.description));
    }
    lines.push("more: the rest of a long answer".to_string());
    if !bridged && permitted("AgentUse") {
        lines.push("assist <instructions>: hand them to an agent, which answers here".to_string());
    }
    if flag(parameters, "commandLine") {
        lines.push("service <name> [json]: call a service".to_string());
        lines.push("entity <name> [json]: find up to 100 rows".to_string());
        lines.push("js <code>: one line of JavaScript with ec".to_string());
        lines.push("cache clear [name]: clear one cache, or all".to_string());
    }
    Ok(BTreeMap::from([("text".to_string(), Value::string(lines.join("\n")))]))
}

/// `run#Status`: the server and the user, in one short answer.
fn run_status(_parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let instance = current_factory()
        .and_then(|factory| crate::cluster::instance_id(&factory))
        .unwrap_or_else(|| "(not started)".to_string());
    let username = crate::user::current_username().ok().flatten().unwrap_or_default();
    let purpose = if crate::web::is_production() {
        "production"
    } else {
        "not production"
    };
    let text = format!(
        "MR-Moqui {} ({purpose})\ninstance {instance}\nuser {username}",
        env!("CARGO_PKG_VERSION")
    );
    Ok(BTreeMap::from([("text".to_string(), Value::string(text))]))
}

#[cfg(test)]
#[path = "chat_command_tests.rs"]
mod tests;
