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

//! The find map rules (Big-Reviews1 2.8, from 1.3): a map given to `EntityFind.condition(map)` leaves out a key that is
//! not a field (or alias) of the entity, and `one()` with the whole primary key leaves out the map's other fields
//! (docs/dev/JS-Core-API.md, EntityFind). Both are silent, so a literal map is checked against the entity definitions:
//!
//! - `find-map-unknown-field`: a key of a literal map that is not a field of the entity.
//! - `bulk-map-unknown-field`: the same in a find that ends in `deleteAll()`, `updateAll()` or `purge()`, which refuses
//!   such a name when it runs. Read here too: a map a constant of the file holds (`condition(key)`), and one given to a
//!   function of the file that deletes or updates by it (`const clear = (entity, map) => ec.entity.find(entity)
//!   .condition(map).deleteAll()`).
//! - `find-map-pk-drops`: a literal map, in a find ending `one()`, with fields beside a whole primary key: those
//!   fields are not conditions (use `.condition(field, value)` for each, or Mantle's `lib.oneWith`).
//!
//! A find is read from `ec.entity.find(entity)` and its chain, and from the components' helpers that take an entity
//! and a map (`one(entity, {...})`, `find(entity, {...})`, `rows(entity, {...})`, `lib.one`): a helper is read for
//! whether it passes its map to `condition` (one that applies each entry with `condition(field, value)` drops nothing
//! and refuses a name that is no field, so it is not checked) and ends in `one()`, where it is defined: in the file (the
//! nearest definition whose block holds the call), in a file taken with `ec.resource.script("component://...")`, else
//! by its name. The entity is a string, a string constant (`const ORDER = "mantle.order.OrderHeader"`, `M +
//! "SmithyAccount"`, `E.CONTROL`, one taken from another file), or anything else (a variable), which is passed over.

use std::collections::{BTreeMap, BTreeSet};

use moqui_db::json_field::JsonKey;

use super::lex;

/// What the rules read of an entity: its full name, fields (aliases of a view) and primary key.
#[derive(Debug, Clone)]
pub struct EntityShape {
    pub full_name: String,
    pub fields: BTreeSet<String>,
    /// The json ones: no condition compares one, so a map that has one is refused; it takes their keys
    /// (`customFields.severity`).
    pub json: BTreeSet<String>,
    /// The date-time ones, which a script reads as the text of their milliseconds.
    pub times: BTreeSet<String>,
    pub pk: Vec<String>,
}

impl EntityShape {
    fn has(&self, name: &str) -> bool {
        (self.fields.contains(name) && !self.json.contains(name))
            || JsonKey::split(name)
                .is_some_and(|(field, rest)| self.json.contains(field) && JsonKey::of(field, rest).is_ok())
    }
}

/// The entity definitions the rules check a map against, by any name a find takes (full, short or short alias).
pub trait Entities {
    fn shape(&self, name: &str) -> Option<EntityShape>;
}

impl Entities for moqui_db::model::EntityModel {
    fn shape(&self, name: &str) -> Option<EntityShape> {
        let entity = self.entity(name).ok()?;
        let fields: BTreeSet<String> = entity.field_names().into_iter().map(str::to_string).collect();
        Some(EntityShape {
            full_name: entity.full_name.clone(),
            json: fields
                .iter()
                .filter(|name| entity.is_json_field(name))
                .cloned()
                .collect(),
            times: fields
                .iter()
                .filter(|name| {
                    entity
                        .java_type_of(name)
                        .is_some_and(|java| java.ends_with("Timestamp"))
                })
                .cloned()
                .collect(),
            fields,
            pk: entity.pk_field_names().into_iter().map(str::to_string).collect(),
        })
    }
}

/// One finding of a map: its index, rule, entity, and the keys concerned.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct MapFinding {
    pub(super) at: usize,
    pub(super) rule: &'static str,
    pub(super) entity: String,
    pub(super) keys: Vec<String>,
}

