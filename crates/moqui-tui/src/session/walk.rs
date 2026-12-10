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

//! Next and previous record over the list a record was opened from, on `[` and `]` (plans/archive/MR-Upgrade-Framework.md F5;
//! docs/ui/TUI.md, Keys). A row opened from a list (Enter, Right, a click) keeps the open links of the list's page: each
//! row's [`row_link_target`] to the same screen as the row opened, in the list's order, with the page's place in the
//! whole list. While the screen shown is one of them (its path, or a subscreen of it, with the link's parameters), the
//! title line says where (`3 of 212`) and `[` and `]` open the one before and after it, on the same subscreen. Past the
//! page's first or last row the list's page before or after is asked for (the list screen at that `pageIndex`, as a
//! model) and the walk goes on over it, the list's url its page's (round 2). When it keeps fewer links than the page has
//! rows (a column whose rows open different screens), `n of m` counts the links kept, not the list, and no other page is
//! asked for. A screen that is neither in the walk nor its list as it was (another screen, or the list found, sorted or
//! paged again) drops it.

use crate::link::row_link_target;
use crate::model::{ListRow, Paging};
use crate::nav::Location;

use super::Session;

/// The parameters a list's url takes as it is used, which do not change its rows (the browser writes them with
/// `replaceState`): the peeked row and the tree's level. They never make a walk stale.
const CLIENT_STATE: [&str; 2] = ["peekId", "treeLevel"];

/// The open links of the list a record was opened from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordWalk {
    /// The list screen the rows were opened from, with its parameters.
    pub list: Location,
    /// Each row's open link, as the server wrote it, in the list's order.
    pub links: Vec<String>,
    /// The row opened, or stepped to since.
    pub at: usize,
    /// The rows of the list before the page's first.
    pub offset: usize,
    /// The rows of the whole list.
    pub total: usize,
    /// The page's index and size, when every row of it is kept (then the pages before and after are asked for at its
    /// ends); a size of 0 for a walk of fewer links than rows.
    pub page: usize,
    pub size: usize,
}

/// A `[` or `]` past the page's end, while the list's page before or after is asked for: the step, the link it steps
/// from, and the screen's path (its subscreen of the record).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WalkTurn {
    pub delta: isize,
    pub from: String,
    pub here: String,
    /// The walk's list when the page was asked for: an answer for another walk (one kept since) is not applied.
    pub list: Location,
}

impl RecordWalk {
    /// The walk of a list's page whose row `at` is opened, on the list screen at `list`. None when that row has no link
    /// to another screen, or fewer than two rows' links are kept.
    pub fn of_page(rows: &[ListRow], at: usize, list: &Location, paging: &Paging) -> Option<Self> {
        let here = list.path.as_str();
        let (_, opened) = row_link_target(rows.get(at)?, here)?;
        let target = path_of(opened);
        if crate::link::same_screen(opened, here) {
            return None;
        }
        let mut links = Vec::new();
        let mut place = None;
        for (index, row) in rows.iter().enumerate() {
            let Some((_, url)) = row_link_target(row, here) else {
                continue;
            };
            if path_of(url) != target {
                continue;
            }
            if index == at {
                place = Some(links.len());
            }
            links.push(url.to_string());
        }
        let at = place?;
        if links.len() < 2 {
            return None;
        }
        // every row of the page kept: its place in the whole list; else in the links kept
        Some(Self::over(rows, list, paging, links, at))
    }

    /// The walk of a page of the list, of the rows' links in `links`, at `at`.
    fn over(rows: &[ListRow], list: &Location, paging: &Paging, links: Vec<String>, at: usize) -> Self {
        // every row of the page kept: its place in the whole list; else in the links kept
        let rows = rows.iter().filter(|row| !row.total).count();
        let (offset, total, page, size) = if links.len() < rows {
            (0, links.len(), 0, 0)
        } else {
            let size = usize::try_from(paging.size).unwrap_or(0);
            let page = usize::try_from(paging.index).unwrap_or(0);
            let offset = page.saturating_mul(size);
            (
                offset,
                usize::try_from(paging.count).unwrap_or(0).max(offset + links.len()),
                page,
                size,
            )
        };
        Self {
            list: list.clone(),
            links,
            at,
            offset,
            total,
            page,
            size,
        }
    }

