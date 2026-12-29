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

//! Answers from published articles for accounts from outside (`org.moqui.agent.OutsideServices`, docs/ai/Outside-Answers.md).
//!
//! Every other way to a model is refused to such an account ([`moqui_core::user::models_refused`]), and this is no way around
//! that: one question is counted, the articles come from the service the conf names and never from the caller, one call of a
//! fixed largest size is made to the model bound to [`FEATURE`], and what comes back is checked and given with this server's
//! own links. The call to the provider is private to this file. Each check allows, so one that cannot be made refuses.
//!
//! The words of a question and its answer are kept in [`QUESTION`] alone, for [`KEPT_DAYS`]; no log line, call record or error
//! of this file has them. What the page that asks does with the answer is its own: one that keeps it for its next request in
//! the web session has it in the session's row until that ends.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::{ErrorKind, ExecutionContext};
use moqui_core::entity::EntityFacade;
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;
use moqui_core::service::call::{sync_checked, CallOptions as ServiceOptions};
use moqui_core::transaction::TransactionAttribute;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value, ValueMap};
use moqui_lib::sync::{lock, wait_timeout};
use regex::Regex;
use serde_json::{json, Value as Json};

use crate::conf::ReasoningLevel;
use crate::provider::{self, CallOptions, Finish, Message, ModelRequest, Recorder, ResponseSchema};
use crate::registry::{self, Target, Verdict, Want};
use crate::usage::CallSource;
use crate::{text_of, LlmFacade};

/// The feature whose binding names the model. No tier and no default takes its place.
pub const FEATURE: &str = "outside-answer";
const QUESTION: &str = "moqui.agent.AgentOutsideQuestion";
/// The framework's fixed rules, in its `prompt/`.
const RULES: &str = "outside-answer.md";
/// `llm-facade/outside-answers`.
const CONF: &str = "llm-facade/outside-answers";

/// How long the asker is told that the words are kept, a constant for that reason; a row is deleted a day before, as the
/// job runs daily, and none older is read.
const KEPT_DAYS: i64 = 14;
const DAY: i64 = 86_400_000;

/// The most characters of a question and of an answer.
const QUESTION_CHARS: usize = 300;
const ANSWER_CHARS: usize = 1_200;
/// What one call may be made of, whatever the source service gives.
const ARTICLES: usize = 5;
const ARTICLE_CHARS: usize = 4_000;
const OTHER_LINKS: usize = 5;
const TITLE_CHARS: usize = 200;
const MAX_OUTPUT: u32 = 600;
/// The most links of an answer.
const LINKS: usize = 3;
const CALL_LIMIT: Duration = Duration::from_secs(45);
/// How long a row that is still `asked` counts as in progress: its server may have stopped.
const IN_PROGRESS_MILLIS: i64 = 90_000;
/// How long a question waits for another of this process to be counted.
const GATE_WAIT: Duration = Duration::from_secs(2);
/// What stands for an address or a number the model wrote.
const SEE_LINK: &str = "(see the link)";

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, Error>;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, ask_question)?;
    rust_service!(map, get_question)
}

/// How a question ended, as `ask#Question` answers it and its row keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Answered,
    NotFound,
    NoArticle,
    Invalid,
    Notice,
    TooMany,
    Busy,
    Unavailable,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            State::Answered => "answered",
            State::NotFound => "notFound",
            State::NoArticle => "noArticle",
            State::Invalid => "invalid",
            State::Notice => "notice",
            State::TooMany => "tooMany",
            State::Busy => "busy",
            State::Unavailable => "unavailable",
        }
    }
}

