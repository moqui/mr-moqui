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

//! `search` (plans/archive/LLM-A2A-Assist.md 7.3 and 7.7): what the search box finds, as the user. The provider groups come
//! from the webroot's `shellSearch` transition (`sri.getShellSearch`, the `palette-source` services of the apps the
//! user may open, each in its app's context); Screens and Actions come from the shell data (the menus to depth two and
//! the palette actions) ranked with Java's browse weights: a title word 80, the screen's name 40, a parent's title 10,
//! the whole text in the title, as written or word for word with a plural for a singular, +200, a component alias of
//! a word half of its weight ([`SkillIndex::alias_words`]), and
//! a component's phrase alias of the whole text ("user groups") every word and +190 on the screen its term titles,
//! just below a title that holds the text itself.
//! The answer is one line a hit, at most `limit` (5, up to 10) a group, with a `more:` line where a group has more.

use std::collections::BTreeMap;

use moqui_lib::object::Value;
use serde_json::Value as Json;

use super::apps::{self, ShellEntry};
use super::format::ToolError;
use super::schema::{object, Property};
use super::{AgentTool, Classification, ToolOutcome, ToolSpec};
use crate::run::context::TurnContext;
use crate::skills::SkillIndex;

const DEFAULT_LIMIT: usize = 5;
const MAX_LIMIT: usize = 10;

pub struct Search(ToolSpec);

impl Default for Search {
    fn default() -> Self {
        let mut schema = object(&[
            Property::required("text", "string", "A few plain words or an id"),
            Property::optional("groups", "array", "Only these groups, e.g. Screens"),
            Property::optional("limit", "integer", "Hits a group, at most 10"),
        ]);
        schema["properties"]["groups"]["items"] = serde_json::json!({"type": "string"});
        Self(ToolSpec::new(
            "search",
            "Find records, people, messages, screens, actions and saved finds the user may open, as the search box does; 5 hits a group.",
            schema,
            Classification::Read,
        ))
    }
}

