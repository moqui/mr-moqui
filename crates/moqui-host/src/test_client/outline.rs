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

//! A page's accessibility outline (docs/dev/JS-Test-Client.md, "Journeys"): the nodes of CDP
//! `Accessibility.getFullAXTree` as the items a user meets, in reading order, each in its landmark region; the
//! transcript lines of a journey step made from them; and the [`Normalizer`] that writes record ids, generated names,
//! dates, times and volatile values as placeholders, so a transcript changes only when behavior does.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

/// The longest name or value a line keeps; the rest is cut with `…`.
const MAX_TEXT: usize = 300;

/// The rows of one table a transcript lists; a longer table gets one more line with the count of the rest.
const MAX_ROWS: usize = 50;

/// One node of `Accessibility.getFullAXTree`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct AxNode {
    pub id: String,
    pub children: Vec<String>,
    pub role: String,
    pub name: String,
    pub value: String,
    pub ignored: bool,
    /// The properties that are true or have a value: `focusable`, `readonly`, `level`, `checked`, ...
    pub props: BTreeMap<String, String>,
    /// The DOM node, for its box.
    pub backend: Option<i64>,
}

/// The nodes of a `getFullAXTree` answer, the root first.
pub(crate) fn parse_ax_tree(answer: &Value) -> Vec<AxNode> {
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    answer["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|node| {
            let mut props = BTreeMap::new();
            for prop in node["properties"].as_array().into_iter().flatten() {
                let value = &prop["value"]["value"];
                let shown = match value {
                    Value::Bool(false) | Value::Null => continue,
                    Value::String(text) if text == "false" => continue,
                    other => text(other),
                };
                if let Some(name) = prop["name"].as_str() {
                    props.insert(name.to_string(), shown);
                }
            }
            AxNode {
                id: text(&node["nodeId"]),
                children: node["childIds"].as_array().into_iter().flatten().map(text).collect(),
                role: text(&node["role"]["value"]),
                name: text(&node["name"]["value"]),
                value: text(&node["value"]["value"]),
                ignored: node["ignored"] == true,
                props,
                backend: node["backendDOMNodeId"].as_i64(),
            }
        })
        .collect()
}

/// What an outline item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A heading of its level.
    Heading(u8),
    /// A button, link, tab, menu item or option: listed on its region's line.
    Control,
    /// A text box, combo box, check box, radio button, switch, slider or list box: a line of its own with its value.
    Field,
    /// A status or alert: a line with its text.
    Message,
    /// A table or grid, with its rows.
    Table,
    Text,
    Image,
}

/// One item of an outline.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    pub kind: Kind,
    pub role: String,
    pub name: String,
    pub value: String,
    /// The states a user sees: `selected`, `checked`, `expanded`, `pressed`, `disabled`, `readonly`, `required`.
    pub states: Vec<String>,
    /// The landmark region it is in: `header`, `nav`, `main`, `aside`, `footer`, `search`, `form "name"`, `region
    /// "name"`, `dialog "name"`, or `page` outside every landmark.
    pub region: String,
    /// A table's rows, each as its cells' text.
    pub rows: Vec<String>,
    pub backend: Option<i64>,
}

impl Item {
    /// The item as a layout key: its role and quoted name.
    pub(crate) fn key(&self) -> String {
        format!("{} {}", self.role, quote(&self.name))
    }

    /// Whether the layout measures it: a control or a field.
    pub(crate) fn interactive(&self) -> bool {
        matches!(self.kind, Kind::Control | Kind::Field)
    }
}

/// A landmark region of an outline, in reading order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Region {
    pub name: String,
    pub backend: Option<i64>,
}

/// A page's outline: its items in reading order and its landmark regions.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Outline {
    pub items: Vec<Item>,
    pub regions: Vec<Region>,
}

const CONTROLS: [&str; 9] = [
    "button",
    "link",
    "tab",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "option",
    "treeitem",
    "PopUpButton",
];
const FIELDS: [&str; 9] = [
    "textbox",
    "searchbox",
    "combobox",
    "spinbutton",
    "slider",
    "checkbox",
    "radio",
    "switch",
    "listbox",
];
const STATES: [&str; 7] = [
    "selected", "checked", "expanded", "pressed", "disabled", "readonly", "required",
];