/// `llm-facade/outside-answers`, as it is now.
#[derive(Clone, Debug, PartialEq, Eq)]
struct OutsideConf {
    enabled: bool,
    sources_service: String,
    brief: String,
    remote_origin: String,
    limits: Limits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Limits {
    user_per_minute: u32,
    user_daily: u32,
    site_daily: u32,
    max_concurrent: u32,
}

impl OutsideConf {
    fn read() -> Self {
        let setting = |name: &str| moqui_core::context::conf_env::setting(&format!("{CONF}@{name}"));
        // 0 allows nothing, and so does what is no number
        let limit = |name: &str| {
            let text = setting(name);
            let limit = text.parse::<u32>().unwrap_or(0);
            if limit == 0 {
                tracing::error!("{CONF}@{name} is {text:?}, so no question is answered");
            }
            limit
        };
        let enabled = setting("enabled") == "true";
        Self {
            enabled,
            sources_service: setting("sources-service"),
            brief: setting("brief"),
            remote_origin: setting("remote-origin"),
            limits: if enabled {
                Limits {
                    user_per_minute: limit("user-per-minute"),
                    user_daily: limit("user-daily"),
                    site_daily: limit("site-daily"),
                    max_concurrent: limit("max-concurrent"),
                }
            } else {
                Limits {
                    user_per_minute: 0,
                    user_daily: 0,
                    site_daily: 0,
                    max_concurrent: 0,
                }
            },
        }
    }
}

/// What `ask#Question` answers.
#[derive(Clone, Debug, PartialEq)]
struct Outcome {
    state: State,
    answer: String,
    links: Vec<Link>,
    host: String,
}

impl Outcome {
    fn of(state: State) -> Self {
        Self {
            state,
            answer: String::new(),
            links: Vec::new(),
            host: String::new(),
        }
    }

    fn into_map(self) -> BTreeMap<String, Value> {
        let link = |link: &Link| {
            Value::Map(ValueMap::from_iter([
                ("title".to_string(), Value::string(&link.title)),
                ("url".to_string(), Value::string(&link.url)),
            ]))
        };
        BTreeMap::from([
            ("state".to_string(), Value::string(self.state.as_str())),
            ("answer".to_string(), Value::string(&self.answer)),
            ("links".to_string(), Value::List(self.links.iter().map(link).collect())),
            ("host".to_string(), Value::string(&self.host)),
        ])
    }
}

/// A page an answer may point to. The id is what the model names it by.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Link {
    id: String,
    title: String,
    url: String,
}

/// An article the source service found: `link.id` is `a1`, `a2` and on, `own_id` its own.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Article {
    link: Link,
    own_id: String,
    text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Sources {
    articles: Vec<Article>,
    links: Vec<Link>,
}

fn text(parameters: &Parameters, key: &str) -> String {
    let value = parameters.get(key).filter(|value| !is_empty(value));
    value.map(to_plain_string).unwrap_or_default().trim().to_string()
}

/// `text` as its reader sees it: nothing hidden in it, and of the control characters the line break alone.
fn seen(text: &str) -> String {
    let (text, _) = moqui_lib::visible::visible_text(text);
    let text: String = text.chars().filter(|ch| *ch == '\n' || !ch.is_control()).collect();
    text.trim().to_string()
}

/// `ask#Question`: one question of the current user. Only who may not ask, and a transaction that is open, are errors.
fn ask_question(parameters: &Parameters, facade: &EntityFacade) -> Out {
    // the whole of it would hold a connection while a model answers, and its row would not be counted by others
    if moqui_core::transaction::thread_in_transaction() {
        return Err(Error::new(
            "ask#Question is called with a transaction open: call it where none is (a transition with \
             begin-transaction=\"false\")",
        ));
    }
    let user_id = moqui_core::user::current_user_id()?.unwrap_or_default();
    if !moqui_core::user::outside_answer_allowed(&user_id) {
        return Err(crate::refused(
            ErrorKind::Unauthorized,
            "This account may not ask questions here",
        ));
    }
    let outcome = ask(
        facade,
        &user_id,
        &seen(&text(parameters, "question")),
        &text(parameters, "shownHost"),
    );
    Ok(outcome.into_map())
}

