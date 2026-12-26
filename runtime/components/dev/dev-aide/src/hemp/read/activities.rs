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

//! The activities a link may name, for the activity pickers (`get#HempActivities`): the artifact index for the indexed
//! sets, the files for a worktree's, bounded.

use super::*;

// hemp: dev-aide:outline/Statements dev-aide:outline/BusinessCase dev-aide:outline/Experience
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_activities), get_activities)
}

/// The most activities `get#HempActivities` answers.
const MAX_ACTIVITIES: usize = 200;

/// An activity as a choice: its reference with its component, its story's title and its sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActivityChoice {
    pub reference: String,
    pub component: String,
    pub story: String,
    pub story_title: String,
    pub id: String,
    pub sentence: String,
}

impl ActivityChoice {
    fn json(&self) -> Json {
        json!({
            "reference": self.reference, "component": self.component, "story": self.story,
            "storyTitle": self.story_title, "id": self.id, "sentence": self.sentence,
            "value": self.reference, "label": format!("{}: {}", self.story_title, self.sentence),
        })
    }
}

/// Whether an activity passes the search `needle` (lower case): in its story's title and sentence, or its reference
/// exactly.
pub(crate) fn activity_matches(choice: &ActivityChoice, needle: &str) -> bool {
    needle.is_empty()
        || choice.reference.to_lowercase() == needle
        || format!("{}: {}", choice.story_title, choice.sentence)
            .to_lowercase()
            .contains(needle)
}

/// The live activities of the stories of `set`, read from its files, in story and file order, those passing `needle`,
/// at most `limit` (`truncated` set when there were more).
fn activities_in_files(
    catalog: &Catalog<'_>,
    set: &Set,
    needle: &str,
    limit: usize,
    into: &mut Vec<ActivityChoice>,
    truncated: &mut bool,
) {
    for path in catalog.stories(&set.component) {
        let story = crate::hemp::file_ref(&path).to_string();
        let title = catalog.title(&set.component, &path);
        for row in catalog.rows(&set.component, &path) {
            if row.kind != "activity" || row.removed || row.id.is_empty() {
                continue;
            }
            let choice = ActivityChoice {
                reference: format!("{}:{story}#{}", set.component, row.id),
                component: set.component.clone(),
                story: story.clone(),
                story_title: title.clone(),
                id: row.id.clone(),
                sentence: row.text.clone(),
            };
            if !activity_matches(&choice, needle) {
                continue;
            }
            if into.len() >= limit {
                *truncated = true;
                return;
            }
            into.push(choice);
        }
    }
}

/// The live activities of the indexed component `component` from the artifact index whose sentence or story title has
/// `term` (any case), at most `limit` and one more to tell it was cut, each with its sentence as the files show it;
/// `None` when the index cannot answer (not built, a query refused).
fn activities_in_index(
    context: &Context,
    catalog: &Catalog<'_>,
    component: &str,
    term: &str,
    limit: usize,
) -> Option<Vec<ActivityChoice>> {
    use moqui_core::entity::Condition;
    if !moqui_devkit::index::is_built(&context.factory) {
        return None;
    }
    let mut conditions = vec![
        Condition::equals("artifactKind", Value::string("activity")),
        Condition::equals("component", Value::string(component)),
        Condition::not_equals("summary", Value::string(moqui_devkit::index::hemp::REMOVED_MARK)),
    ];
    let needle = term.trim().to_lowercase();
    // a `_` of the term matches any character here: the rows are matched exactly below
    let plain = term.trim().replace('%', "");
    if !plain.is_empty() {
        // the stories whose title has it: all of their activities match
        let titled: Vec<Value> = catalog
            .stories(component)
            .iter()
            .filter(|path| catalog.title(component, path).to_lowercase().contains(&needle))
            .map(|path| Value::string(format!("story:{component}:{}", crate::hemp::file_ref(path))))
            .collect();
        let sentence = Condition::ignore_case(Condition::like("summary", Value::string(format!("%{plain}%"))));
        conditions.push(if titled.is_empty() {
            sentence
        } else {
            Condition::or(vec![sentence, Condition::is_in("parentArtifactId", titled)])
        });
    }
    let rows = context.facade.find("moqui.devtools.DevArtifact").and_then(|find| {
        find.disable_authz()
            .condition(Condition::and(conditions))
            .order_by("component", false)
            .order_by("filePath", false)
            .order_by("sequenceNum", false)
            .limit(i64::try_from(limit + 1).unwrap_or(i64::MAX))
            .list()
    });
    let rows = match rows {
        Ok(rows) => rows,
        Err(err) => {
            tracing::error!("HEMP activities: the index was not read: {err}");
            return None;
        }
    };
    Some(
        rows.iter()
            .filter_map(|row| {
                let field = |name: &str| {
                    row.get(name)
                        .map(moqui_lib::object::to_plain_string)
                        .unwrap_or_default()
                };
                let reference = Reference::parse(&field("artifactName"))?;
                let component = reference.component.clone()?;
                let story = reference.file();
                Some(ActivityChoice {
                    reference: reference.to_string(),
                    story_title: catalog.title(&component, &format!("{}.xml", story.path)),
                    component,
                    story: story.path.clone(),
                    id: reference.id.clone().unwrap_or_default(),
                    // the sentence as the files show it (actors by name), the index's when the file does not read
                    sentence: catalog.activity_text(&reference).unwrap_or_else(|| field("summary")),
                })
            })
            .filter(|choice| choice.sentence.to_lowercase().contains(&needle) || activity_matches(choice, &needle))
            .collect(),
    )
}