pub(super) const UNKNOWN_FIELD: &str = "find-map-unknown-field";
pub(super) const BULK_UNKNOWN_FIELD: &str = "bulk-map-unknown-field";
pub(super) const PK_DROPS: &str = "find-map-pk-drops";

/// The names a helper of the components goes by, and whether one not defined in the file ends in `one()`.
const HELPERS: &[(&str, bool)] = &[
    ("one", true),
    ("oneWith", true),
    ("findOne", true),
    ("row", true),
    ("find", false),
    ("rows", false),
    ("list", false),
    ("first", false),
];

/// What a find ends in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ends {
    One,
    /// A `deleteAll()`, `updateAll()` or `purge()`.
    Bulk,
    Other,
}

const BULK_METHODS: &[&str] = &["deleteAll", "updateAll", "purge"];

/// What a helper defined in the file does with its map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Helper {
    /// It passes the map to `condition`, and ends so.
    Map(Ends),
    /// It is not a find with a map: it applies the entries one by one, or is not about entities.
    Other,
}

/// What a find or a helper's call in the text answers: a row, or rows, of an entity.
#[derive(Debug)]
pub(super) struct Rows {
    /// Where its expression starts (`ec` of `ec.entity.find(...)...`, `lib` of `lib.one(...)`) and the index after it.
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) entity: EntityShape,
}

/// The findings of the finds in `text` (`masked` its [`lex::mask`]), the rows they answer, and how many finds named an
/// entity the rules could not resolve. `imported` gives what another file exports by its `component://` location, for the helpers and
/// constants a file takes from one (`const {one, F} = ec.resource.script(...)`, `lib.one(...)`).
pub(super) fn sites<'e>(
    text: &[u8],
    masked: &[u8],
    entities: &dyn Entities,
    imported: &dyn Fn(&str) -> Option<&'e Exports>,
) -> (Vec<MapFinding>, Vec<Rows>, usize) {
    let facts = Facts::read(text, masked);
    let mut found = Vec::new();
    let mut rows = Vec::new();
    let mut unresolved = 0;
    let mut at = 0;
    while let Some(&byte) = masked.get(at) {
        if !lex::is_ident_start(byte) || (at > 0 && lex::is_ident_byte(masked[at - 1])) {
            at += 1;
            continue;
        }
        let Some((name, after)) = lex::ident_at(masked, at) else {
            at += 1;
            continue;
        };
        let start = at;
        at = after;
        let named = HELPERS.iter().find(|(helper, _)| *helper == name).map(|(_, one)| *one);
        let open = lex::skip_trivia(masked, after);
        if masked.get(open) != Some(&b'(') {
            continue;
        }
        // a definition (`function one(`) is not a call
        if preceded_by(masked, start, b"function") {
            continue;
        }
        let default = named.map(|one| Helper::Map(if one { Ends::One } else { Ends::Other }));
        let kind = if start > 0 && masked[start - 1] == b'.' {
            if preceded_by(masked, start - 1, b"ec.entity") {
                default.and(Some(Helper::Map(Ends::Other)))
            } else {
                // another file's helper: `lib.one` of a file it names, else (`policy().find`) by its name
                object_before(masked, start - 1)
                    .and_then(|object| facts.imports.objects.get(object))
                    .and_then(|location| imported(location))
                    .and_then(|exports| exports.helpers.get(name).copied())
                    .or(default)
            }
        } else if let Some(local) = facts.helpers.lookup(name, start) {
            Some(*local)
        } else {
            facts
                .imports
                .names
                .get(name)
                .and_then(|(location, exported)| imported(location).and_then(|e| e.helpers.get(exported).copied()))
                .or(default)
        };
        let Some(Helper::Map(helper_ends)) = kind else {
            continue;
        };
        let (arguments, call_end) = lex::arguments(text, open);
        let Some(&(entity_start, entity_end)) = arguments.first() else {
            continue;
        };
        let constant = |name: &str| facts.constant(name, start, imported);
        let Some(entity_name) = string_sum(text, entity_start, entity_end, &constant) else {
            // a name that is no string at all is some other call (`rows.find(row => ...)`); a string no definition
            // has is counted
            if text.get(entity_start).is_some_and(|byte| matches!(byte, b'"' | b'\'')) {
                unresolved += 1;
            }
            continue;
        };
        let Some(entity) = entities.shape(&entity_name) else {
            unresolved += 1;
            continue;
        };
        let map_named = |at: usize| facts.map(text, at, start);
        let mut given = Given::default();
        if let Some(&(map_start, _)) = arguments.get(1) {
            given.map(text, map_start, &map_named);
        }
        if let Some(end) = rows_end(masked, call_end, name != "find") {
            rows.push(Rows {
                start: expression_start(masked, start),
                end,
                entity: entity.clone(),
            });
        }
        let ends = if helper_ends == Ends::Other {
            chain(text, masked, call_end, &mut given, &map_named)
        } else {
            helper_ends
        };
        check(&entity, &given, ends, &mut found);
    }
    (found, rows, unresolved)
}