impl AgentTool for Search {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let text = args
            .get("text")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if text.is_empty() {
            return ToolError::new("no_text", "Call search with a few plain words or an id in text.").outcome();
        }
        let limit = args
            .get("limit")
            .and_then(Json::as_u64)
            .and_then(|limit| usize::try_from(limit).ok())
            .filter(|limit| *limit > 0)
            .map_or(DEFAULT_LIMIT, |limit| limit.min(MAX_LIMIT));
        let wanted: Vec<String> = args
            .get("groups")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .map(|group| group.trim().to_lowercase())
            .filter(|group| !group.is_empty())
            .collect();
        let wants = |group: &str, label: &str| {
            wanted.is_empty()
                || wanted
                    .iter()
                    .any(|name| name == &group.to_lowercase() || name == &label.to_lowercase())
        };
        let index = apps::factory()
            .map(|factory| SkillIndex::with_aliases(&factory))
            .unwrap_or_default();
        let mut lines: Vec<String> = Vec::new();
        if wants("screens", "Screens") || wants("actions", "Actions") {
            let entries = apps::shell_entries(ctx);
            if wants("screens", "Screens") {
                let mut every = rank(&entries.screens, &text, &index);
                if every.is_empty() {
                    // a word no title has (a name, "metrics") would hide every screen: the closest, said as such
                    let mut near = closest(&entries.screens, &text, &index);
                    if !near.is_empty() {
                        lines.push(format!(
                            "No screen has every word of \"{text}\"; these have the most of them:"
                        ));
                        describe(&mut near, limit);
                        add_group(&mut lines, "Screens", &near, limit, &text);
                    }
                } else {
                    describe(&mut every, limit);
                    add_group(&mut lines, "Screens", &every, limit, &text);
                }
            }
            if wants("actions", "Actions") {
                add_group(
                    &mut lines,
                    "Actions",
                    &rank(&entries.actions, &text, &index),
                    limit,
                    &text,
                );
            }
        }
        let mut parameters = BTreeMap::new();
        parameters.insert("text".to_string(), Value::string(&text));
        parameters.insert("limit".to_string(), Value::string((limit + 1).to_string()));
        match apps::render_json(ctx, "/shellSearch", parameters) {
            Ok(found) => {
                for group in found.get("groups").and_then(Json::as_array).into_iter().flatten() {
                    let name = group.get("group").and_then(Json::as_str).unwrap_or_default();
                    let label = group.get("label").and_then(Json::as_str).unwrap_or(name);
                    if !wants(name, label) {
                        continue;
                    }
                    let hits: Vec<Hit> = group
                        .get("rows")
                        .and_then(Json::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|row| {
                            let url = row.get("url").and_then(Json::as_str)?;
                            let field = |key: &str| {
                                row.get(key)
                                    .and_then(Json::as_str)
                                    .map(str::trim)
                                    .filter(|value| super::format::record_part(value))
                                    .map(str::to_string)
                            };
                            Some(Hit {
                                record: field("recordEntity").zip(field("recordId")),
                                title: row.get("title").and_then(Json::as_str).unwrap_or(url).to_string(),
                                note: row
                                    .get("subtitle")
                                    .and_then(Json::as_str)
                                    .unwrap_or_default()
                                    .to_string(),
                                path: apps::app_path(url),
                                about: None,
                            })
                        })
                        .collect();
                    let more = group.get("moreUrl").and_then(Json::as_str).map(apps::app_path);
                    let shown = hits.len().min(limit);
                    add_hits(&mut lines, label, &hits[..shown]);
                    match more {
                        Some(more) => lines.push(format!("more: {label} → {more}")),
                        None if hits.len() > limit => {
                            lines.push(format!("more: search text=\"{text}\" groups=[\"{name}\"] limit=10"));
                        }
                        None => {}
                    }
                }
            }
            Err(error) => tracing::error!("the palette sources could not be searched for an agent: {error}"),
        }
        if lines.is_empty() {
            return ToolOutcome::text(format!(
                "No hits for \"{text}\". Try other words, an id, or fewer groups."
            ));
        }
        ToolOutcome::text(lines.join("\n"))
    }
}

/// The most characters of a screen's description in a hit.
const DESCRIPTION: usize = 120;

/// What the author of the screen at `path` says it is for (the screen's `description`).
fn description_of(path: &str) -> Option<String> {
    let factory = apps::factory().ok()?;
    let root = moqui_core::screen::info::root_screen_for_host(&factory, "", "webroot").ok()?;
    let bare = path.split('?').next().unwrap_or_default();
    let info = moqui_core::screen::ScreenUrlInfo::parse(&factory, &root, bare, 0).ok()?;
    let said = info.target_screen.description.as_deref()?;
    Some(super::format::cut(said, DESCRIPTION))
}

/// One hit: its title, a short note (the trail, a subtitle) and its path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub title: String,
    pub note: String,
    pub path: String,
    /// What the screen is for, on a hit shown among others.
    pub about: Option<String>,
    /// The record a palette row names (`recordEntity`, `recordId`): the hit is written as a record reference, so the
    /// answer may show it as a chip ([`super::format::record_chips`]).
    pub record: Option<(String, String)>,
}

/// Says what each of the screens shown is for, when there is more than one to choose from.
fn describe(hits: &mut [Hit], limit: usize) {
    if hits.len() < 2 {
        return;
    }
    for hit in hits.iter_mut().take(limit) {
        hit.about = description_of(&hit.path);
    }
}

fn add_hits(lines: &mut Vec<String>, label: &str, hits: &[Hit]) {
    for hit in hits {
        let note = if hit.note.is_empty() {
            String::new()
        } else {
            format!(" ({})", super::format::cut(&hit.note, 60))
        };
        let title = super::format::cut(&hit.title, 80);
        let title = match &hit.record {
            Some((entity, id)) => super::format::record_reference(entity, id, &title),
            None => title,
        };
        let about = hit.about.as_ref().map(|about| format!(": {about}")).unwrap_or_default();
        lines.push(format!("{label}: {title}{note}{about} → {}", hit.path));
    }
}