/// `get#HempActivities`: the activities a link from a component may name (the activity pickers of §5 and §7): the live
/// activities of the stories of every set in scope (the component's own first), those whose story title or sentence has
/// `term` (any case), at most `limit` (30 by default, 200 at most) with `truncated` when there were more; from the
/// artifact index for the indexed sets when it is built (one query), and from the files for a worktree's sets and when
/// it is not. With `reference`, that one activity (the label of a picker's current value), none when it is not there.
fn get_activities(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let limit = text(parameters, "limit")
        .trim()
        .parse::<usize>()
        .unwrap_or(30)
        .clamp(1, MAX_ACTIVITIES);
    let mut found: Vec<ActivityChoice> = Vec::new();
    let mut truncated = false;
    let asked = text(parameters, "reference");
    if !asked.trim().is_empty() {
        if let Some(reference) = qualified(&asked, &set.component).filter(|reference| reference.id.is_some()) {
            let component = reference.component.clone().unwrap_or_default();
            let path = format!("{}.xml", reference.path);
            if let Some(row) = catalog
                .rows(&component, &path)
                .into_iter()
                .find(|row| row.kind == "activity" && !row.removed && Some(&row.id) == reference.id.as_ref())
            {
                found.push(ActivityChoice {
                    reference: reference.to_string(),
                    component: component.clone(),
                    story: reference.path.clone(),
                    story_title: catalog.title(&component, &path),
                    id: row.read.id,
                    sentence: row.read.text,
                });
            }
        }
    } else {
        let term = text(parameters, "term");
        let needle = term.trim().to_lowercase();
        // the component's own set first, then the others in scope
        let mut sets: Vec<&Set> = catalog.sets.iter().collect();
        sets.sort_by_key(|other| other.component != set.component);
        // a set at a time, the limit left for each: one query for an indexed set, its files for any other
        for other in sets {
            if found.len() >= limit {
                truncated = true;
                break;
            }
            let left = limit - found.len();
            let from_index = if other.indexed {
                activities_in_index(&context, &catalog, &other.component, &term, left)
            } else {
                None
            };
            match from_index {
                Some(rows) => {
                    truncated |= rows.len() > left;
                    found.extend(rows.into_iter().take(left));
                }
                None => activities_in_files(&catalog, other, &needle, limit, &mut found, &mut truncated),
            }
        }
    }
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert(
        "activities".into(),
        json_value(&found.iter().map(ActivityChoice::json).collect::<Vec<_>>()),
    );
    out.insert("truncated".into(), Value::Bool(truncated));
    Ok(out)
}