/// The index after what answers rows of a find's call that ends at `at`: its `one()` or `list()`, or the call itself when it
/// answers them (`one(entity, {...})`).
fn rows_end(masked: &[u8], mut at: usize, answers: bool) -> Option<usize> {
    if answers {
        return Some(at);
    }
    loop {
        let (method, open) = member_at(masked, at)?;
        if masked.get(open) != Some(&b'(') {
            return None;
        }
        at = lex::skip_group(masked, open);
        if matches!(method, "one" | "list") {
            return Some(at);
        }
    }
}

/// The member named at `at` (`.name`, `?.name`), and the index of what follows its name.
pub(super) fn member_at(masked: &[u8], at: usize) -> Option<(&str, usize)> {
    let dot = lex::skip_trivia(masked, at);
    let next = match (masked.get(dot)?, masked.get(dot + 1)?) {
        (b'?', b'.') => dot + 2,
        (b'.', byte) if *byte != b'.' => dot + 1,
        _ => return None,
    };
    let (name, after) = lex::ident_at(masked, lex::skip_trivia(masked, next))?;
    Some((name, lex::skip_trivia(masked, after)))
}

/// Where the dotted name that holds the identifier at `at` starts.
fn expression_start(masked: &[u8], at: usize) -> usize {
    masked
        .get(..at)
        .unwrap_or_default()
        .iter()
        .rposition(|byte| !lex::is_ident_byte(*byte) && *byte != b'.')
        .map_or(0, |before| before + 1)
}

/// The name of the object a member call at `dot` is made on (`lib` of `lib.one(`), when it is a plain name.
fn object_before(masked: &[u8], dot: usize) -> Option<&str> {
    let before = masked.get(..dot)?;
    let start = before
        .iter()
        .rposition(|byte| !lex::is_ident_byte(*byte))
        .map_or(0, |at| at + 1);
    if start > 0 && before[start - 1] == b'.' {
        return None;
    }
    std::str::from_utf8(before.get(start..)?)
        .ok()
        .filter(|name| !name.is_empty())
}

/// Whether `word` ends just before `at`, after whitespace, as a whole name.
pub(super) fn preceded_by(masked: &[u8], at: usize, word: &[u8]) -> bool {
    let end = masked
        .get(..at)
        .unwrap_or_default()
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map_or(0, |end| end + 1);
    end >= word.len()
        && masked.get(end - word.len()..end) == Some(word)
        && (end == word.len() || !lex::is_ident_byte(masked[end - word.len() - 1]))
}

/// What a find is given: literal maps by where each starts, those a constant of the file holds, and the fields named
/// alone (`condition("field", value)`).
#[derive(Default)]
struct Given {
    maps: Vec<(usize, lex::ObjectLiteral)>,
    named: Vec<(usize, lex::ObjectLiteral)>,
    single: BTreeSet<String>,
}