fn add_group(lines: &mut Vec<String>, label: &str, hits: &[Hit], limit: usize, text: &str) {
    add_hits(lines, label, &hits[..hits.len().min(limit)]);
    if hits.len() > limit {
        lines.push(format!(
            "more: search text=\"{text}\" groups=[\"{label}\"] limit={MAX_LIMIT}"
        ));
    }
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// A query word and its stem (Carbon's query-only stemming, plan 3): plurals (`accounts`, `entries`, `boxes`) and the
/// simple suffixes `-ing` and `-ed`. Short words are left as they are.
pub fn word_forms(word: &str) -> Vec<String> {
    let mut forms = vec![word.to_string()];
    let length = word.chars().count();
    let es_plural = ["ches", "shes", "sses", "uses", "xes", "zes"]
        .iter()
        .any(|end| word.ends_with(end));
    let stem = if let Some(base) = word.strip_suffix("ies").filter(|_| length > 4) {
        Some(format!("{base}y"))
    } else if let Some(base) = word.strip_suffix("es").filter(|_| length > 4 && es_plural) {
        Some(base.to_string())
    } else if let Some(base) = word
        .strip_suffix('s')
        .filter(|_| length > 3 && !word.ends_with("ss") && !word.ends_with("us"))
    {
        Some(base.to_string())
    } else if let Some(base) = word.strip_suffix("ing").filter(|_| length > 5) {
        Some(undouble(base))
    } else {
        word.strip_suffix("ed").filter(|_| length > 4).map(undouble)
    };
    forms.extend(stem.filter(|stem| stem != word));
    forms
}

/// A stem whose last consonant was doubled for the suffix (`runn`, `stopp`) without the second one.
fn undouble(stem: &str) -> String {
    let chars: Vec<char> = stem.chars().collect();
    match chars.as_slice() {
        [.., a, b] if a == b && !"aeiouls".contains(*b) => chars[..chars.len() - 1].iter().collect(),
        _ => stem.to_string(),
    }
}

/// The weight of one query word in an entry, 0 when it is not there.
fn word_weight(word: &str, title_words: &[String], name: &str, trail: &str) -> i64 {
    if title_words.iter().any(|known| known.starts_with(word)) {
        80
    } else if name.contains(word) {
        40
    } else if trail.contains(word) {
        10
    } else {
        0
    }
}

/// The entries that match every word of `text` (or an alias of it), best first; ties keep the menu order.
pub fn rank(entries: &[ShellEntry], text: &str, index: &SkillIndex) -> Vec<Hit> {
    let query = words(text);
    ranked(entries, text, index, |matched| matched == query.len())
}

/// When no entry has every word: those that have the most of them, at least half (and one), best first. "user accounts
/// john" finds Users by two of its three words, "artifact metrics" the Artifacts screens by one of two.
pub fn closest(entries: &[ShellEntry], text: &str, index: &SkillIndex) -> Vec<Hit> {
    let query = words(text);
    let least = query.len().div_ceil(2).max(1);
    let best = entries
        .iter()
        .map(|entry| score(entry, &query, &text.trim().to_lowercase(), index).0)
        .max()
        .unwrap_or(0);
    if best < least || best == query.len() {
        return Vec::new();
    }
    ranked(entries, text, index, |matched| matched == best)
}

/// The entries `keep` takes by their count of matched words, best score first; ties keep the menu order.
fn ranked(entries: &[ShellEntry], text: &str, index: &SkillIndex, keep: impl Fn(usize) -> bool) -> Vec<Hit> {
    let query = words(text);
    if query.is_empty() {
        return Vec::new();
    }
    let phrase = text.trim().to_lowercase();
    let mut scored: Vec<(i64, usize, Hit)> = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        let (matched, score) = score(entry, &query, &phrase, index);
        if matched == 0 || !keep(matched) {
            continue;
        }
        scored.push((
            score,
            at,
            Hit {
                title: entry.title.clone(),
                note: entry.trail.clone(),
                path: entry.path.clone(),
                about: None,
                record: None,
            },
        ));
    }
    scored.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    scored.into_iter().map(|(_, _, hit)| hit).collect()
}