fn ask(facade: &EntityFacade, user_id: &str, question: &str, shown_host: &str) -> Outcome {
    let conf = OutsideConf::read();
    if !conf.enabled {
        return Outcome::of(State::Unavailable);
    }
    let Some(system) = system_text(&conf) else {
        return Outcome::of(State::Unavailable);
    };
    if question.is_empty() || question.chars().count() > QUESTION_CHARS {
        return Outcome::of(State::Invalid);
    }
    let Some(_asking) = Asking::begin(user_id) else {
        return Outcome::of(State::Busy);
    };
    let Some(llm) = ExecutionContext::with_current(|ec| crate::facade(ec.factory())) else {
        return Outcome::of(State::Unavailable);
    };
    let (target, host) = match target(&llm, facade, &conf.remote_origin) {
        Ok(found) => found,
        Err(why) => {
            tracing::error!("a question of a person from outside is not answered: {why}");
            return Outcome::of(State::Unavailable);
        }
    };
    if let Some(host) = host.filter(|host| host != shown_host) {
        return Outcome {
            host,
            ..Outcome::of(State::Notice)
        };
    }
    let now = jiff::Timestamp::now().as_millisecond();
    let question_id = match take(facade, conf.limits, user_id, question, now) {
        Ok(Ok(question_id)) => question_id,
        Ok(Err(state)) => return Outcome::of(state),
        Err(error) => {
            tracing::error!("a question of a person from outside was not counted, so it is not answered: {error}");
            return Outcome::of(State::Unavailable);
        }
    };
    let (outcome, found) = answer(&llm, facade, &conf, &target, system, question);
    let model = (outcome.state != State::NoArticle && found.is_some()).then_some(target.model.id.as_str());
    tracing::info!("outside question {question_id}: {}", outcome.state.as_str());
    if let Err(error) = store(facade, &question_id, &outcome, &found.unwrap_or_default(), model) {
        tracing::error!("the end of outside question {question_id} was not stored: {error}");
    }
    outcome
}

/// Find the articles, ask the model once, and check what it says. Out too: what was found, `None` when that failed.
fn answer(
    llm: &LlmFacade,
    facade: &EntityFacade,
    conf: &OutsideConf,
    target: &Target,
    system: Vec<String>,
    question: &str,
) -> (Outcome, Option<Sources>) {
    let Some(sources) = sources(&conf.sources_service, question) else {
        return (Outcome::of(State::Unavailable), None);
    };
    if sources.articles.is_empty() {
        return (Outcome::of(State::NoArticle), Some(sources));
    }
    let schema = answer_schema(&sources);
    let request = request(facade, target, system, &sources, question, &schema);
    let reply = call_model(llm, facade, target, &request);
    let outcome = match reply.finish {
        Finish::Stop => checked(&reply.text, &schema, &sources),
        other => {
            let why = other.error().map_or(other.as_str(), |error| error.class.as_str());
            tracing::warn!("model {} gave a person from outside no answer: {why}", target.model.id);
            Outcome::of(State::Unavailable)
        }
    };
    (outcome, Some(sources))
}

/// The one call to a provider for an account from outside: one attempt, with nothing of who asks and nothing kept of what
/// was said, not even by the content log.
fn call_model(llm: &LlmFacade, facade: &EntityFacade, target: &Target, request: &ModelRequest) -> provider::Reply {
    let mut options = CallOptions::new(CallSource::Api);
    options.max_attempts = 1;
    options.length_retry = false;
    options.log_content = false;
    options.deadline = Some(Instant::now() + CALL_LIMIT);
    options.recorder = Some(Recorder { llm, facade });
    provider::call(target, request, &mut options)
}

/// The users with a question in progress in this process.
static ASKING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// A user's place in [`ASKING`], given back when it is dropped.
struct Asking(String);

impl Asking {
    fn begin(user_id: &str) -> Option<Self> {
        lock(&ASKING)
            .insert(user_id.to_string())
            .then(|| Self(user_id.to_string()))
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        lock(&ASKING).remove(&self.0);
    }
}

/// The framework's rules and the site's brief; `None` (logged) when the service or either text is missing.
fn system_text(conf: &OutsideConf) -> Option<Vec<String>> {
    if conf.sources_service.is_empty() || conf.brief.is_empty() {
        tracing::error!("{CONF} is enabled with no sources-service or no brief, so no question is answered");
        return None;
    }
    let read = |what: &str, text: Result<String, String>| match text.map(|text| crate::prompt::prompt_text(&text)) {
        Ok(text) if !text.is_empty() => Some(text),
        Ok(_) => {
            tracing::error!("{what} is empty, so no question is answered");
            None
        }
        Err(error) => {
            tracing::error!("{what} could not be read, so no question is answered: {error}");
            None
        }
    };
    let (rules, brief) = ExecutionContext::with_current(|ec| {
        let rules = ec.factory().framework_dir().join("prompt").join(RULES);
        (
            moqui_lib::vfs::read_to_string(rules).map_err(|error| error.to_string()),
            ec.factory()
                .resource()
                .location_text(&conf.brief)
                .map_err(|error| error.to_string()),
        )
    })?;
    Some(vec![
        read("the framework's prompt/outside-answer.md", rules)?,
        read(&format!("{CONF}@brief {}", conf.brief), brief)?,
    ])
}