/// The region name of a landmark role with its accessible name, or `None` for a role that is not a landmark. A form
/// or a region is a landmark only with a name, as for assistive technology.
fn landmark(role: &str, name: &str) -> Option<String> {
    match role {
        "banner" => Some("header".to_string()),
        "navigation" => Some("nav".to_string()),
        "main" => Some("main".to_string()),
        "complementary" => Some("aside".to_string()),
        "contentinfo" => Some("footer".to_string()),
        "search" => Some("search".to_string()),
        "dialog" | "alertdialog" => Some(format!("dialog {}", quote(name))),
        "form" | "region" if !name.trim().is_empty() => Some(format!("{role} {}", quote(name))),
        _ => None,
    }
}

/// `text` with its white space collapsed, cut at [`MAX_TEXT`] characters.
pub(crate) fn clean(text: &str) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() > MAX_TEXT {
        let cut: String = joined.chars().take(MAX_TEXT).collect();
        format!("{cut}…")
    } else {
        joined
    }
}

/// `text` cleaned and in double quotes, a quote or backslash in it escaped.
pub(crate) fn quote(text: &str) -> String {
    format!("\"{}\"", clean(text).replace('\\', "\\\\").replace('"', "\\\""))
}

/// The outline of the nodes of one `getFullAXTree` answer.
pub(crate) fn outline(nodes: &[AxNode]) -> Outline {
    let by_id: HashMap<&str, &AxNode> = nodes.iter().map(|node| (node.id.as_str(), node)).collect();
    let mut out = Outline::default();
    if let Some(root) = nodes.first() {
        walk(root, &by_id, "page", &mut out);
    }
    out
}

fn walk(node: &AxNode, by_id: &HashMap<&str, &AxNode>, region: &str, out: &mut Outline) {
    let children = |node: &AxNode| -> Vec<&AxNode> {
        node.children
            .iter()
            .filter_map(|id| by_id.get(id.as_str()).copied())
            .collect()
    };
    if node.ignored {
        for child in children(node) {
            walk(child, by_id, region, out);
        }
        return;
    }
    let role = node.role.as_str();
    let states: Vec<String> = STATES
        .iter()
        .filter_map(|state| {
            let value = node.props.get(*state)?;
            Some(if value == "mixed" {
                format!("{state}=mixed")
            } else {
                (*state).to_string()
            })
        })
        .collect();
    let item = |kind: Kind, out: &mut Outline| {
        out.items.push(Item {
            kind,
            role: role.to_string(),
            name: clean(&node.name),
            value: clean(&node.value),
            states: states.clone(),
            region: region.to_string(),
            rows: Vec::new(),
            backend: node.backend,
        });
    };
    if let Some(name) = landmark(role, &node.name) {
        out.regions.push(Region {
            name: name.clone(),
            backend: node.backend,
        });
        for child in children(node) {
            walk(child, by_id, &name, out);
        }
        return;
    }
    match role {
        "heading" => {
            let level = node
                .props
                .get("level")
                .and_then(|level| level.parse().ok())
                .unwrap_or(2);
            item(Kind::Heading(level), out);
        }
        _ if CONTROLS.contains(&role) => item(Kind::Control, out),
        _ if FIELDS.contains(&role) => item(Kind::Field, out),
        "status" | "alert" | "log" | "timer" => {
            let mut text = clean(&node.name);
            if text.is_empty() {
                text = subtree_text(node, by_id);
            }
            if !text.is_empty() {
                out.items.push(Item {
                    kind: Kind::Message,
                    role: role.to_string(),
                    name: text,
                    value: String::new(),
                    states: Vec::new(),
                    region: region.to_string(),
                    rows: Vec::new(),
                    backend: node.backend,
                });
            }
        }
        "table" | "grid" | "treegrid" => {
            let mut rows = Vec::new();
            collect_rows(node, by_id, &mut rows);
            out.items.push(Item {
                kind: Kind::Table,
                role: "table".to_string(),
                name: clean(&node.name),
                value: String::new(),
                states: Vec::new(),
                region: region.to_string(),
                rows,
                backend: node.backend,
            });
        }
        "image" | "img" if !node.name.trim().is_empty() => item(Kind::Image, out),
        "StaticText" => {
            let text = clean(&node.name);
            if !text.is_empty() {
                item(Kind::Text, out);
            }
        }
        // a label's text is its field's name
        "LabelText" => {}
        _ => {
            for child in children(node) {
                walk(child, by_id, region, out);
            }
        }
    }
}

/// The text of the static text under `node`, joined by spaces.
fn subtree_text(node: &AxNode, by_id: &HashMap<&str, &AxNode>) -> String {
    let mut parts = Vec::new();
    let mut stack = vec![node];
    while let Some(next) = stack.pop() {
        if next.role == "StaticText" && !next.ignored {
            parts.push(clean(&next.name));
            continue;
        }
        for id in next.children.iter().rev() {
            if let Some(child) = by_id.get(id.as_str()) {
                stack.push(child);
            }
        }
    }
    clean(&parts.join(" "))
}

