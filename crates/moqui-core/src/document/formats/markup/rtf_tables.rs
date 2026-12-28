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

//! What an RTF file says ahead of its text: the styles, and the lists with their numbers. Also the grid of its tables, whose
//! rows each say where their cells end.

use std::collections::HashMap;
use std::rc::Rc;

use super::super::rtf::Item;
use super::super::Result;
use super::blocks::{Html, Look, LEVELS, MOST_BASES, PAGE_CELLS};
use super::docx_styles::{Level, Lists, Own, Shared, Style};

/// Read a word that says how text looks.
pub(super) fn read_look(look: &mut Look, word: &str, number: Option<i32>) {
    let of = match word {
        "b" => &mut look.bold,
        "i" => &mut look.italic,
        "strike" | "striked" => &mut look.strike,
        "v" => &mut look.hidden,
        _ => return,
    };
    *of = Some(number != Some(0));
}

/// The level of a heading, from 1; none for the text itself.
pub(super) fn heading(level: Option<i32>) -> Option<u8> {
    let level = u8::try_from(level?).ok()?;
    (level < 9).then_some(level + 1)
}

/// The styles by their numbers. Each is a group of its own in theirs.
#[derive(Default)]
pub(super) struct Styles {
    by_number: HashMap<i32, Style>,
    bases: HashMap<i32, i32>,
    depth: usize,
    open: Option<(i32, Style)>,
    name: String,
}

/// The longest name of a style that is looked at.
const STYLE_NAME: usize = 100;

impl Styles {
    /// What is in the group of the styles.
    pub fn item(&mut self, item: &Item<'_>) {
        match item {
            Item::Open => {
                self.depth += 1;
                if self.depth == 1 {
                    self.open = Some((0, Style::default()));
                    self.name.clear();
                }
            }
            Item::Close => {
                if self.depth == 1 {
                    self.end_style();
                }
                self.depth = self.depth.saturating_sub(1);
            }
            Item::Word(word, number) if self.depth == 1 => {
                let Some((id, style)) = self.open.as_mut() else { return };
                match (*word, *number) {
                    ("s" | "cs" | "ds" | "ts", Some(number)) => *id = number,
                    ("sbasedon", Some(number)) => {
                        self.bases.insert(*id, number);
                    }
                    ("outlinelevel", number) => style.outline = Some(heading(number)),
                    (word, number) => read_look(&mut style.look, word, number),
                }
            }
            Item::Text(text) if self.depth == 1 && self.name.len() < STYLE_NAME => {
                self.name.extend(text.chars().take(STYLE_NAME));
            }
            _ => {}
        }
    }

    fn end_style(&mut self) {
        if let Some((id, mut style)) = self.open.take() {
            // other names of it may follow the first
            let name = self.name.split([';', ',']).next().unwrap_or_default();
            style.named(name.trim());
            self.by_number.insert(id, style);
        }
    }

    /// The styles are read: each has what those it is based on say.
    pub fn end(&mut self) {
        let whole: Vec<_> = self.by_number.keys().map(|id| (*id, self.with_bases(*id))).collect();
        self.by_number = whole.into_iter().collect();
    }

    fn with_bases(&self, id: i32) -> Style {
        let mut whole = self.by_number.get(&id).cloned().unwrap_or_default();
        let mut at = id;
        for _ in 0..MOST_BASES {
            let base = self.bases.get(&at).filter(|base| **base != at);
            let Some((id, base)) = base.and_then(|id| self.by_number.get_key_value(id)) else {
                break;
            };
            whole.based_on(base);
            at = *id;
        }
        whole
    }

    pub fn get(&self, id: i32) -> Option<&Style> {
        self.by_number.get(&id)
    }
}