/// The model that answers, and the host to name in the notice when it is the one at `remote_origin`. The binding's model,
/// else its fallback, each only when it is inside this organization's network or at that origin, whatever a row says of its
/// endpoint.
///
/// # Errors
///
/// Returns why there is none.
fn target(llm: &LlmFacade, facade: &EntityFacade, remote_origin: &str) -> Result<(Target, Option<String>), String> {
    let remote = match remote_origin {
        "" => None,
        origin => Some(remote_host(origin).ok_or_else(|| format!("{CONF}@remote-origin is no https origin"))?),
    };
    let want = Want {
        feature: Some(FEATURE),
        reasoning: Some(ReasoningLevel::None),
        local_only: remote.is_none(),
        ..Want::default()
    };
    let resolve = |want: &Want<'_>| llm.resolve(facade, want).map_err(|error| error.to_string());
    let accept = |mut target: Target| {
        if provider::inside_only(&target) {
            target.endpoint.direct = !target.endpoint.protocol.in_process();
            for member in &mut target.endpoint.members {
                member.endpoint.direct = true;
            }
            return Ok((target, None));
        }
        match &remote {
            Some(host) if provider::goes_to(&target).all(|endpoint| at_origin(endpoint, remote_origin)) => {
                Ok((target, Some(host.clone())))
            }
            _ => Err(format!(
                "model {} is neither at an address inside this organization's network nor at {CONF}@remote-origin",
                target.model.id
            )),
        }
    };
    let first = resolve(&want)?;
    let fell_back = first.fell_back_from.is_some();
    accept(first).or_else(|why| {
        let registry = llm.registry(facade);
        let binding = registry.bindings.get(FEATURE).map(|binding| &binding.conf);
        let fallback = binding.and_then(|binding| binding.fallback.as_deref());
        let Some(fallback) = fallback.filter(|_| !fell_back) else {
            return Err(why);
        };
        let mut second = resolve(&Want {
            feature: None,
            model: Some(fallback),
            local_only: registry.local_only(Some(FEATURE), want.local_only),
            ..want.clone()
        })
        .map_err(|second| format!("{why}; fallback {second}"))?;
        second.feature = Some(FEATURE.to_string());
        accept(second).map_err(|second| format!("{why}; fallback {second}"))
    })
}

/// The host, with a port that is not the usual one, of an https origin; `None` for anything else, a path among it.
fn remote_host(origin: &str) -> Option<String> {
    let bare = origin.strip_suffix('/').unwrap_or(origin);
    let bare = bare.strip_suffix(":443").unwrap_or(bare);
    let named = registry::origin(bare);
    let host = named.strip_prefix("https://").filter(|host| !host.is_empty())?;
    (bare.eq_ignore_ascii_case(&named) && moqui_lib::http::host_and_port(bare).is_some()).then(|| host.to_string())
}

/// Whether a request to `endpoint` goes to `origin`: as its URL is written, and as the client reads it.
fn at_origin(endpoint: &crate::conf::EndpointConf, origin: &str) -> bool {
    !endpoint.protocol.in_process()
        && registry::origin(&endpoint.url) == registry::origin(origin)
        && moqui_lib::http::url_under_base(&endpoint.request_url(), origin)
}

/// Whether a question of this process is being counted.
static COUNTING: Mutex<bool> = Mutex::new(false);
static COUNTED: Condvar = Condvar::new();

/// The one place in this process for a question being counted, given back when it is dropped. Questions wait here rather than
/// each on a database connection, and a database without row locks still counts right.
struct Gate;

impl Gate {
    fn enter() -> Option<Self> {
        let deadline = Instant::now() + GATE_WAIT;
        let mut counting = lock(&COUNTING);
        while *counting {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            counting = wait_timeout(&COUNTED, counting, left).0;
        }
        *counting = true;
        Some(Self)
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        *lock(&COUNTING) = false;
        COUNTED.notify_one();
    }
}