/// The rows of a table, each as its cells' text joined by ` | `.
fn collect_rows(node: &AxNode, by_id: &HashMap<&str, &AxNode>, rows: &mut Vec<String>) {
    for id in &node.children {
        let Some(child) = by_id.get(id.as_str()) else { continue };
        if child.role == "row" && !child.ignored {
            let cells: Vec<String> = child
                .children
                .iter()
                .filter_map(|id| by_id.get(id.as_str()))
                .map(|cell| subtree_text(cell, by_id))
                .collect();
            rows.push(cells.join(" | "));
        } else {
            collect_rows(child, by_id, rows);
        }
    }
}

/// The transcript lines of an outline, in reading order: one `region <name>:` line for the controls of each region,
/// at the place the region starts, and a line of its own for each heading, field, message, table row, image and
/// text.
pub(crate) fn transcript_lines(outline: &Outline) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    // the line index of each region's line, and its controls
    let mut region_line: HashMap<String, usize> = HashMap::new();
    let mut controls: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let states = |item: &Item| -> String { item.states.iter().map(|state| format!(" {state}")).collect() };
    for item in &outline.items {
        let at = *region_line.entry(item.region.clone()).or_insert_with(|| {
            lines.push(String::new());
            lines.len() - 1
        });
        match item.kind {
            Kind::Control => controls
                .entry(at)
                .or_default()
                .push(format!("{}{}", item.key(), states(item))),
            Kind::Heading(level) => lines.push(format!("heading {level} {}", quote(&item.name))),
            Kind::Field => {
                let role = if matches!(item.role.as_str(), "textbox" | "searchbox") {
                    String::new()
                } else {
                    format!(" {}", item.role)
                };
                let value = if item.value.is_empty() {
                    String::new()
                } else {
                    format!(" value {}", quote(&item.value))
                };
                lines.push(format!("field {}{role}{value}{}", quote(&item.name), states(item)));
            }
            Kind::Message => lines.push(format!("{} {}", item.role, quote(&item.name))),
            Kind::Table => {
                let name = if item.name.is_empty() {
                    String::new()
                } else {
                    format!(" {}", quote(&item.name))
                };
                lines.push(format!("table{name} rows {}", item.rows.len()));
                for row in item.rows.iter().take(MAX_ROWS) {
                    lines.push(format!("row {}", quote(row)));
                }
                if item.rows.len() > MAX_ROWS {
                    lines.push(format!("row … {} more", item.rows.len() - MAX_ROWS));
                }
            }
            Kind::Image => lines.push(format!("image {}", quote(&item.name))),
            Kind::Text => lines.push(format!("text {}", quote(&item.name))),
        }
    }
    let names: HashMap<usize, String> = region_line.into_iter().map(|(name, at)| (at, name)).collect();
    lines
        .into_iter()
        .enumerate()
        .filter_map(|(at, line)| {
            if let Some(name) = names.get(&at) {
                let listed = controls.get(&at)?;
                Some(format!("region {name}: {}", listed.join(", ")))
            } else {
                Some(line)
            }
        })
        .collect()
}

/// What [`Normalizer::volatile`] takes: a literal text or a pattern.
#[derive(Clone, Debug)]
pub(crate) enum Volatile {
    Text(String),
    Pattern(regex::Regex),
}

/// Writes the values that change from run to run as placeholders, the same value as the same placeholder across one
/// journey's steps: record ids and sequence values as `<id1>`, `<id2>` in order of first appearance; the journey's
/// generated names as `<name1>`, ...; dates, times and date-times as `<date>`, `<time>`, `<datetime>`; the values a
/// journey marks volatile as `<value>`. A relative date (`today`, `3 days ago`), a count and the order of rows stay.
#[derive(Clone, Debug, Default)]
pub(crate) struct Normalizer {
    ids: Vec<String>,
    names: Vec<String>,
    seen_names: Vec<String>,
    volatile: Vec<Volatile>,
}