impl Given {
    /// The map given at `at`: a literal, or a constant's name.
    fn map(&mut self, text: &[u8], at: usize, map_named: &dyn Fn(usize) -> Option<lex::ObjectLiteral>) {
        if let Some(map) = lex::object_at(text, at) {
            self.maps.push((at, map));
        } else if let Some(map) = map_named(at) {
            self.named.push((at, map));
        }
    }
}

/// The methods called on what a call returns, from `at` (after its `)`): what they give the find, and what it ends in.
fn chain(
    text: &[u8],
    masked: &[u8],
    mut at: usize,
    given: &mut Given,
    map_named: &dyn Fn(usize) -> Option<lex::ObjectLiteral>,
) -> Ends {
    loop {
        let dot = lex::skip_trivia(masked, at);
        let next = match (masked.get(dot), masked.get(dot + 1)) {
            (Some(b'?'), Some(b'.')) => dot + 2,
            (Some(b'.'), Some(byte)) if *byte != b'.' => dot + 1,
            _ => return Ends::Other,
        };
        let Some((method, after)) = lex::ident_at(masked, lex::skip_trivia(masked, next)) else {
            return Ends::Other;
        };
        let open = lex::skip_trivia(masked, after);
        if masked.get(open) != Some(&b'(') {
            return Ends::Other;
        }
        let (arguments, end) = lex::arguments(text, open);
        match method {
            "one" => return Ends::One,
            "condition" => match arguments.as_slice() {
                [(start, _)] => given.map(text, *start, map_named),
                [(start, _), _] => {
                    if let Some((field, _)) = lex::string_at(text, *start) {
                        given.single.insert(field);
                    }
                }
                _ => {}
            },
            "list" | "count" | "iterator" | "listCount" => return Ends::Other,
            bulk if BULK_METHODS.contains(&bulk) => return Ends::Bulk,
            _ => {}
        }
        at = end;
    }
}

/// The findings of a find over `entity` with what it is `given`.
fn check(entity: &EntityShape, given: &Given, ends: Ends, found: &mut Vec<MapFinding>) {
    let Given { maps, named, single } = given;
    let unknown = |map: &lex::ObjectLiteral| -> Vec<(usize, String)> {
        map.keys
            .iter()
            .filter(|key| !entity.has(&key.name))
            .map(|key| (key.at, key.name.clone()))
            .collect()
    };
    let bulk = ends == Ends::Bulk;
    let mut add = |at: usize, name: String| {
        found.push(MapFinding {
            at,
            rule: if bulk { BULK_UNKNOWN_FIELD } else { UNKNOWN_FIELD },
            entity: entity.full_name.clone(),
            keys: vec![name],
        });
    };
    for (_, map) in maps {
        unknown(map).into_iter().for_each(|(at, name)| add(at, name));
    }
    if bulk {
        for (used_at, map) in named {
            unknown(map).into_iter().for_each(|(_, name)| add(*used_at, name));
        }
    }
    if ends != Ends::One || entity.pk.is_empty() {
        return;
    }
    let named: BTreeSet<&str> = maps
        .iter()
        .flat_map(|(_, map)| map.keys.iter().map(|key| key.name.as_str()))
        .chain(single.iter().map(String::as_str))
        .collect();
    if !entity.pk.iter().all(|key| named.contains(key.as_str())) {
        return;
    }
    for (at, map) in maps {
        let dropped: Vec<String> = map
            .keys
            .iter()
            .map(|key| &key.name)
            .filter(|key| entity.has(key) && !entity.pk.contains(key))
            .cloned()
            .collect();
        if !dropped.is_empty() {
            found.push(MapFinding {
                at: *at,
                rule: PK_DROPS,
                entity: entity.full_name.clone(),
                keys: dropped,
            });
        }
    }
}