/// Count the question and store it as `asked` ([`count_and_store`]), one at a time in this process.
///
/// # Errors
///
/// Returns an error when it could not be counted or stored: then it is not to be answered.
fn take(
    facade: &EntityFacade,
    limits: Limits,
    user_id: &str,
    question: &str,
    now: i64,
) -> Result<Result<String, State>, Error> {
    let Some(_gate) = Gate::enter() else {
        return Ok(Err(State::Busy));
    };
    count_and_store(facade, limits, user_id, question, now)
}

/// The counting itself, in one short transaction that every server of the cluster waits for: the [`Gate`] is of this process
/// alone, so on several servers the limits hold by the lock on the row. Out: the id of the question, or the state it is
/// refused with. Every question stored counts, one that ends with no answer too.
fn count_and_store(
    facade: &EntityFacade,
    limits: Limits,
    user_id: &str,
    question: &str,
    now: i64,
) -> Result<Result<String, State>, Error> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let transactions = facade.transactions_for(QUESTION)?;
    transactions.run(TransactionAttribute::ForceNew, None, || {
        facade.lock_named_row("OutsideQuestion", "site")?;
        let count = |since: i64, of_user: bool, asked: bool| -> Result<i64, Error> {
            let mut find = facade
                .find(QUESTION)?
                .condition(Condition::greater("askedDate", stamp(now - since)));
            if of_user {
                find = find.eq("userId", Value::string(user_id));
            }
            if asked {
                find = find.eq("statusCode", Value::string("asked"));
            }
            find.use_cache(false).count()
        };
        let over = |count: i64, limit: u32| count >= i64::from(limit);
        if over(count(60_000, true, false)?, limits.user_per_minute)
            || over(count(DAY, true, false)?, limits.user_daily)
        {
            return Ok(Err(State::TooMany));
        }
        if over(count(DAY, false, false)?, limits.site_daily)
            || over(count(IN_PROGRESS_MILLIS, true, true)?, 1)
            || over(count(IN_PROGRESS_MILLIS, false, true)?, limits.max_concurrent)
        {
            return Ok(Err(State::Busy));
        }
        let mut row = facade.make_value(QUESTION)?;
        row.set_sequenced_id_primary(facade)?;
        let question_id = text_of(&row, "questionId").ok_or_else(|| Error::new("the question got no id"))?;
        row.set("userId", Value::string(user_id));
        row.set("askedDate", stamp(now));
        row.set("statusCode", Value::string("asked"));
        row.set("question", Value::string(question));
        row.create(facade)?;
        Ok(Ok(question_id))
    })
}

fn stamp(millis: i64) -> Value {
    moqui_core::user::stamp_value(millis)
}

/// Write how a question ended into its row.
fn store(
    facade: &EntityFacade,
    question_id: &str,
    outcome: &Outcome,
    sources: &Sources,
    model_id: Option<&str>,
) -> Result<(), Error> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let found: Vec<Json> = sources
        .articles
        .iter()
        .map(|article| json!({"id": article.own_id, "title": article.link.title}))
        .collect();
    facade
        .transactions_for(QUESTION)?
        .run(TransactionAttribute::ForceNew, None, || {
            let find = facade.find(QUESTION)?.eq("questionId", Value::string(question_id));
            find.update_all([
                ("statusCode".to_string(), Value::string(outcome.state.as_str())),
                ("answer".to_string(), Value::string(&outcome.answer)),
                ("sources".to_string(), Value::string(Json::Array(found).to_string())),
                ("modelId".to_string(), model_id.map_or(Value::Null, Value::string)),
                ("answeredDate".to_string(), moqui_core::user::now_value()),
            ])
        })
        .map(|_| ())
}

