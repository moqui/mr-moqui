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

//! The Implementation Review (plans/archive/Dev-HEMP.md §7.5, H10, P5): the record of the book's sixth activity, one
//! file per story, `review/<Story>.xml`, named for it and renamed with it. Starting a round writes the file (made with
//! its
//! `story` on first use) with a new `<round>`: when it started, who started it and the commit it reviews (the HEAD of
//! the story's root), and an item (`v` and four characters) for each activity of the story and of its detailed stories,
//! each with a `reviews` link to its activity (another component's written with its component). The Business Analyst
//! marks an item functionally supported, not supported or not applicable (Coarchy's "Condition not met"); the Expert User
//! then accepts it or not; each mark records the user and the time. There are no roles: any user with the Extend tier
//! may mark, and the file says who did. A later round is added to the same file, and its items are the ones marked: the
//! newest item of an activity is what its derived state reads ([`super::state`]). A delete is `delete#HempItem`'s
//! tombstone, with its marks kept.

use std::collections::HashSet;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::Reference;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{Locator, Op, OutlineNode, Position};
use serde_json::{json, Value as Json};

use super::changed::{Changed, Now};
use super::ids::new_id;
use super::items::{new_file_text, set_attribute, set_child_text, Edit};
use super::read::{header, Catalog, Row};
use super::results::Results;
use super::{apply, attr, child_text, outline_of, qualified, set_of, story_path, written};
use crate::tier::Tier;
use crate::workspace::{flag, json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_review), get_review)?;
    registry.service_function(moqui_core::service_location!(start_review_round), start_review_round)?;
    registry.service_function(moqui_core::service_location!(mark_review_item), mark_review_item)?;
    registry.service_function(moqui_core::service_location!(accept_review_item), accept_review_item)
}

/// The Business Analyst's marks, as `mr-hemp.xsd` writes them.
pub(crate) const SUPPORTS: &[&str] = &["supported", "not-supported", "not-applicable"];

/// A mark in words.
pub(crate) fn support_text(support: &str) -> &'static str {
    match support {
        "supported" => "functionally supported",
        "not-supported" => "not supported",
        "not-applicable" => "not applicable",
        _ => "not marked",
    }
}

/// Now in UTC, ISO-8601 to the second (`2026-12-05T14:03:22Z`): when a round started or a mark was made.
pub(crate) fn now_iso() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    iso_of(seconds)
}

