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

//! What the style sheets of a book take in of each other by `@import`, read once with its package.
//!
//! A sheet may be named again wherever another takes it in, so a few small ones that name each other can be very much once each is
//! in its place. So the imports of a book are kept as a graph without circles, in which no sheet has more in it than
//! [`MOST_SHEETS`] and [`MOST_BYTES`] allow, each counted as often as it is in there. An import that is over is not in the sheet that
//! is given, nor is one that a sheet has twice.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::bounds::Size;

/// The sheets that a page or a sheet may have in it, and the bytes of all of them, which is as much as the reader takes.
const MOST_SHEETS: usize = 64;
const MOST_BYTES: u64 = 4 << 20;

/// A sheet as it was cleaned: its bytes, and the paths of those it takes in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Sheet {
    pub(super) bytes: u64,
    /// Its rules, and whether it makes tables ([`super::bounds::Styles`]).
    pub(super) rules: u64,
    pub(super) tables: bool,
    pub(super) imports: Vec<String>,
}

impl Sheet {
    /// One that was not looked at: a rule for each few of its bytes.
    pub(super) fn of_size(bytes: u64) -> Self {
        Self {
            bytes,
            rules: bytes / 40,
            tables: false,
            imports: Vec::new(),
        }
    }
}

/// How much is in a sheet, or in a few, with those that they take in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Weight {
    sheets: usize,
    bytes: u64,
    rules: u64,
    tables: bool,
}

impl Weight {
    /// With `other` too, unless that is too much.
    fn with(self, other: Self) -> Option<Self> {
        let sum = Self {
            sheets: self.sheets.saturating_add(other.sheets),
            bytes: self.bytes.saturating_add(other.bytes),
            rules: self.rules.saturating_add(other.rules),
            tables: self.tables || other.tables,
        };
        (sum.sheets <= MOST_SHEETS && sum.bytes <= MOST_BYTES).then_some(sum)
    }
}

/// The sheets of a book by their paths, each with the imports that it keeps. One that is not here takes in none.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Sheets(BTreeMap<String, (Weight, Vec<String>)>);

impl Sheets {
    /// The most sheets of a book whose imports are looked at.
    pub(super) const MOST: usize = 200;

    pub(super) fn of(sheets: &BTreeMap<String, Sheet>) -> Self {
        let mut kept = Self::default();
        for path in sheets.keys() {
            kept.weigh(path, sheets, &mut Vec::new());
        }
        kept
    }

    /// The weight of the sheet at `path`, whose imports are settled first; none for one that `within` it is. It goes as deep as
    /// there are sheets with imports, of which there are [`Self::MOST`].
    fn weigh<'a>(
        &mut self,
        path: &'a str,
        sheets: &'a BTreeMap<String, Sheet>,
        within: &mut Vec<&'a str>,
    ) -> Option<Weight> {
        if let Some((weight, _)) = self.0.get(path) {
            return Some(*weight);
        }
        if within.contains(&path) {
            return None;
        }
        let sheet = sheets.get(path)?;
        let mut weight = Weight {
            sheets: 1,
            bytes: sheet.bytes,
            rules: sheet.rules,
            tables: sheet.tables,
        };
        let mut imports = Vec::new();
        within.push(path);
        for import in &sheet.imports {
            let sum = self
                .weigh(import, sheets, within)
                .and_then(|import| weight.with(import));
            if let Some(sum) = sum {
                weight = sum;
                imports.push(import.clone());
            }
        }
        within.pop();
        self.0.insert(path.to_string(), (weight, imports));
        Some(weight)
    }

    /// The sheets that the one at `path` takes in.
    pub(super) fn imports(&self, path: &str) -> &[String] {
        self.0.get(path).map_or(&[], |(_, imports)| imports)
    }

    /// Those of `named`, the sheets of one page in their order, that are too much for it, and what `page` comes to with the others.
    pub(super) fn over(&self, named: &[String], page: Size) -> (Vec<String>, Size) {
        let mut all = Weight::default();
        let mut over = Vec::new();
        for path in named {
            let weight = self.0.get(path).map(|(weight, _)| *weight);
            match all.with(weight.unwrap_or_default()) {
                Some(sum) => all = sum,
                None => over.push(path.clone()),
            }
        }
        let page = Size {
            rules: page.rules.saturating_add(all.rules),
            tables: page.tables || all.tables,
            ..page
        };
        (over, page)
    }
}