/// What the conf's source service finds for the question, with the asker's own permissions; `None` when it fails. Its errors
/// are taken out of the message facade, since the question ends with a state and not with an error; they may quote it, so
/// only their kind is logged here.
fn sources(service: &str, question: &str) -> Option<Sources> {
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    let parameters = BTreeMap::from([("question".to_string(), Value::string(question))]);
    let options = ServiceOptions {
        no_remember_parameters: true,
        ..ServiceOptions::default()
    };
    let found = sync_checked(service, &parameters, &options);
    if let Some(mark) = mark {
        ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark));
    }
    match found {
        Ok(found) => Some(read_sources(&found)),
        Err(error) => {
            let kind = ErrorKind::of(&error);
            tracing::error!("the source service {service} failed ({kind:?}), so a question is not answered");
            None
        }
    }
}

fn read_sources(found: &BTreeMap<String, Value>) -> Sources {
    let items = |key: &str| -> Vec<&ValueMap> {
        let Some(Value::List(list)) = found.get(key) else {
            return Vec::new();
        };
        list.iter()
            .filter_map(|item| match item {
                Value::Map(map) => Some(map),
                _ => None,
            })
            .collect()
    };
    let field = |map: &ValueMap, key: &str| {
        let value = map.get(key).filter(|value| !value.is_null());
        value.map(to_plain_string).unwrap_or_default().trim().to_string()
    };
    let title = |map: &ValueMap| one_line(&field(map, "title"));
    let mut sources = Sources::default();
    for item in items("articles") {
        let (own_id, title, url) = (field(item, "id"), title(item), field(item, "url"));
        let text: String = field(item, "text").chars().take(ARTICLE_CHARS).collect();
        if own_id.is_empty() || title.is_empty() || text.is_empty() || !is_address(&url) {
            tracing::warn!("an article without an id, a title, a text or an address is left out of an answer");
            continue;
        }
        let id = format!("a{}", sources.articles.len() + 1);
        sources.articles.push(Article {
            link: Link { id, title, url },
            own_id,
            text,
        });
        if sources.articles.len() == ARTICLES {
            break;
        }
    }
    for item in items("links") {
        let (id, title, url) = (field(item, "id"), title(item), field(item, "url"));
        let taken = sources.links.iter().any(|link| link.id == id);
        if taken || !is_link_id(&id) || title.is_empty() || !is_address(&url) {
            tracing::warn!("a link without an id of its own, a title or an address is left out of an answer");
            continue;
        }
        sources.links.push(Link { id, title, url });
        if sources.links.len() == OTHER_LINKS {
            break;
        }
    }
    sources
}

fn one_line(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = seen(&text);
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").chars().take(TITLE_CHARS).collect()
}

/// A short word that is no id of an article.
fn is_link_id(id: &str) -> bool {
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_';
    let article = id
        .strip_prefix('a')
        .is_some_and(|rest| rest.chars().all(|ch| ch.is_ascii_digit()));
    !id.is_empty() && id.len() <= 40 && id.chars().all(word) && !article
}

/// A path of this site, or an http or https address: what may be a link's. White space and control characters are in none: a
/// browser drops some of them, and would read another address (`/<tab>/evil.example`).
fn is_address(url: &str) -> bool {
    if url.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return false;
    }
    if let Some(rest) = url.strip_prefix('/') {
        return !rest.starts_with(['/', '\\']);
    }
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://")) && moqui_lib::http::host_and_port(url).is_some()
}

/// What the reply must be: the ids it may name are those of this question's articles and links.
fn answer_schema(sources: &Sources) -> Json {
    let articles = sources.articles.iter().map(|article| &article.link);
    let ids: Vec<&str> = articles.chain(&sources.links).map(|link| link.id.as_str()).collect();
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["found", "answer", "links"],
        "properties": {
            "found": {"type": "boolean"},
            "answer": {"type": "string"},
            "links": {"type": "array", "items": {"type": "string", "enum": ids}},
        },
    })
}