/// How many of the `query` words `entry` matches (the word, its stem or an alias), and its score: each matched word's
/// weight, and 200 more when its title holds the whole `phrase`.
fn score(entry: &ShellEntry, query: &[String], phrase: &str, index: &SkillIndex) -> (usize, i64) {
    let title_words = words(&entry.title);
    let name = entry
        .path
        .split('?')
        .next()
        .unwrap_or_default()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_lowercase();
    let trail = entry.trail.to_lowercase();
    if titled_by_phrase_alias(&title_words, query, index) {
        // just below the text itself in the title (every word's 80 and +200)
        return (query.len(), 80 * i64::try_from(query.len()).unwrap_or(1) + ALIAS_TITLE);
    }
    let mut matched = 0;
    let mut score = 0;
    for word in query {
        // the word, else its stem (the query's only: the entries are matched by prefix and containment)
        let forms = word_forms(word);
        let own = forms
            .iter()
            .map(|form| word_weight(form, &title_words, &name, &trail))
            .max()
            .unwrap_or(0);
        let alias = forms
            .iter()
            .flat_map(|form| index.alias_words(form))
            .map(|alias| word_weight(&alias, &title_words, &name, &trail) / 2)
            .max()
            .unwrap_or(0);
        let weight = own.max(alias);
        if weight > 0 {
            matched += 1;
            score += weight;
        }
    }
    // the text in the title as written, or word for word with a plural for a singular ("work orders" in Work Order)
    if entry.title.to_lowercase().contains(phrase) || title_holds_query(&title_words, query) {
        score += 200;
    }
    (matched, score)
}

/// Whether a run of the title's words is the query word for word, each the same or the plural of the other.
fn title_holds_query(title_words: &[String], query: &[String]) -> bool {
    !query.is_empty()
        && query.len() <= title_words.len()
        && title_words
            .windows(query.len())
            .any(|run| run.iter().zip(query).all(|(title, word)| same_or_plural(word, title)))
}

/// The weight of a screen whose title a phrase alias of the whole text names: just below the text in its title (+200).
const ALIAS_TITLE: i64 = 190;

/// Whether a phrase alias of the whole query names the entry's title: with `"group": ["user group"]` in a component's
/// aliases, "user groups" is the screen titled Groups (not Feature groups), as if its title held every word. One way
/// only: the query is an alias and the title is its term, never the other way ("group" does not find a screen titled
/// User group by this). The query is tried as written and with each word stemmed; the title matches the term word for
/// word, a plural as its singular and nothing looser ("list" is not "Listing").
fn titled_by_phrase_alias(title_words: &[String], query: &[String], index: &SkillIndex) -> bool {
    if query.len() < 2 || title_words.is_empty() {
        return false;
    }
    let stemmed: Vec<String> = query
        .iter()
        .map(|word| word_forms(word).pop().unwrap_or_else(|| word.clone()))
        .collect();
    let phrases = [query.join(" "), stemmed.join(" ")];
    index
        .aliases
        .iter()
        .filter(|(_, aliases)| aliases.iter().any(|alias| phrases.contains(alias)))
        .any(|(term, _)| {
            let term = words(term);
            term.len() == title_words.len()
                && term
                    .iter()
                    .zip(title_words)
                    .all(|(term, title)| same_or_plural(term, title))
        })
}

/// The same word, or one the plural of the other (`group`, `groups`; `entry`, `entries`).
fn same_or_plural(left: &str, right: &str) -> bool {
    let plural_of =
        |plural: &str, single: &str| plural.ends_with('s') && word_forms(plural).iter().any(|form| form == single);
    left == right || plural_of(left, right) || plural_of(right, left)
}