/// The lists of a file while they are read: those that share their numbers, and which each paragraph names.
#[derive(Default)]
pub(super) struct ListTables {
    lists: Lists,
    /// What each group that is open is.
    groups: Vec<Group>,
    shared: Shared,
    shared_id: String,
    own: Own,
    own_id: String,
    level: Level,
    sign: String,
    /// How many levels a list, or what is its own of one, has so far.
    levels: usize,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Group {
    #[default]
    Other,
    List,
    Override,
    OverrideLevel,
    Level,
    Sign,
}

impl ListTables {
    pub fn item(&mut self, item: &Item<'_>) {
        match item {
            Item::Open => self.groups.push(Group::Other),
            Item::Close => {
                let ended = self.groups.pop().unwrap_or_default();
                self.end_group(ended);
            }
            Item::Word(word, number) => self.word(word, *number),
            Item::Text(text) if self.groups.last() == Some(&Group::Sign) && self.sign.len() < STYLE_NAME => {
                self.sign.extend(text.chars().take(STYLE_NAME));
            }
            _ => {}
        }
    }

    fn is_in(&self, group: Group) -> bool {
        self.groups.contains(&group)
    }

    fn word(&mut self, word: &str, number: Option<i32>) {
        let group = match word {
            "list" => {
                (self.shared, self.shared_id, self.levels) = (Shared::default(), String::new(), 0);
                Group::List
            }
            "listoverride" => {
                (self.own, self.own_id, self.levels) = (Own::default(), String::new(), 0);
                Group::Override
            }
            "lfolevel" => {
                self.level = Level::default();
                Group::OverrideLevel
            }
            "listlevel" => {
                self.level = Level::default();
                Group::Level
            }
            "leveltext" => {
                self.sign.clear();
                Group::Sign
            }
            _ => return self.property(word, number),
        };
        if let Some(open) = self.groups.last_mut() {
            *open = group;
        }
    }

    fn property(&mut self, word: &str, number: Option<i32>) {
        let Some(number) = number else { return };
        let number_of = |number: i32| u32::try_from(number).unwrap_or(1);
        match word {
            "listid" if self.is_in(Group::List) => self.shared_id = number.to_string(),
            "listid" => self.own.shared = number.to_string(),
            "ls" => self.own_id = number.to_string(),
            "levelnfc" | "levelnfcn" => {
                self.level.format = match number {
                    0 => "decimal",
                    23 => "bullet",
                    255 => "none",
                    _ => "other",
                }
                .to_string();
            }
            "levelstartat" => {
                self.level.start = number_of(number);
                if self.is_in(Group::OverrideLevel) && !self.is_in(Group::Level) {
                    self.own.starts.insert(self.levels.min(LEVELS - 1), self.level.start);
                }
            }
            _ => {}
        }
    }

    fn end_group(&mut self, ended: Group) {
        match ended {
            Group::Sign => {
                // its length, then its signs, where one below 9 stands for the number of that level
                let mut text = String::new();
                for sign in self.sign.trim_end_matches(';').chars().skip(1) {
                    match u32::from(sign) {
                        level @ 0..=8 => text.push_str(&format!("%{}", level + 1)),
                        _ => text.push(sign),
                    }
                }
                self.level.text = text;
            }
            Group::Level => {
                let level = std::mem::take(&mut self.level);
                if self.levels < LEVELS {
                    if self.is_in(Group::Override) {
                        self.own.levels.insert(self.levels, level);
                    } else {
                        self.shared.levels.insert(self.levels, level);
                        self.levels += 1;
                    }
                }
            }
            Group::OverrideLevel => self.levels += 1,
            Group::List => {
                let (id, shared) = (std::mem::take(&mut self.shared_id), std::mem::take(&mut self.shared));
                self.lists.shared.insert(id, shared);
            }
            Group::Override => {
                let (id, own) = (std::mem::take(&mut self.own_id), std::mem::take(&mut self.own));
                self.lists.own.insert(id, own);
            }
            Group::Other => {}
        }
    }