/// The UTC time `seconds` after the epoch, ISO-8601 to the second (the civil date of the days since the epoch).
pub(crate) fn iso_of(seconds: u64) -> String {
    let days = i64::try_from(seconds / 86_400).unwrap_or(0);
    let rest = seconds % 86_400;
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let of_era = shifted - era * 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The user a mark records: the username, else the user id; empty with no user.
fn current_user() -> String {
    moqui_core::user::current_username()
        .ok()
        .flatten()
        .filter(|name| !name.is_empty())
        .or_else(|| moqui_core::user::current_user_id().ok().flatten())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------------------------------
// The activities a round reviews.

/// The activities a round of the story `path` (`story/Fulfil.xml`) of `component` has an item for, each a reference with
/// its component, in the story's order: each live activity, and for a high-level one the activities of its detailed
/// story in its place, to any depth (a detailed story's state is its activities', §3.6). Each story is walked once: a
/// high-level activity whose detailed story was walked already (a loop, or a story two activities detail) is left out;
/// one whose detailed story is not there, is in a component not loaded or has no live activity is reviewed itself.
/// `rows_of` gives the rows of a story of a component, `None` when it cannot be read.
pub(crate) fn reviewed_activities(
    rows_of: &dyn Fn(&str, &str) -> Option<Vec<Row>>,
    component: &str,
    path: &str,
) -> Vec<String> {
    let mut walked = HashSet::from([format!("{component}:{}", super::file_ref(path))]);
    let mut found = Vec::new();
    walk_story(rows_of, component, path, &mut walked, &mut found);
    found
}

/// The live activities of a story's rows.
fn live(rows: &[Row]) -> impl Iterator<Item = &Row> {
    rows.iter()
        .filter(|row| row.kind == "activity" && !row.removed && !row.id.is_empty())
}

fn walk_story(
    rows_of: &dyn Fn(&str, &str) -> Option<Vec<Row>>,
    component: &str,
    path: &str,
    walked: &mut HashSet<String>,
    found: &mut Vec<String>,
) {
    let Some(rows) = rows_of(component, path) else {
        return;
    };
    for row in live(&rows) {
        let own = format!("{component}:{}#{}", super::file_ref(path), row.id);
        if let Some(detail) = Reference::parse(&row.detail_reference).filter(|_| !row.detail_reference.is_empty()) {
            if walked.contains(&row.detail_reference) {
                continue;
            }
            let detail_component = detail.component.clone().unwrap_or_else(|| component.to_string());
            let detail_path = format!("{}.xml", detail.path);
            if rows_of(&detail_component, &detail_path).is_some_and(|rows| live(&rows).next().is_some()) {
                walked.insert(row.detail_reference.clone());
                walk_story(rows_of, &detail_component, &detail_path, walked, found);
                continue;
            }
        }
        if !found.contains(&own) {
            found.push(own);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The texts.

/// `text`, a review file (or a new one of the story `story`, as the file writes it, for `None`), with a new round at its
/// end: started at `started` by `by` from `commit`, an item for each of `items` (its id and the activity as the file
/// writes it).
///
/// # Errors
///
/// Returns an error when there is no item, or the text does not parse or is no review.
pub(crate) fn add_round_text(
    text: Option<&str>,
    story: &str,
    started: &str,
    by: &str,
    commit: &str,
    items: &[(String, String)],
) -> Result<String, LibError> {
    if items.is_empty() {
        return Err(LibError::new("the story has no activity to review"));
    }
    let text = text.map_or_else(
        || new_file_text("implementation-review", &[("story", story)]),
        str::to_string,
    );
    let outline = outline_of(&text)?;
    if outline.name != "implementation-review" {
        return Err(LibError::new(format!("the file is a {}, not a review", outline.name)));
    }
    let mut xml = format!("<round started=\"{}\"", attr(started));
    for (name, value) in [("started-by", by), ("commit", commit)] {
        if !value.is_empty() {
            xml.push_str(&format!(" {name}=\"{}\"", attr(value)));
        }
    }
    xml.push('>');
    for (id, activity) in items {
        xml.push_str(&format!(
            "<item id=\"{}\"><link type=\"reviews\" ref=\"{}\"/></item>",
            attr(id),
            attr(activity)
        ));
    }
    xml.push_str("</round>");
    apply(
        &text,
        &[Op::Insert {
            at: Locator::Path(Vec::new()),
            position: Position::Last,
            xml,
        }],
    )
}

/// The rounds of a review's outline, in file order.
fn rounds(outline: &OutlineNode) -> Vec<&OutlineNode> {
    outline.children.iter().filter(|node| node.name == "round").collect()
}

/// The live item `id` of the review's last round, or why a mark may not go on it: a review with no round, an item of an
/// earlier round (the newest item of an activity is what its state reads, so marks go on the current round), a
/// tombstone, or no such item.
fn current_item<'a>(outline: &'a OutlineNode, id: &str) -> Result<&'a OutlineNode, LibError> {
    let Some(last) = rounds(outline).pop() else {
        return Err(LibError::new("the review has no round yet: start one"));
    };
    match last
        .children
        .iter()
        .find(|node| node.name == "item" && node.attr("id") == Some(id))
    {
        Some(item) if item.attr("removed") == Some("true") => {
            Err(LibError::new(format!("{id} is removed: restore it first")))
        }
        Some(item) => Ok(item),
        None if super::find_id(outline, id).is_some() => Err(LibError::new(format!(
            "{id} is of an earlier round: a later round was started, mark its item"
        ))),
        None => Err(LibError::new(format!("there is no item {id} in the review"))),
    }
}

/// `text` with the attributes `names` of the element at `path` each set to its value (removed for an empty one).
fn set_attributes(text: &str, path: &[usize], values: &[(&str, &str)]) -> Result<String, LibError> {
    let mut current = text.to_string();
    for (name, value) in values {
        current = set_attribute(&current, path, name, value)?;
    }
    Ok(current)
}

/// `text`, a review, with the Business Analyst's mark of the current round's item `id` and its note. `support` is the
/// mark: `None` leaves it as it is, one of [`SUPPORTS`] sets it, and an explicit empty value takes it off. A mark that
/// changes records `by` and `date` and takes the Expert User's acceptance off, whatever it changes to (supported to not
/// applicable as well): what is accepted is the mark that was handed off. The same mark given again changes nothing, so
/// a save of the note alone keeps who marked it and when. `note` (`text` of the item, after its links) is set when
/// given, and taken off when given empty.
///
/// # Errors
///
/// Returns an error for a value that is no mark, or an item that may not be marked ([`current_item`]).
pub(crate) fn mark_text(
    text: &str,
    id: &str,
    support: Option<&str>,
    by: &str,
    date: &str,
    note: Option<&str>,
) -> Result<String, LibError> {
    let support = support.map(str::trim);
    if let Some(support) = support.filter(|support| !support.is_empty() && !SUPPORTS.contains(support)) {
        return Err(LibError::new(format!(
            "{support} is no mark: supported, not-supported or not-applicable"
        )));
    }
    let outline = outline_of(text)?;
    let item = current_item(&outline, id)?;
    let path = item.path.clone();
    let mut current = text.to_string();
    if let Some(support) = support.filter(|support| *support != item.attr("support").unwrap_or_default()) {
        let (by, date) = if support.is_empty() { ("", "") } else { (by, date) };
        current = set_attributes(
            &current,
            &path,
            &[("support", support), ("support-by", by), ("support-date", date)],
        )?;
        current = set_attributes(
            &current,
            &path,
            &[("accepted", ""), ("accepted-by", ""), ("accepted-date", "")],
        )?;
    }
    if let Some(note) = note {
        current = set_child_text(&current, &path, "text", note, false)?;
    }
    Ok(current)
}

/// `text`, a review, with the Expert User's acceptance of the current round's item `id`: accepted or not (`None` takes
/// it off) by `by` at `date`. Only an item the Business Analyst marked functionally supported or not applicable is
/// accepted or not: the Expert User reviews what was handed off.
///
/// # Errors
///
/// Returns an error for an item that may not be marked, or one not marked supported or not applicable.
pub(crate) fn accept_text(
    text: &str,
    id: &str,
    accepted: Option<bool>,
    by: &str,
    date: &str,
) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let item = current_item(&outline, id)?;
    let path = item.path.clone();
    let Some(accepted) = accepted else {
        return set_attributes(
            text,
            &path,
            &[("accepted", ""), ("accepted-by", ""), ("accepted-date", "")],
        );
    };
    if !matches!(item.attr("support"), Some("supported" | "not-applicable")) {
        return Err(LibError::new(format!(
            "{id} is {}: the Expert User accepts an activity once the Business Analyst marked it functionally \
             supported or not applicable",
            support_text(item.attr("support").unwrap_or_default())
        )));
    }
    set_attributes(
        text,
        &path,
        &[
            ("accepted", if accepted { "true" } else { "false" }),
            ("accepted-by", by),
            ("accepted-date", date),
        ],
    )
}

/// An acceptance as the file writes it (an xs:boolean): `Some(true)`, `Some(false)`, or `None` when it is not decided.
fn accepted_of(node: &OutlineNode) -> Option<bool> {
    match node.attr("accepted").map(str::trim) {
        Some("true" | "1") => Some(true),
        Some("false" | "0") => Some(false),
        _ => None,
    }
}

/// An acceptance in words.
fn accepted_text(accepted: Option<bool>) -> &'static str {
    match accepted {
        Some(true) => "accepted",
        Some(false) => "not accepted",
        None => "",
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Reading.

/// An item of a round as a row: its id and reference, the activity it reviews (with its component) and the activity's
/// sentence, its mark and acceptance with who and when, its note, and whether it is a tombstone.
fn item_row(catalog: &Catalog<'_>, component: &str, name: &str, round: usize, node: &OutlineNode) -> Json {
    let id = node.attr("id").unwrap_or_default();
    let activity = node
        .children
        .iter()
        .find(|link| link.name == "link" && link.attr("type") == Some("reviews"))
        .and_then(|link| link.attr("ref"))
        .and_then(|value| qualified(value, component))
        .map(|named| catalog.present(&named));
    let support = node.attr("support").unwrap_or_default();
    let accepted = accepted_of(node);
    json!({
        "round": round, "id": id, "reference": format!("{component}:review/{name}#{id}"),
        "activity": activity.as_ref().map(ToString::to_string).unwrap_or_default(),
        "activityComponent": activity.as_ref().and_then(|a| a.component.clone()).unwrap_or_default(),
        "activityText": activity.as_ref().and_then(|a| catalog.activity_text(a)).unwrap_or_else(|| "not there".into()),
        "support": support, "supportText": support_text(support),
        "supportBy": node.attr("support-by").unwrap_or_default(),
        "supportDate": node.attr("support-date").unwrap_or_default(),
        "accepted": accepted.map_or_else(String::new, |accepted| accepted.to_string()),
        "acceptedText": accepted_text(accepted),
        "acceptedBy": node.attr("accepted-by").unwrap_or_default(),
        "acceptedDate": node.attr("accepted-date").unwrap_or_default(),
        "note": child_text(node, "text"),
        "removed": node.attr("removed") == Some("true"),
    })
}

/// A round as a row: its number, when it started and who started it, its commit (and the commit's first 10
/// characters), and how many of its live items are of each mark.
fn round_row(number: usize, node: &OutlineNode, last: bool) -> Json {
    let items: Vec<&OutlineNode> = node
        .children
        .iter()
        .filter(|item| item.name == "item" && item.attr("removed") != Some("true"))
        .collect();
    let count = |support: &str| {
        items
            .iter()
            .filter(|item| item.attr("support").unwrap_or_default() == support)
            .count()
    };
    let commit = node.attr("commit").unwrap_or_default();
    json!({
        "number": number, "started": node.attr("started").unwrap_or_default(),
        "startedBy": node.attr("started-by").unwrap_or_default(),
        "commit": commit, "commitShort": commit.chars().take(10).collect::<String>(),
        "itemCount": items.len(), "supported": count("supported"), "notSupported": count("not-supported"),
        "notApplicable": count("not-applicable"), "unmarked": count(""),
        "accepted": items.iter().filter(|item| accepted_of(item) == Some(true)).count(),
        "current": last,
    })
}

/// Whether an item's row passes the filters: its mark (`unmarked` or a mark), its acceptance (`accepted`, `not-accepted`
/// or `open`, not decided), only those changed since, and a text in its activity's sentence or note, any case.
fn passes(row: &Json, support: &str, accepted: &str, changed_only: bool, filter: &str) -> bool {
    let mark = row["support"].as_str().unwrap_or_default();
    let support_ok = match support {
        "" => true,
        "unmarked" => mark.is_empty(),
        other => mark == other,
    };
    let decided = row["accepted"].as_str().unwrap_or_default();
    let accepted_ok = match accepted {
        "" => true,
        "accepted" => decided == "true",
        "not-accepted" => decided == "false",
        "open" => decided.is_empty(),
        _ => true,
    };
    let needle = filter.trim().to_lowercase();
    let text_ok = needle.is_empty()
        || ["activityText", "note"]
            .iter()
            .any(|key| row[*key].as_str().unwrap_or_default().to_lowercase().contains(&needle));
    let changed_ok = !changed_only || row["changed"].as_u64().unwrap_or_default() > 0;
    support_ok && accepted_ok && changed_ok && text_ok
}

// hemp: dev-aide:outline/ReviewImplementation
/// `get#HempReview`: a component's stories, each with whether it has a review and how many rounds; and of `story` (else
/// the first) its review: the file's path and hash, its rounds with their counts, the current round's items (filtered by
/// `support`, `accepted`, `changedOnly` and `filter`) each with its activity's sentence and derived state, whether it is
/// changed since, the steps of test scenarios that test it with their results ([`super::results`]), its mark and acceptance
/// with who and when, and the earlier rounds' items below.
fn get_review(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let stories: Vec<Json> = catalog
        .stories(&set.component)
        .iter()
        .map(|path| {
            let name = super::file_ref(path).trim_start_matches("story/").to_string();
            let rounds = super::read_file(&context, &set, &format!("review/{name}.xml"))
                .ok()
                .flatten()
                .and_then(|loaded| outline_of(&loaded.text).ok())
                .map_or(0, |outline| rounds(&outline).len());
            json!({"name": name, "title": catalog.title(&set.component, path), "rounds": rounds,
                "label": format!("{}{}", catalog.title(&set.component, path),
                    if rounds > 0 { format!(" ({rounds} round{})", if rounds == 1 { "" } else { "s" }) } else { String::new() })})
        })
        .collect();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("stories".into(), json_value(&stories));
    let asked = text(parameters, "story");
    let first = stories
        .first()
        .and_then(|story| story["name"].as_str())
        .unwrap_or_default();
    let empty = |out: &mut Parameters| {
        for name in ["rounds", "items", "earlierItems", "removedItems"] {
            out.insert(name.into(), Value::List(Vec::new()));
        }
    };
    if asked.trim().is_empty() && first.is_empty() {
        empty(&mut out);
        return Ok(out);
    }
    let path = story_path(if asked.trim().is_empty() { first } else { &asked })?;
    let name = super::file_ref(&path).trim_start_matches("story/").to_string();
    let review_path = format!("review/{name}.xml");
    out.insert("story".into(), Value::string(&name));
    out.insert("storyTitle".into(), Value::string(catalog.title(&set.component, &path)));
    out.insert(
        "storyReference".into(),
        Value::string(format!("{}:story/{name}", set.component)),
    );
    out.insert("path".into(), Value::string(set.relative(&review_path)));
    let Some(loaded) = super::read_file(&context, &set, &review_path)? else {
        out.insert("hash".into(), Value::string(""));
        out.insert("exists".into(), Value::Bool(false));
        empty(&mut out);
        return Ok(out);
    };
    let outline = outline_of(&loaded.text)?;
    out.insert("hash".into(), Value::string(&loaded.hash));
    out.insert("exists".into(), Value::Bool(true));
    let all = rounds(&outline);
    let round_rows: Vec<Json> = all
        .iter()
        .enumerate()
        .map(|(at, round)| round_row(at + 1, round, at + 1 == all.len()))
        .collect();
    let (loaded_sets, existing) = super::state::load(&context, &catalog.sets, None);
    let states = super::state::States::new(&loaded_sets, existing.as_ref());
    // the current round's only: an earlier round's items are records
    let changed = Changed::of(&Now::default(), &catalog, &outline, &set.component);
    // beside the state, which they never change (H39)
    let tested = Results::new(ec).by_activity(&catalog);
    let rows_of = |number: usize, round: &OutlineNode| -> Vec<Json> {
        round
            .children
            .iter()
            .filter(|node| node.name == "item")
            .enumerate()
            .map(|(at, node)| {
                let mut row = item_row(&catalog, &set.component, &name, number, node);
                row["number"] = json!(at + 1);
                row["changed"] = json!(changed.item(node.attr("id").unwrap_or_default()));
                if let Some(activity) = row["activity"].as_str().filter(|activity| !activity.is_empty()) {
                    let state = states.of(activity);
                    let steps = json!(tested.get(activity).map_or(&[][..], Vec::as_slice));
                    row["state"] = json!(state.key());
                    row["stateText"] = json!(state.text());
                    row["steps"] = steps;
                }
                row
            })
            .collect()
    };
    let (support, accepted, filter) = (
        text(parameters, "support"),
        text(parameters, "accepted"),
        text(parameters, "filter"),
    );
    let changed_only = flag(parameters, "changedOnly");
    let mut items = Vec::new();
    let mut removed = Vec::new();
    let mut earlier = Vec::new();
    for (at, round) in all.iter().enumerate() {
        let rows = rows_of(at + 1, round);
        if at + 1 == all.len() {
            for row in rows {
                if row["removed"] == json!(true) {
                    removed.push(row);
                } else if passes(&row, &support, &accepted, changed_only, &filter) {
                    items.push(row);
                }
            }
        } else {
            earlier.extend(rows.into_iter().filter(|row| row["removed"] != json!(true)));
        }
    }
    // the earlier rounds newest first, as they are shown below the current one
    earlier.sort_by_key(|row| std::cmp::Reverse(row["round"].as_u64().unwrap_or_default()));
    out.insert("rounds".into(), json_value(&round_rows));
    out.insert("items".into(), json_value(&items));
    out.insert("removedItems".into(), json_value(&removed));
    out.insert("earlierItems".into(), json_value(&earlier));
    Ok(out)
}

/// The review file of the parameters' `story`, read, with its hash checked (`hash`).
fn review_edit(context: &Context, parameters: &Parameters) -> Result<(Edit, String), LibError> {
    let path = story_path(&text(parameters, "story"))?;
    let name = super::file_ref(&path).trim_start_matches("story/").to_string();
    let edit = Edit::of(context, parameters, &format!("review/{name}.xml"))?;
    Ok((edit, path))
}

// hemp: dev-aide:outline/ReviewImplementation#e5stn
/// `start#HempReviewRound`: a new round of the story's review, the file made with its `story` when it is not there: now,
/// the user, the HEAD commit of the story's root, and an item for each activity of the story and its detailed stories
/// ([`reviewed_activities`]). `hash` is the review's as read ("" while it is not there).
fn start_review_round(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (edit, story) = review_edit(&context, parameters)?;
    let set = &edit.set;
    super::require_file(&context, set, &story)?;
    let catalog = Catalog::new(&context, set);
    let rows_of = |component: &str, path: &str| catalog.outline(component, path).map(|_| catalog.rows(component, path));
    let activities = reviewed_activities(&rows_of, &set.component, &story);
    let mut taken = match edit.text() {
        Some(text) => super::taken_ids(&context, set, &edit.path, &outline_of(text)?),
        None => HashSet::new(),
    };
    let mut items = Vec::new();
    for activity in &activities {
        let id = new_id('v', &taken)?;
        taken.insert(id.clone());
        let written_ref = Reference::parse(activity)
            .map_or_else(|| activity.clone(), |reference| written(&reference, &set.component));
        items.push((id, written_ref));
    }
    let root = context.root(&set.root_id)?;
    let commit = context
        .git()
        .read(&root.path, &["rev-parse", "-q", "--verify", "HEAD"])
        .map(|out| out.trim().to_string())
        .unwrap_or_else(|err| {
            // a root that is no repository, or has no commit yet: the round has no commit
            tracing::warn!(
                "HEMP review: the commit of {} was not read, the round has none: {err}",
                root.label
            );
            String::new()
        });
    let new = add_round_text(
        edit.text(),
        super::file_ref(&story),
        &now_iso(),
        &current_user(),
        &commit,
        &items,
    )?;
    let rounds = rounds(&outline_of(&new)?).len();
    let mut out = edit.save(&context, new)?;
    out.insert("round".into(), Value::I64(i64::try_from(rounds).unwrap_or_default()));
    out.insert(
        "itemCount".into(),
        Value::I64(i64::try_from(items.len()).unwrap_or_default()),
    );
    out.insert("commit".into(), Value::string(commit));
    Ok(out)
}

// hemp: dev-aide:outline/ReviewImplementation#ercr2
/// `mark#HempReviewItem`: the Business Analyst's mark of an item of the current round (`support`: supported,
/// not-supported, not-applicable; empty takes it off; not given leaves it), with the user and the time, and its `note`
/// when given ([`mark_text`]).
fn mark_review_item(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (edit, _) = review_edit(&context, parameters)?;
    let note = super::items::opt(parameters, "note");
    let new = mark_text(
        edit.require()?,
        &text(parameters, "itemId"),
        super::items::opt(parameters, "support").as_deref(),
        &current_user(),
        &now_iso(),
        note.as_deref(),
    )?;
    if new == edit.require()? {
        let mut out = Parameters::new();
        out.insert("saved".into(), Value::List(Vec::new()));
        out.insert("problems".into(), Value::List(Vec::new()));
        return Ok(out);
    }
    edit.save(&context, new)
}

// hemp: dev-aide:outline/ReviewImplementation#ercr2
/// `accept#HempReviewItem`: the Expert User's acceptance of an item of the current round marked supported or not
/// applicable (`accepted` true or false; empty takes it off), with the user and the time.
fn accept_review_item(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (edit, _) = review_edit(&context, parameters)?;
    let accepted = match text(parameters, "accepted").trim() {
        "" => None,
        "true" | "Y" | "1" => Some(true),
        "false" | "N" | "0" => Some(false),
        other => return Err(LibError::new(format!("{other} is no acceptance: true, false or empty"))),
    };
    let new = accept_text(
        edit.require()?,
        &text(parameters, "itemId"),
        accepted,
        &current_user(),
        &now_iso(),
    )?;
    edit.save(&context, new)
}

#[cfg(test)]
#[path = "review_tests.rs"]
mod tests;