/// The value of `text[start..end]` when it is a string literal, a known constant, or a `+` of them.
fn string_sum(text: &[u8], start: usize, end: usize, constant: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::new();
    let mut at = lex::skip_trivia(text, start);
    loop {
        if let Some((literal, after)) = lex::string_at(text, at) {
            out.push_str(&literal);
            at = after;
        } else {
            let (name, mut after) = lex::ident_at(text, at)?;
            let mut name = name.to_string();
            if text.get(after) == Some(&b'.') {
                let (property, next) = lex::ident_at(text, after + 1)?;
                name = format!("{name}.{property}");
                after = next;
            }
            out.push_str(&constant(&name)?);
            at = after;
        }
        at = lex::skip_trivia(text, at);
        if at >= end || matches!(text.get(at), Some(b',' | b';' | b')' | b']' | b'}')) {
            return Some(out);
        }
        if text.get(at) != Some(&b'+') {
            return None;
        }
        at = lex::skip_trivia(text, at + 1);
    }
}

/// Names declared in a text, each with where it is declared and where its block ends, so a use sees the nearest
/// declaration before it whose block holds it.
#[derive(Debug)]
pub(super) struct Scoped<T> {
    pub(super) entries: Vec<(String, usize, usize, T)>,
}

impl<T> Scoped<T> {
    pub(super) fn lookup(&self, name: &str, at: usize) -> Option<&T> {
        self.entries
            .iter()
            .filter(|(entry, declared, end, _)| entry == name && *declared < at && at < *end)
            .max_by_key(|(_, declared, _, _)| *declared)
            .map(|(_, _, _, value)| value)
    }

    /// The entries declared at the file's level (their block is the whole text).
    fn file_level(&self, len: usize) -> impl Iterator<Item = (&String, &T)> {
        self.entries
            .iter()
            .filter(move |(_, _, end, _)| *end >= len)
            .map(|(name, _, _, value)| (name, value))
    }
}

/// What another file gives a file that takes it with `ec.resource.script`: its file-level helpers and constants.
#[derive(Debug, Default, Clone)]
pub(super) struct Exports {
    helpers: BTreeMap<String, Helper>,
    constants: BTreeMap<String, String>,
}

/// What a file takes from others: names destructured from a file (`const {one: row, F} = ec.resource.script(...)`, by
/// the local name: the file and the exported name), and names bound to one (`const lib = ec.resource.script(...)`).
#[derive(Debug, Default)]
struct Imports {
    names: BTreeMap<String, (String, String)>,
    objects: BTreeMap<String, String>,
}

/// What the rules read of a file's own text: its string constants, helpers and imports.
struct Facts {
    constants: Scoped<String>,
    helpers: Scoped<Helper>,
    /// Where the literal map of a constant starts.
    maps: Scoped<usize>,
    imports: Imports,
}