    pub fn lists(&mut self) -> &mut Lists {
        &mut self.lists
    }
}

/// Places of a row nearer to each other than this, in twentieths of a point, are one: rows of one table differ by as much.
const NEAR: i32 = 30;
/// The most cells of a row that say where they end; a program has far fewer.
const MOST_ENDS: usize = 256;

/// Where the cells of a row are.
#[derive(Clone, Default)]
pub(super) struct Ends {
    left: i32,
    ends: Vec<i32>,
}

/// The cells of the rows that come next, as a file says them before or after the cells.
#[derive(Default)]
pub(super) struct RowEnds {
    ends: Rc<Ends>,
    /// Whether a row has them, so that what is said next is of another one.
    is_used: bool,
}

impl RowEnds {
    pub fn read(&mut self, word: &str, number: Option<i32>) {
        if word == "trowd" || (self.is_used && word == "cellx") {
            self.ends = Rc::default();
            self.is_used = false;
        }
        let Some(number) = number else { return };
        let ends = Rc::make_mut(&mut self.ends);
        match word {
            "trleft" => ends.left = number,
            "cellx" if ends.ends.len() < MOST_ENDS => ends.ends.push(number),
            _ => {}
        }
    }

    fn of_row(&mut self) -> Rc<Ends> {
        self.is_used = true;
        Rc::clone(&self.ends)
    }
}

/// A table that is open.
pub(super) struct Table {
    rows: Vec<(Rc<Ends>, Vec<Html>)>,
    /// The cells of the row that is open which have ended.
    cells: Vec<Html>,
    pub cell: Html,
}

impl Default for Table {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            cells: Vec::new(),
            cell: Html::of_cell(),
        }
    }
}

impl Table {
    /// `count` is how many cells the file had so far.
    pub fn end_cell(&mut self, count: &mut usize) -> Result {
        *count += 1;
        if *count > PAGE_CELLS {
            return Err("limit");
        }
        self.cells.push(std::mem::replace(&mut self.cell, Html::of_cell()));
        Ok(())
    }

    pub fn end_row(&mut self, ends: &mut RowEnds, count: &mut usize) -> Result {
        if !self.cell.is_empty() {
            self.end_cell(count)?;
        }
        if !self.cells.is_empty() {
            self.rows.push((ends.of_row(), std::mem::take(&mut self.cells)));
        }
        Ok(())
    }

    /// Write the table, each cell over the columns of the others that it reaches over.
    pub fn write(mut self, html: &mut Html, ends: &mut RowEnds, count: &mut usize) -> Result {
        if self.rows.is_empty() && self.cells.is_empty() {
            // paragraphs that say they are in a table, of which there is none
            return html.append(self.cell);
        }
        self.end_row(ends, count)?;
        let mut places = Vec::new();
        let mut before: Option<&Rc<Ends>> = None;
        for (ends, _) in &self.rows {
            if !before.is_some_and(|before| Rc::ptr_eq(before, ends)) {
                places.push(ends.left);
                places.extend_from_slice(&ends.ends);
            }
            before = Some(ends);
        }
        places.sort_unstable();
        let mut columns: Vec<i32> = Vec::new();
        for place in places {
            if columns.last().is_none_or(|last| place.saturating_sub(*last) > NEAR) {
                columns.push(place);
            }
        }
        let column_at = |place: i32| columns.partition_point(|start| *start <= place).saturating_sub(1);
        html.begin_table();
        for (ends, cells) in self.rows {
            html.begin_row();
            let mut column = column_at(ends.left);
            if column > 0 {
                html.begin_cell(column, 1)?;
                html.end_cell();
            }
            for (index, cell) in cells.into_iter().enumerate() {
                let end = ends
                    .ends
                    .get(index)
                    .map_or(column + 1, |end| column_at(*end))
                    .max(column + 1);
                html.begin_cell(end - column, 1)?;
                html.append(cell)?;
                html.end_cell();
                column = end;
            }
            html.end_row();
        }
        html.end_table();
        Ok(())
    }
}