/// The request: the rules and the brief, then one message with the articles, the other links and the question, each as text
/// from outside. Nothing of the asker or the organization is in it.
fn request(
    facade: &EntityFacade,
    target: &Target,
    system: Vec<String>,
    sources: &Sources,
    question: &str,
    schema: &Json,
) -> ModelRequest {
    let untrusted = crate::prompt::untrusted;
    let mut parts: Vec<String> = sources
        .articles
        .iter()
        .map(|article| {
            let text = format!("{}\n\n{}", article.link.title, article.text);
            untrusted(&format!("article {}", article.link.id), &text)
        })
        .collect();
    if !sources.links.is_empty() {
        let lines = sources.links.iter().map(|link| format!("{}: {}", link.id, link.title));
        parts.push(untrusted("other links", &lines.collect::<Vec<_>>().join("\n")));
    }
    parts.push(untrusted("question", question));
    let mut request = ModelRequest {
        system,
        history: vec![Message::user(parts.join("\n\n"))],
        reasoning: Some(ReasoningLevel::None),
        max_output: Some(MAX_OUTPUT),
        ..ModelRequest::default()
    };
    let verdict = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        registry::capabilities(facade, &target.model.id)
            .ok()
            .and_then(|verdicts| verdicts.get("json-schema").map(|verdict| verdict.verdict))
    };
    if verdict == Some(Verdict::No) {
        request.system.push(format!(
            "Answer with only one JSON value that follows this JSON schema, with no other text:\n{schema}"
        ));
    } else {
        request.response_schema = Some(ResponseSchema {
            name: "answer".to_string(),
            schema: schema.clone(),
            strict: false,
        });
    }
    request
}

/// The answer in a reply that ended as it should: what of it may be shown, with this server's titles and addresses.
fn checked(reply: &str, schema: &Json, sources: &Sources) -> Outcome {
    let unavailable = || Outcome::of(State::Unavailable);
    let fits = |value: Json| provider::check_schema(&value, schema).map(|()| value);
    let Ok(value) = provider::reply_json(reply).and_then(fits) else {
        // what is wrong with it would quote it
        tracing::warn!("a reply for a person from outside does not follow the schema");
        return unavailable();
    };
    let mut ids: Vec<&str> = Vec::new();
    for id in value["links"].as_array().into_iter().flatten().filter_map(Json::as_str) {
        if !ids.contains(&id) && ids.len() < LINKS {
            ids.push(id);
        }
    }
    let article = |id: &str| {
        sources
            .articles
            .iter()
            .map(|article| &article.link)
            .find(|link| link.id == id)
    };
    let other = |id: &str| sources.links.iter().find(|link| link.id == id);
    if value["found"] != true || !ids.iter().any(|id| article(id).is_some()) {
        return Outcome::of(State::NotFound);
    }
    let answer = value["answer"].as_str().unwrap_or_default();
    let answer = without_addresses(&without_ids(answer, sources));
    if answer.is_empty() {
        return Outcome::of(State::NotFound);
    }
    if answer.chars().count() > ANSWER_CHARS {
        tracing::warn!("a reply for a person from outside is too long");
        return unavailable();
    }
    Outcome {
        state: State::Answered,
        answer,
        links: ids
            .into_iter()
            .filter_map(|id| article(id).or_else(|| other(id)))
            .cloned()
            .collect(),
        host: String::new(),
    }
}

/// Web addresses with a scheme or `www`, mail addresses, and names that read as a host.
static ADDRESSES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i:\b[a-z][a-z0-9+.-]*://\S+|\bwww\.\S+|\b(?:mailto|tel|sms):\S+)",
        r"|[\w.%+-]+@[\w-]+(?:\.[\w-]+)+",
        r"|\b(?:[\w-]+\.)+(?:[a-z]{2,24}|[A-Z]{2,24})\b(?:[/?#:]\S*)?",
    ))
    .expect("the pattern of addresses")
});
/// Seven digits or more with what is written between those of a phone number.
static NUMBERS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\+?\d[\d\s().\-\u{2010}-\u{2015}/]{5,}\d").expect("the pattern of phone numbers"));
static DATES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\b(?:\d{4}-\d{2}-\d{2}|\d{1,2}[./-]\d{1,2}[./-](?:19|20)\d{2}",
        // from one year to another
        r"|(?:19|20)\d{2} ?[-\u{2010}-\u{2015}/] ?(?:19|20)\d{2})\b",
    ))
    .expect("the pattern of dates")
});