crate::submit_tool!(Search);

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(title: &str, trail: &str, path: &str) -> ShellEntry {
        ShellEntry {
            title: title.to_string(),
            trail: trail.to_string(),
            path: path.to_string(),
        }
    }

    #[test]
    /// A word no screen has (a name, "metrics") hides nothing: with no screen that has every word, the closest are
    /// those with the most words, at least half; a query that every-word ranking answers has no closest.
    fn the_closest_screens_have_the_most_words_when_none_has_all() {
        let entries = vec![
            entry(
                "User Accounts",
                "System › Security",
                "/apps/system/Security/UserAccount",
            ),
            entry("Artifacts", "System › Monitor", "/apps/system/Monitor/Artifacts"),
            entry(
                "Artifact Groups",
                "System › Security",
                "/apps/system/Security/ArtifactGroup",
            ),
            entry("Customers", "Sales", "/apps/sales/Party"),
        ];
        let index = SkillIndex::default();
        assert!(rank(&entries, "user accounts john", &index).is_empty());
        let near = closest(&entries, "user accounts john", &index);
        assert_eq!(near.len(), 1, "{near:?}");
        assert_eq!(near[0].path, "/apps/system/Security/UserAccount");
        let artifacts = closest(&entries, "artifact metrics", &index);
        assert_eq!(artifacts.len(), 2, "{artifacts:?}");
        assert!(
            closest(&entries, "the john smith", &index).is_empty(),
            "one word of three is not half"
        );
        assert!(
            closest(&entries, "user accounts", &index).is_empty(),
            "every word matched: rank answers"
        );
    }

    #[test]
    fn screens_rank_by_title_name_and_alias_words() {
        let entries = vec![
            entry("Security", "System", "/apps/system/Security"),
            entry(
                "User Accounts",
                "System › Security",
                "/apps/system/Security/UserAccount",
            ),
            entry("Users", "System › Security", "/apps/system/Security/Sessions"),
            entry("Customers", "Sales", "/apps/sales/Party"),
        ];
        let mut index = SkillIndex::default();
        let hits = rank(&entries, "user accounts", &index);
        assert_eq!(hits[0].path, "/apps/system/Security/UserAccount");
        assert_eq!(hits.len(), 1, "{hits:?}");
        let users = rank(&entries, "user", &index);
        assert_eq!(users.len(), 2);
        // a parent's title is the weakest match
        let security = rank(&entries, "security", &index);
        assert_eq!(security[0].path, "/apps/system/Security");
        assert!(rank(&entries, "client", &index).is_empty());
        index.aliases.insert("customer".to_string(), vec!["client".to_string()]);
        assert_eq!(rank(&entries, "client", &index)[0].path, "/apps/sales/Party");
        assert_eq!(
            rank(&entries, "clients", &index)[0].path,
            "/apps/sales/Party",
            "an alias of the stem"
        );
    }

    #[test]
    /// A phrase alias of the whole text names the screen its term titles: "user groups" is Groups, ahead of the other
    /// screens with "groups" in their titles, which it still finds by that word.
    fn a_phrase_alias_of_the_text_finds_the_screen_its_term_titles() {
        let entries = vec![
            entry("Feature Groups", "Catalog", "/apps/marble/Catalog/FeatureGroup"),
            entry("Users", "Admin", "/apps/Admin/Users"),
            entry("Groups", "System › Access", "/apps/system/Access/Groups"),
            entry(
                "Artifact groups",
                "System › Access",
                "/apps/system/Access/ArtifactGroups",
            ),
        ];
        let mut index = SkillIndex::default();
        assert!(
            rank(&entries, "user groups", &index).is_empty(),
            "no title has both words"
        );
        index
            .aliases
            .insert("group".to_string(), vec!["user group".to_string()]);
        let hits = rank(&entries, "user groups", &index);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].path, "/apps/system/Access/Groups");
        assert_eq!(
            rank(&entries, "user group", &index)[0].path,
            "/apps/system/Access/Groups"
        );
        assert_eq!(rank(&entries, "groups", &index).len(), 3, "one word is no phrase");
    }

    /// The alias goes one way (the text is an alias, the title its term), weighs just below the text in a title, and
    /// a plural is the only looser form: the term as the text does not find the alias's title.
    #[test]
    fn a_phrase_alias_goes_one_way_and_below_the_text_itself() {
        let entries = vec![
            entry("Job Card", "Maintenance", "/apps/Maintenance/JobCard"),
            entry("Repair Order", "Maintenance", "/apps/Maintenance/RepairOrder"),
            entry("Work Orders", "Manufacturing", "/apps/Manufacturing/WorkOrders"),
            entry("Listing", "Commerce", "/apps/Commerce/Listing"),
        ];
        let mut index = SkillIndex::default();
        index
            .aliases
            .insert("work order".to_string(), vec!["job card".to_string()]);
        index
            .aliases
            .insert("repair order".to_string(), vec!["work order".to_string()]);
        index
            .aliases
            .insert("listing".to_string(), vec!["price list".to_string()]);
        let hits = rank(&entries, "work order", &index);
        assert_eq!(
            hits[0].path, "/apps/Manufacturing/WorkOrders",
            "the text itself first: {hits:?}"
        );
        assert_eq!(
            hits[1].path, "/apps/Maintenance/RepairOrder",
            "then the term of its alias: {hits:?}"
        );
        assert!(
            !hits.iter().any(|hit| hit.title == "Job Card"),
            "never the reverse: {hits:?}"
        );
        assert!(rank(&entries, "price lists", &index)
            .iter()
            .any(|hit| hit.title == "Listing"));
        assert!(
            !same_or_plural("list", "listing")
                && same_or_plural("groups", "group")
                && same_or_plural("entry", "entries")
        );
        // the text in another form in a title outranks the alias: "work orders" is Work Order before Repair Order
        let singular = vec![
            entry("Repair Order", "Maintenance", "/apps/Maintenance/RepairOrder"),
            entry("Work Order", "Manufacturing", "/apps/Manufacturing/WorkOrder"),
        ];
        let hits = rank(&singular, "work orders", &index);
        assert_eq!(hits[0].path, "/apps/Manufacturing/WorkOrder", "{hits:?}");
        assert_eq!(hits[1].path, "/apps/Maintenance/RepairOrder", "{hits:?}");
        assert!(title_holds_query(&words("Open Work Order list"), &words("work orders")));
        assert!(!title_holds_query(&words("Work Listing"), &words("work list")));
    }

    #[test]
    fn a_plural_or_a_suffix_of_the_query_finds_the_singular_screen() {
        let entries = vec![
            entry("Users", "System › Security", "/apps/system/Security/UserAccount"),
            entry("Status Flows", "Tools", "/apps/tools/StatusFlows"),
            entry("Job runs", "System › Operations", "/apps/system/Operations/JobRuns"),
        ];
        let index = SkillIndex::default();
        // "accounts" is in no title; its stem is in the screen's name
        assert_eq!(
            rank(&entries, "user accounts", &index)[0].path,
            "/apps/system/Security/UserAccount"
        );
        assert_eq!(rank(&entries, "statuses", &index)[0].path, "/apps/tools/StatusFlows");
        assert_eq!(
            rank(&entries, "running jobs", &index)[0].path,
            "/apps/system/Operations/JobRuns"
        );
        assert_eq!(word_forms("entries"), ["entries", "entry"]);
        assert_eq!(word_forms("boxes"), ["boxes", "box"]);
        assert_eq!(word_forms("statuses"), ["statuses", "status"]);
        assert_eq!(word_forms("running"), ["running", "run"]);
        assert_eq!(word_forms("filled"), ["filled", "fill"]);
        assert_eq!(word_forms("status"), ["status"], "not a plural");
        assert_eq!(word_forms("class"), ["class"]);
        assert_eq!(word_forms("is"), ["is"]);
        assert_eq!(word_forms("caches"), ["caches", "cach"]);
        assert_eq!(word_forms("dogs"), ["dogs", "dog"]);
        assert_eq!(word_forms("cafés"), ["cafés", "café"]);
        assert_eq!(word_forms("ünies"), ["ünies", "üny"]);
        assert_eq!(word_forms("lies"), ["lies", "lie"], "too short for -ies");
    }
}