struct Patterns {
    datetime: regex::Regex,
    dates: Vec<regex::Regex>,
    time: regex::Regex,
    date_time: regex::Regex,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: std::sync::OnceLock<Patterns> = std::sync::OnceLock::new();
    PATTERNS.get_or_init(|| {
        let month = "(?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Sept|Oct|Nov|Dec)[a-z]*\\.?";
        let re = |text: &str| regex::Regex::new(text).expect("a fixed pattern");
        Patterns {
            datetime: re(r"\b\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:?\d{2})?"),
            dates: vec![
                re(r"\b\d{4}-\d{2}-\d{2}\b"),
                re(r"\b\d{1,2}/\d{1,2}/\d{2,4}\b"),
                re(&format!(r"\b{month} \d{{1,2}},? \d{{4}}\b")),
                re(&format!(r"\b\d{{1,2}} {month},? \d{{4}}\b")),
            ],
            time: re(r"\b\d{1,2}:\d{2}(?::\d{2})?(?:\s?[AaPp]\.?[Mm]\.?)?"),
            date_time: re(r"<date>[ T,]+(?:at )?<time>"),
        }
    })
}

impl Normalizer {
    /// Write `name`, a name the journey generated, as `<nameN>`.
    pub(crate) fn name(&mut self, name: &str) {
        let name = clean(name);
        if !name.is_empty() && !self.names.contains(&name) {
            self.names.push(name);
            // the longest first, so a name that starts another is not taken for it
            self.names.sort_by_key(|name| std::cmp::Reverse(name.len()));
        }
    }

    /// Write what `volatile` matches as `<value>`.
    pub(crate) fn volatile(&mut self, volatile: Volatile) {
        self.volatile.push(volatile);
    }

    /// `line` with its changing values as placeholders.
    pub(crate) fn line(&mut self, line: &str) -> String {
        let mut text = line.to_string();
        for volatile in &self.volatile {
            text = match volatile {
                Volatile::Text(value) if !value.is_empty() => text.replace(value.as_str(), "<value>"),
                Volatile::Text(_) => text,
                Volatile::Pattern(re) => re.replace_all(&text, "<value>").into_owned(),
            };
        }
        text = self.replace_names(&text);
        let patterns = patterns();
        text = patterns.datetime.replace_all(&text, "<datetime>").into_owned();
        for date in &patterns.dates {
            text = date.replace_all(&text, "<date>").into_owned();
        }
        text = patterns.time.replace_all(&text, "<time>").into_owned();
        text = patterns.date_time.replace_all(&text, "<datetime>").into_owned();
        self.replace_ids(&text)
    }

    fn replace_names(&mut self, text: &str) -> String {
        if self.names.is_empty() {
            return text.to_string();
        }
        let mut out = String::new();
        let mut rest = text;
        loop {
            let found = self
                .names
                .iter()
                .filter_map(|name| rest.find(name.as_str()).map(|at| (at, name.clone())))
                .min_by_key(|(at, name)| (*at, std::cmp::Reverse(name.len())));
            let Some((at, name)) = found else { break };
            out.push_str(&rest[..at]);
            let number = match self.seen_names.iter().position(|seen| *seen == name) {
                Some(index) => index + 1,
                None => {
                    self.seen_names.push(name.clone());
                    self.seen_names.len()
                }
            };
            out.push_str(&format!("<name{number}>"));
            rest = &rest[at + name.len()..];
        }
        out.push_str(rest);
        out
    }

    /// A run of 5 or more digits that is a word of its own, not a part of an amount (`12345.67`, `1,234,567`): a
    /// record id or sequence value.
    fn replace_ids(&mut self, text: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::new();
        let mut index = 0;
        let word = |c: char| c.is_alphanumeric() || c == '_';
        while index < chars.len() {
            if !chars[index].is_ascii_digit() || (index > 0 && word(chars[index - 1])) {
                out.push(chars[index]);
                index += 1;
                continue;
            }
            let start = index;
            while index < chars.len() && chars[index].is_ascii_digit() {
                index += 1;
            }
            let run: String = chars[start..index].iter().collect();
            let next_word = index < chars.len() && word(chars[index]);
            let digit_at = |at: Option<usize>| at.and_then(|at| chars.get(at)).is_some_and(char::is_ascii_digit);
            let amount_before = start >= 2 && matches!(chars[start - 1], '.' | ',') && digit_at(Some(start - 2));
            let amount_after = index < chars.len() && matches!(chars[index], '.' | ',') && digit_at(Some(index + 1));
            if run.len() >= 5 && !next_word && !amount_before && !amount_after {
                let number = match self.ids.iter().position(|seen| *seen == run) {
                    Some(at) => at + 1,
                    None => {
                        self.ids.push(run);
                        self.ids.len()
                    }
                };
                out.push_str(&format!("<id{number}>"));
            } else {
                out.push_str(&run);
            }
        }
        out
    }
}