/// `answer` without the ids of what it is from, which say nothing to its reader and which a model writes all the same: those in
/// brackets, and a line that has nothing else but a word before them ("Links: a1, support").
fn without_ids(answer: &str, sources: &Sources) -> String {
    let articles = sources.articles.iter().map(|article| &article.link);
    let ids: Vec<String> = articles
        .chain(&sources.links)
        .map(|link| regex::escape(&link.id))
        .collect();
    let ids = format!(r"(?:{0})(?:(?:[ ,;]|and|&)+(?:{0}))*", ids.join("|"));
    let pattern = |pattern: String| Regex::new(&pattern).expect("a pattern of a question's ids");
    let bracketed = pattern(format!(r":?[ \t]*\[[ \t]*{ids}[ \t]*\]"));
    let alone = pattern(format!(r"(?m)^[ \t*-]*(?:[\p{{L}}]+:)?[ \t]*{ids}[ \t]*\.?[ \t]*$\n?"));
    let answer = bracketed.replace_all(answer, "");
    alone.replace_all(&answer, "").into_owned()
}

/// `text` as its reader sees it ([`seen`]), and no web address, mail address or phone number the model wrote:
/// where to go is told by the links alone.
fn without_addresses(text: &str) -> String {
    let text = seen(text);
    let text = ADDRESSES.replace_all(&text, SEE_LINK);
    let text = NUMBERS.replace_all(&text, |found: &regex::Captures<'_>| {
        let number = &found[0];
        // dates stay, one with a time or another date after it too
        let rest = DATES.replace_all(number, "");
        if rest.chars().filter(|ch| ch.is_numeric()).count() < 7 {
            number.to_string()
        } else {
            SEE_LINK.to_string()
        }
    });
    text.trim().to_string()
}

/// Delete the questions a day before they are as old as the asker was told ([`KEPT_DAYS`]). Out: how many.
///
/// # Errors
///
/// Returns an error when they could not be deleted.
pub(crate) fn clean(facade: &EntityFacade, now: i64) -> Result<u64, Error> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let old = Condition::or(vec![
        Condition::less("askedDate", stamp(now - (KEPT_DAYS - 1) * DAY)),
        Condition::is_null("askedDate"),
    ]);
    let deleted = facade
        .transactions_for(QUESTION)?
        .run(TransactionAttribute::ForceNew, None, || {
            facade.find(QUESTION)?.condition(old).delete_all()
        })?;
    Ok(u64::try_from(deleted).unwrap_or(0))
}

/// `get#Question`: the words of one question, for staff with AgentAudit; each reading is written to `AgentAuditLog` before
/// they are given. No agent reads them, whoever it works for.
fn get_question(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let refused = |why: &str| Err(crate::refused(ErrorKind::Unauthorized, why));
    let reader = moqui_core::user::current_user_id()?.unwrap_or_default();
    if reader.is_empty() || !moqui_core::user::has_permission("AgentAudit").unwrap_or(false) {
        return refused("The questions of people from outside need the AgentAudit permission");
    }
    // an agent of this server, one of another program, or work that either left
    if ExecutionContext::with_current(|ec| ec.agent_origin())
        .flatten()
        .is_some()
    {
        return refused("The questions of people from outside are not for agents");
    }
    let question_id = text(parameters, "questionId");
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let oldest = stamp(jiff::Timestamp::now().as_millisecond() - KEPT_DAYS * DAY);
    let row = facade
        .find(QUESTION)?
        .eq("questionId", Value::string(&question_id))
        .condition(Condition::greater("askedDate", oldest))
        .use_cache(false)
        .one()?;
    let Some(row) = row else {
        return Err(crate::refused(
            ErrorKind::NotFound,
            format!("There is no question {question_id}, or it is no longer kept"),
        ));
    };
    let mut log = facade.make_value("moqui.agent.AgentAuditLog")?;
    log.set_sequenced_id_primary(facade)?;
    log.set("auditorUserId", Value::string(&reader));
    log.set("targetUserId", row.get("userId").cloned().unwrap_or(Value::Null));
    log.set("reason", Value::string(format!("outside question {question_id}")));
    log.set("auditDate", moqui_core::user::now_value());
    log.create(facade)?;
    Ok([
        "userId",
        "askedDate",
        "statusCode",
        "question",
        "answer",
        "sources",
        "modelId",
    ]
    .into_iter()
    .map(|name| (name.to_string(), row.get(name).cloned().unwrap_or(Value::Null)))
    .collect())
}

#[cfg(test)]
#[path = "outside_tests.rs"]
mod tests;