impl Facts {
    fn read(text: &[u8], masked: &[u8]) -> Self {
        let declared = declarations(masked);
        let functions = function_names(masked);
        let mut positions: Vec<usize> = declared.iter().map(|declaration| declaration.at).collect();
        positions.extend(functions.iter().map(|(_, at, _)| *at));
        let ends = block_ends(masked, &positions);
        let end_of = |at: usize| ends.get(&at).copied().unwrap_or(masked.len());
        let mut constants = Scoped { entries: Vec::new() };
        let mut helpers = Scoped { entries: Vec::new() };
        let mut maps = Scoped { entries: Vec::new() };
        let mut imports = Imports::default();
        for declaration in &declared {
            let end = end_of(declaration.at);
            let value_start = declaration.value;
            if let Some(location) = script_location(text, value_start) {
                match &declaration.pattern {
                    Pattern::Name(name) => {
                        imports.objects.insert(name.clone(), location);
                    }
                    Pattern::Destructured(names) => {
                        for (local, exported) in names {
                            imports
                                .names
                                .insert(local.clone(), (location.clone(), exported.clone()));
                        }
                    }
                }
                continue;
            }
            let name = match &declaration.pattern {
                Pattern::Name(name) => name,
                Pattern::Destructured(names) => {
                    // `const {one, F} = lib`, of a name bound to a file
                    if let Some((object, _)) = lex::ident_at(text, value_start) {
                        if let Some(location) = imports.objects.get(object).cloned() {
                            for (local, exported) in names {
                                imports
                                    .names
                                    .insert(local.clone(), (location.clone(), exported.clone()));
                            }
                        }
                    }
                    continue;
                }
            };
            if HELPERS.iter().any(|(helper, _)| helper == name) {
                let body = String::from_utf8_lossy(definition_body(text, masked, value_start));
                helpers
                    .entries
                    .push((name.clone(), declaration.at, end, classify(&body)));
                continue;
            }
            let body = definition_body(text, masked, value_start);
            if is_bulk_helper(body) {
                helpers
                    .entries
                    .push((name.clone(), declaration.at, end, Helper::Map(Ends::Bulk)));
                continue;
            }
            if text.get(value_start) == Some(&b'{') {
                maps.entries.push((name.clone(), declaration.at, end, value_start));
                // an object of names: `E.CONTROL`, for a name in capitals only (a row's `row.entityName` is no constant)
                if !name
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
                {
                    continue;
                }
                if let Some(object) = lex::object_at(text, value_start) {
                    for key in object.keys {
                        let Some((key_start, key_end)) = key.value else {
                            continue;
                        };
                        if let Some((value, after)) = lex::string_at(text, key_start) {
                            if lex::skip_trivia(text, after) >= key_end {
                                constants
                                    .entries
                                    .push((format!("{name}.{}", key.name), declaration.at, end, value));
                            }
                        }
                    }
                }
                continue;
            }
            // a constant is a sum of strings on its line, up to a `,` or `;` (a value that runs past its line is none)
            let value_end = text
                .get(value_start..)
                .and_then(|value| value.iter().position(|byte| *byte == b'\n'))
                .map_or(text.len(), |line_end| value_start + line_end);
            let known = |name: &str| constants.lookup(name, declaration.at).cloned();
            if let Some(value) = string_sum(text, value_start, value_end, &known) {
                constants.entries.push((name.clone(), declaration.at, end, value));
            }
        }
        for (name, at, body_at) in functions {
            let body = definition_body(text, masked, body_at);
            let helper = if HELPERS.iter().any(|(helper, _)| *helper == name) {
                classify(&String::from_utf8_lossy(body))
            } else if is_bulk_helper(body) {
                Helper::Map(Ends::Bulk)
            } else {
                Helper::Other
            };
            helpers.entries.push((name, at, end_of(at), helper));
        }
        Facts {
            constants,
            helpers,
            maps,
            imports,
        }
    }

    /// The literal map of the constant named at `at`, alone, as it is used in the find at `find`.
    fn map(&self, text: &[u8], at: usize, find: usize) -> Option<lex::ObjectLiteral> {
        let (name, after) = lex::ident_at(text, at)?;
        if !matches!(text.get(lex::skip_trivia(text, after)), Some(b')' | b',')) {
            return None;
        }
        lex::object_at(text, *self.maps.lookup(name, find)?)
    }

    /// The value of constant `name` where it is used at `at`: the file's own, else one taken from another file.
    fn constant<'e>(&self, name: &str, at: usize, imported: &dyn Fn(&str) -> Option<&'e Exports>) -> Option<String> {
        if let Some(value) = self.constants.lookup(name, at) {
            return Some(value.clone());
        }
        let (object, property) = match name.split_once('.') {
            Some((object, property)) => (object, Some(property)),
            None => (name, None),
        };
        match property {
            // `lib.F` of a file it names, or `E.KEY` of a name taken from one
            Some(property) => {
                if let Some(location) = self.imports.objects.get(object) {
                    return imported(location)?.constants.get(property).cloned();
                }
                let (location, exported) = self.imports.names.get(object)?;
                imported(location)?
                    .constants
                    .get(&format!("{exported}.{property}"))
                    .cloned()
            }
            None => {
                let (location, exported) = self.imports.names.get(object)?;
                imported(location)?.constants.get(exported).cloned()
            }
        }
    }
}