    /// The walk of another page of the list (the page before for a negative `delta`), its rows' open links to the
    /// screen at `target`, at its last or first. None when no row of it opens that screen.
    pub fn of_other_page(
        rows: &[ListRow],
        list: &Location,
        paging: &Paging,
        target: &str,
        delta: isize,
    ) -> Option<Self> {
        let here = list.path.as_str();
        let links: Vec<String> = rows
            .iter()
            .filter_map(|row| row_link_target(row, here).map(|(_, url)| url.to_string()))
            .filter(|url| trimmed(url) == trimmed(target))
            .collect();
        if links.is_empty() {
            return None;
        }
        let at = if delta < 0 { links.len() - 1 } else { 0 };
        Some(Self::over(rows, list, paging, links, at))
    }

    /// The list at the page `delta` from this one, when there is one to ask for: the walk keeps every row of its page
    /// and the whole list goes on past it.
    pub fn other_page(&self, delta: isize) -> Option<Location> {
        if self.size == 0 || self.whole_list_ends(delta) {
            return None;
        }
        let page = self.page.checked_add_signed(delta.signum())?;
        let mut list = self.list.clone();
        list.parameters.insert("pageIndex".to_string(), page.to_string());
        Some(list)
    }

    /// Whether the walk no longer holds at `location`: neither in it nor its list as it was, the list's client-state
    /// parameters ([`CLIENT_STATE`]) aside.
    pub fn stale(&self, location: &Location) -> bool {
        let finds = |location: &Location| {
            location
                .parameters
                .iter()
                .filter(|(name, _)| !CLIENT_STATE.contains(&name.as_str()))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        self.place(location).is_none()
            && (trimmed(&location.path) != trimmed(&self.list.path) || finds(location) != finds(&self.list))
    }

    /// Where the screen at `location` is: the index of its link, the one the walk is at first.
    pub fn place(&self, location: &Location) -> Option<usize> {
        let matches = |url: &String| {
            let link = Location::of_url(url);
            let path = trimmed(&link.path);
            let here = trimmed(&location.path);
            (here == path || here.starts_with(&format!("{path}/")))
                && link
                    .parameters
                    .iter()
                    .all(|(name, value)| location.parameters.get(name) == Some(value))
        };
        if self.links.get(self.at).is_some_and(matches) {
            return Some(self.at);
        }
        self.links.iter().position(matches)
    }

    /// The url of the record `delta` from the one at `index`, on the subscreen of it `here` is on; None past the ends.
    pub fn target(&self, index: usize, delta: isize, here: &str) -> Option<String> {
        let next = index.checked_add_signed(delta)?;
        let to = self.links.get(next)?;
        let from = trimmed(path_of(self.links.get(index)?));
        let here = trimmed(here);
        let rest = here
            .strip_prefix(from)
            .filter(|rest| rest.starts_with('/'))
            .unwrap_or("");
        let (path, query) = to.split_once('?').unwrap_or((to, ""));
        let path = trimmed(path);
        Some(if query.is_empty() {
            format!("{path}{rest}")
        } else {
            format!("{path}{rest}?{query}")
        })
    }

    /// `3 of 212`: the record's place in the whole list.
    pub fn text(&self, index: usize) -> String {
        format!("{} of {}", self.offset + index + 1, self.total)
    }

    /// Whether `delta` past the walk's ends is past the whole list's, not only the page's.
    fn whole_list_ends(&self, delta: isize) -> bool {
        if delta < 0 {
            self.offset == 0
        } else {
            self.offset + self.links.len() >= self.total
        }
    }
}

fn path_of(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

fn trimmed(path: &str) -> &str {
    let path = path_of(path);
    if path.len() > 1 {
        path.trim_end_matches('/')
    } else {
        path
    }
}

impl Session {
    /// Keep the walk of a list whose row `at` opens (before the row's link is followed).
    pub(super) fn keep_walk(&mut self, list: &str, at: usize) {
        let here = self.nav.location();
        let Some(form_list) = self.list(list) else {
            return;
        };
        if let Some(walk) = RecordWalk::of_page(&form_list.rows, at, &here, &form_list.paging) {
            self.walk = Some(walk);
            self.walk_turn = None;
        }
    }

    /// A screen came: a walk it is neither in nor the list of is dropped.
    pub(super) fn check_walk(&mut self) {
        let here = self.nav.location();
        if self.walk.as_ref().is_some_and(|walk| walk.stale(&here)) {
            self.walk = None;
            self.walk_turn = None;
        }
    }

    /// Where the screen shown is in the list it was opened from: its index and `3 of 212`; None when it was not opened
    /// from a list.
    pub fn walk_place(&self) -> Option<(usize, String)> {
        let walk = self.walk.as_ref()?;
        let at = walk.place(&self.nav.location())?;
        Some((at, walk.text(at)))
    }

    /// `[` and `]`: the record before or after this one in the list it was opened from, on the same subscreen. Past the
    /// page the list showed, or on a screen not opened from a list, a message.
    pub(super) fn step_record(&mut self, delta: isize) {
        let here = self.nav.location();
        let Some((walk, at)) = self
            .walk
            .as_ref()
            .and_then(|walk| walk.place(&here).map(|at| (walk, at)))
        else {
            self.set_message(
                "[ and ] step through the list a record was opened from.".to_string(),
                false,
            );
            return;
        };
        let Some(url) = walk.target(at, delta, &here.path) else {
            // past the page: the list's page before or after, asked for as a model, goes on (walk_page_reply)
            if let Some(list) = walk.other_page(delta) {
                self.walk_turn = Some(WalkTurn {
                    delta,
                    from: walk.links.get(at).cloned().unwrap_or_default(),
                    here: here.path.clone(),
                    list: walk.list.clone(),
                });
                self.lanes.push(
                    crate::state::Purpose::WalkPage,
                    crate::link::LinkCall::Level {
                        path: list.path.clone(),
                        parameters: list.parameters.clone(),
                    },
                );
                return;
            }
            let text = match (delta < 0, walk.whole_list_ends(delta)) {
                (true, true) => "This is the list's first record.",
                (false, true) => "This is the list's last record.",
                (true, false) => "This is the first record of the list's page; the page before is on the list.",
                (false, false) => "This is the last record of the list's page; the next page is on the list.",
            };
            self.set_message(text.to_string(), false);
            return;
        };
        if let Some(walk) = self.walk.as_mut() {
            walk.at = at.saturating_add_signed(delta);
        }
        self.follow_url(&url);
    }

    /// The list's page before or after came: the walk goes on over it, at its last or first record, on the subscreen
    /// shown. A page that does not come, or that opens no such record, leaves the walk and says so.
    pub(super) fn walk_page_reply(&mut self, result: Result<crate::model::ScreenModel, crate::link::LinkError>) {
        let Some(turn) = self.walk_turn.take() else {
            return;
        };
        // the walk the page was asked for, still: another one kept since (a row opened from another list) is left as it is
        let Some(walk) = self.walk.as_ref().filter(|walk| walk.list == turn.list) else {
            return;
        };
        let target = path_of(&turn.from).to_string();
        let found = result.ok().and_then(|model| {
            let mut lists = Vec::new();
            crate::model::walk(&model.c, &mut |node| {
                if let crate::model::Node::FormList { list } = node {
                    lists.push(list.clone());
                }
            });
            let page = walk.page.saturating_add_signed(turn.delta.signum());
            let mut list = walk.list.clone();
            list.parameters.insert("pageIndex".to_string(), page.to_string());
            // the page asked for: one the server answers as another (past the last) is not the walk's
            lists
                .iter()
                .filter(|form| usize::try_from(form.paging.index).ok() == Some(page))
                .find_map(|form| RecordWalk::of_other_page(&form.rows, &list, &form.paging, &target, turn.delta))
        });
        let Some(next) = found else {
            let which = if turn.delta < 0 { "page before" } else { "next page" };
            self.set_message(
                format!("The list's {which} could not be read; it is on the list."),
                true,
            );
            return;
        };
        let from = trimmed(&target).to_string();
        let here = trimmed(&turn.here);
        let rest = here
            .strip_prefix(from.as_str())
            .filter(|rest| rest.starts_with('/'))
            .unwrap_or("")
            .to_string();
        let to = next.links[next.at].clone();
        let (path, query) = to.split_once('?').unwrap_or((to.as_str(), ""));
        let url = if query.is_empty() {
            format!("{}{rest}", trimmed(path))
        } else {
            format!("{}{rest}?{query}", trimmed(path))
        };
        self.walk = Some(next);
        self.follow_url(&url);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parameters(url: &str) -> std::collections::BTreeMap<String, String> {
        Location::of_url(url).parameters
    }

    fn walk() -> RecordWalk {
        RecordWalk {
            list: Location::of_url("/apps/app/Orders?statusId=Open"),
            links: vec![
                "/apps/app/Order?orderId=O1".to_string(),
                "/apps/app/Order?orderId=O2".to_string(),
                "/apps/app/Order?orderId=O3".to_string(),
            ],
            at: 1,
            offset: 20,
            total: 212,
            page: 0,
            size: 0,
        }
    }

    #[test]
    fn a_subscreen_of_a_record_is_the_record_and_its_neighbour_opens_on_the_same_subscreen() {
        let walk = walk();
        let on_items = Location {
            path: "/apps/app/Order/Items".to_string(),
            parameters: parameters("?orderId=O2&tab=x"),
        };
        assert_eq!(walk.place(&on_items), Some(1));
        assert_eq!(walk.text(1), "22 of 212");
        assert_eq!(
            walk.target(1, 1, &on_items.path).as_deref(),
            Some("/apps/app/Order/Items?orderId=O3")
        );
        assert_eq!(
            walk.target(1, -1, "/apps/app/Order").as_deref(),
            Some("/apps/app/Order?orderId=O1")
        );
        assert_eq!(walk.target(2, 1, "/apps/app/Order"), None);
        assert_eq!(walk.target(0, -1, "/apps/app/Order"), None);
        // another record, or a screen whose path only starts the same, is not in it
        let other = Location {
            path: "/apps/app/Order".to_string(),
            parameters: parameters("?orderId=O9"),
        };
        assert_eq!(walk.place(&other), None);
        let lookalike = Location {
            path: "/apps/app/OrderItems".to_string(),
            parameters: parameters("?orderId=O2"),
        };
        assert_eq!(walk.place(&lookalike), None);
        assert!(!walk.whole_list_ends(-1) && !walk.whole_list_ends(1));
        // the list as it was, or a record of it, keeps the walk; another screen, or the list found again, drops it
        assert!(!walk.stale(&Location::of_url("/apps/app/Orders?statusId=Open")));
        assert!(!walk.stale(&on_items));
        assert!(walk.stale(&Location::of_url("/apps/app/Orders?statusId=Held")));
        // a peeked row or a tree's level in the list's url is not another find
        assert!(!walk.stale(&Location::of_url(
            "/apps/app/Orders?statusId=Open&peekId=O2&treeLevel=2"
        )));
        assert!(walk.stale(&other));
    }

    fn rows(json: &str) -> Vec<ListRow> {
        serde_json::from_str(json).unwrap()
    }

    /// Rows that open different screens keep only the opened one's, counted among themselves; one kept is no walk.
    #[test]
    fn a_page_whose_rows_open_other_screens_counts_the_links_kept() {
        let link = |id: &str, url: &str| {
            format!(r#"{{"cells": [{{"t": "link", "id": "{id}", "text": "{id}", "url": "{url}"}}]}}"#)
        };
        let page = rows(&format!(
            "[{}, {}, {}, {}]",
            link("a", "/apps/app/Order?orderId=O1"),
            link("b", "/apps/app/Invoice?invoiceId=I1"),
            link("c", "/apps/app/Order?orderId=O2"),
            r#"{"cells": ["9.00"], "total": true}"#
        ));
        let list = Location::of_url("/apps/app/Docs");
        let paging = Paging {
            index: 3,
            size: 3,
            count: 212,
            ..Paging::default()
        };
        let orders = RecordWalk::of_page(&page, 2, &list, &paging).unwrap();
        assert_eq!((orders.at, orders.offset, orders.total), (1, 0, 2));
        assert_eq!(orders.text(1), "2 of 2");
        assert_eq!(RecordWalk::of_page(&page, 1, &list, &paging), None);
        // every row kept: its place in the whole list
        let all = rows(&format!(
            "[{}, {}]",
            link("a", "/apps/app/Order?orderId=O1"),
            link("c", "/apps/app/Order?orderId=O2")
        ));
        let paging = Paging {
            index: 3,
            size: 2,
            count: 212,
            ..Paging::default()
        };
        assert_eq!(
            RecordWalk::of_page(&all, 1, &list, &paging)
                .map(|walk| walk.text(walk.at))
                .as_deref(),
            Some("8 of 212")
        );
    }

    /// Round 2: a walk that keeps every row of its page asks for the page after at its last record and the page before
    /// at its first, not past the whole list's ends, and a partial walk asks for none; the other page's walk is its
    /// rows' links to the same screen, at its first (after) or last (before), counted in the whole list.
    #[test]
    fn a_whole_page_walk_goes_on_to_the_page_before_or_after() {
        let link = |id: &str, url: &str| {
            format!(r#"{{"cells": [{{"t": "link", "id": "{id}", "text": "{id}", "url": "{url}"}}]}}"#)
        };
        let list = Location::of_url("/apps/app/Orders?statusId=Open");
        let page = rows(&format!(
            "[{}, {}]",
            link("a", "/apps/app/Order?orderId=O3"),
            link("b", "/apps/app/Order?orderId=O4")
        ));
        let paging = |index: u32| Paging {
            index,
            size: 2,
            count: 5,
            ..Paging::default()
        };
        let walk = RecordWalk::of_page(&page, 1, &list, &paging(1)).unwrap();
        assert_eq!((walk.page, walk.size, walk.offset, walk.total), (1, 2, 2, 5));
        let after = walk.other_page(1).unwrap();
        assert_eq!(after.path, "/apps/app/Orders");
        assert_eq!(
            (
                after.parameters.get("pageIndex").map(String::as_str),
                after.parameters.get("statusId").map(String::as_str)
            ),
            (Some("2"), Some("Open"))
        );
        assert_eq!(
            walk.other_page(-1)
                .unwrap()
                .parameters
                .get("pageIndex")
                .map(String::as_str),
            Some("0")
        );
        // the last page: none after it
        let last = rows(&format!("[{}]", link("e", "/apps/app/Order?orderId=O5")));
        let next = RecordWalk::of_other_page(&last, &after, &paging(2), "/apps/app/Order?orderId=O4", 1).unwrap();
        assert_eq!(
            (next.at, next.offset, next.total, next.text(0).as_str()),
            (0, 4, 5, "5 of 5")
        );
        assert_eq!(next.links, ["/apps/app/Order?orderId=O5"]);
        assert_eq!(next.other_page(1), None);
        // the page before, at its last record
        let first = rows(&format!(
            "[{}, {}]",
            link("x", "/apps/app/Order?orderId=O1"),
            link("y", "/apps/app/Order?orderId=O2")
        ));
        let before = RecordWalk::of_other_page(&first, &list, &paging(0), "/apps/app/Order", -1).unwrap();
        assert_eq!((before.at, before.text(before.at).as_str()), (1, "2 of 5"));
        assert_eq!(before.other_page(-1), None);
        // a walk of fewer links than rows asks for no other page
        let mixed = rows(&format!(
            "[{}, {}, {}]",
            link("a", "/apps/app/Order?orderId=O3"),
            link("b", "/apps/app/Invoice?invoiceId=I1"),
            link("c", "/apps/app/Order?orderId=O4")
        ));
        let partial = RecordWalk::of_page(&mixed, 0, &list, &paging(1)).unwrap();
        assert_eq!(partial.size, 0);
        assert_eq!(partial.other_page(1), None);
    }

    /// A page that comes for a walk no longer current (another list's row opened since) is not applied, and one that does
    /// not come says which page it was, the one before for `[`.
    #[test]
    fn a_page_reply_for_another_walk_is_left_and_a_failure_names_its_page() {
        let model = crate::model::ScreenModel::from_json(
            r#"{ "v": 1, "screen": { "path": "/apps/app/Order", "title": "Order" }, "c": [] }"#,
        )
        .unwrap();
        let mut session = Session::new(model);
        let current = walk();
        session.walk = Some(current.clone());
        // a reply asked for another walk's list
        session.walk_turn = Some(WalkTurn {
            delta: 1,
            from: "/apps/app/Order?orderId=O3".to_string(),
            here: "/apps/app/Order".to_string(),
            list: Location::of_url("/apps/app/Orders?statusId=Held"),
        });
        let page = crate::model::ScreenModel::from_json(
            r#"{ "v": 1, "screen": { "path": "/apps/app/Orders" }, "c": [ { "t": "formList", "id": "L", "name": "L",
              "columns": [{ "title": "Order" }], "paging": { "index": 1, "size": 3, "count": 212 },
              "rows": [ { "cells": [{ "t": "link", "id": "o9", "text": "O9", "url": "/apps/app/Order?orderId=O9" }] } ] } ] }"#,
        )
        .unwrap();
        session.walk_page_reply(Ok(page));
        assert_eq!(session.walk, Some(current.clone()));
        assert!(session.walk_turn.is_none());
        // the page before, not read
        session.walk_turn = Some(WalkTurn {
            delta: -1,
            from: "/apps/app/Order?orderId=O1".to_string(),
            here: "/apps/app/Order".to_string(),
            list: current.list.clone(),
        });
        session.walk_page_reply(Err(crate::link::LinkError::Missing("/apps/app/Orders".to_string())));
        assert!(
            session.message().contains("page before could not be read"),
            "{}",
            session.message()
        );
        assert_eq!(session.walk, Some(current));
    }
}