/// What a file exports to the files that take it: its file-level helpers and constants.
pub(super) fn exports(text: &[u8], masked: &[u8]) -> Exports {
    let facts = Facts::read(text, masked);
    let len = masked.len();
    Exports {
        helpers: facts
            .helpers
            .file_level(len)
            .map(|(name, helper)| (name.clone(), *helper))
            .collect(),
        constants: facts
            .constants
            .file_level(len)
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
    }
}

/// The location of `ec.resource.script("component://...")` at `at`, when the value there is that call.
fn script_location(text: &[u8], at: usize) -> Option<String> {
    let call = b"ec.resource.script(";
    if text.get(at..at + call.len()) != Some(call) {
        return None;
    }
    let (location, _) = lex::string_at(text, lex::skip_trivia(text, at + call.len()))?;
    location.starts_with("component://").then_some(location)
}

/// For each of `positions`, the index where the block holding it ends (the text's length at the file's level).
pub(super) fn block_ends(masked: &[u8], positions: &[usize]) -> BTreeMap<usize, usize> {
    let mut sorted: Vec<usize> = positions.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut open: Vec<usize> = Vec::new();
    let mut holder: BTreeMap<usize, Option<usize>> = BTreeMap::new();
    let mut closes: BTreeMap<usize, usize> = BTreeMap::new();
    let mut next = sorted.iter().peekable();
    for (at, byte) in masked.iter().enumerate() {
        while next.peek().is_some_and(|position| **position <= at) {
            if let Some(position) = next.next() {
                holder.insert(*position, open.last().copied());
            }
        }
        match byte {
            b'{' => open.push(at),
            b'}' => {
                if let Some(start) = open.pop() {
                    closes.insert(start, at);
                }
            }
            _ => {}
        }
    }
    holder
        .into_iter()
        .map(|(position, block)| {
            let end = block
                .and_then(|start| closes.get(&start).copied())
                .unwrap_or(masked.len());
            (position, end)
        })
        .collect()
}

/// What a declaration binds.
#[derive(Debug)]
pub(super) enum Pattern {
    Name(String),
    /// `{a, b: c}`: each local name, with the name it is taken by.
    Destructured(Vec<(String, String)>),
}

#[derive(Debug)]
pub(super) struct Declaration {
    pub(super) pattern: Pattern,
    /// The index of its keyword.
    pub(super) at: usize,
    /// The index of its value.
    pub(super) value: usize,
}

/// Each `const NAME =` and `const {a, b: c} =` (or `let`, `var`) of the text.
pub(super) fn declarations(masked: &[u8]) -> Vec<Declaration> {
    let mut found = Vec::new();
    for (keyword, at) in lex::identifiers(masked) {
        if !matches!(keyword, "const" | "let" | "var") {
            continue;
        }
        let from = at + keyword.len();
        if !masked.get(from).is_some_and(u8::is_ascii_whitespace) {
            continue;
        }
        let name_at = lex::skip_trivia(masked, from);
        let (pattern, after) = if masked.get(name_at) == Some(&b'{') {
            let Some(object) = lex::object_at(masked, name_at) else {
                continue;
            };
            let names = object
                .keys
                .iter()
                .map(|key| {
                    let local = key
                        .value
                        .and_then(|(start, _)| lex::ident_at(masked, start))
                        .map_or_else(|| key.name.clone(), |(local, _)| local.to_string());
                    (local, key.name.clone())
                })
                .collect();
            (Pattern::Destructured(names), object.end)
        } else {
            let Some((name, after)) = lex::ident_at(masked, name_at) else {
                continue;
            };
            (Pattern::Name(name.to_string()), after)
        };
        let equals = lex::skip_trivia(masked, after);
        if masked.get(equals) == Some(&b'=') && masked.get(equals + 1) != Some(&b'=') {
            found.push(Declaration {
                pattern,
                at,
                value: lex::skip_trivia(masked, equals + 1),
            });
        }
    }
    found
}

/// Each `function NAME(`: the name, the index of `function`, and of what follows the name.
fn function_names(masked: &[u8]) -> Vec<(String, usize, usize)> {
    let mut found = Vec::new();
    for (keyword, at) in lex::identifiers(masked) {
        if keyword != "function" {
            continue;
        }
        if let Some((name, after)) = lex::ident_at(masked, lex::skip_trivia(masked, at + keyword.len())) {
            found.push((name.to_string(), at, after));
        }
    }
    found
}

/// The text of a definition from `at`: an arrow function's parameters and body, or a function's.
fn definition_body<'a>(text: &'a [u8], masked: &[u8], at: usize) -> &'a [u8] {
    let mut end = at;
    // the parameters, then `=>` and an expression or a block, or a function's block
    while let Some(&byte) = masked.get(end) {
        match byte {
            b'(' | b'[' => end = lex::skip_group(masked, end),
            b'{' => return text.get(at..lex::skip_group(masked, end)).unwrap_or_default(),
            b'=' if masked.get(end + 1) == Some(&b'>') => {
                let body = lex::skip_trivia(masked, end + 2);
                if masked.get(body) == Some(&b'{') {
                    return text.get(at..lex::skip_group(masked, body)).unwrap_or_default();
                }
                let stop = statement_end(masked, body);
                return text.get(at..stop).unwrap_or_default();
            }
            b'\n' | b';' | b',' => return text.get(at..end).unwrap_or_default(),
            _ => end += 1,
        }
    }
    text.get(at..end).unwrap_or_default()
}

/// The end of an arrow function's expression body from `at`: a `,`, `;` or closing bracket at its depth, or a line end
/// that the next line does not continue.
pub(super) fn statement_end(masked: &[u8], mut at: usize) -> usize {
    while let Some(&byte) = masked.get(at) {
        match byte {
            b'(' | b'[' | b'{' => at = lex::skip_group(masked, at),
            b',' | b';' | b')' | b']' | b'}' => return at,
            b'\n' => {
                let next = lex::skip_trivia(masked, at);
                let continues = masked.get(next).is_some_and(|byte| b".?:|&+-*".contains(byte));
                if !continues {
                    return at;
                }
                at = next;
            }
            _ => at += 1,
        }
    }
    at
}

/// What a helper whose definition is `body` does with its map.
fn classify(body: &str) -> Helper {
    let finds = body.contains("ec.entity.find(")
        || body.contains(".condition(")
        || HELPERS.iter().any(|(name, _)| {
            body.match_indices(&format!("{name}(")).any(|(at, _)| {
                at > 0 && !body.as_bytes()[at - 1].is_ascii_alphanumeric() && body.as_bytes()[at - 1] != b'_'
            })
        });
    if !finds || body.contains("Object.entries(") || body.contains("Object.keys(") {
        return Helper::Other;
    }
    let one = !body.contains("[0]") && (body.contains(".one()") || body.contains("one("));
    Helper::Map(if one { Ends::One } else { Ends::Other })
}

/// Whether a function whose definition is `body`, its parameters first, is `(entity, map, ...)` and deletes or updates
/// by that map: `find(entity).condition(map)` or `find(entity, map)`, then a bulk method.
fn is_bulk_helper(body: &[u8]) -> bool {
    if body.first() != Some(&b'(') {
        return false;
    }
    let (parameters, end) = lex::arguments(body, 0);
    let name = |at: usize| {
        let (start, _) = *parameters.get(at)?;
        lex::ident_at(body, start).map(|(name, _)| name)
    };
    let (Some(entity), Some(map)) = (name(0), name(1)) else {
        return false;
    };
    let body: String = String::from_utf8_lossy(body.get(end..).unwrap_or_default())
        .chars()
        .filter(|char| !char.is_whitespace())
        .collect();
    let finds =
        body.contains(&format!("find({entity}).condition({map})")) || body.contains(&format!("find({entity},{map})"));
    finds && BULK_METHODS.iter().any(|method| body.contains(&format!(".{method}(")))
}
