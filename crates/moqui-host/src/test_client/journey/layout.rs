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

//! A journey's layout (`<name>.layout.txt`): for each step at each viewport, the box of each landmark region in the
//! page and of each control and field relative to its region, so a header that grows does not move every field below
//! it. The checks that need no recorded value ([`always_failures`]) fail at any time; a change from the recorded
//! layout is graded ([`grade`]).

use std::collections::BTreeMap;

use moqui_devkit::surface::grade::Grade;

/// How far an element may move or resize and stay the same: 8 px, or 5 % of its region.
const SAME_PX: f64 = 8.0;
const SAME_SHARE: f64 = 0.05;

/// How much a region may change size and stay the same.
const REGION_SHARE: f64 = 0.10;

/// How far two controls may overlap.
const OVERLAP_PX: f64 = 2.0;

/// The smallest button or link a phone may have.
const TAP_PX: f64 = 24.0;

/// The largest cumulative layout shift from the action to settle.
const MAX_SHIFT: f64 = 0.05;

/// A box, in CSS pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn text(&self) -> String {
        format!(
            "x={} y={} w={} h={}",
            self.x.round(),
            self.y.round(),
            self.w.round(),
            self.h.round()
        )
    }
}

/// One element of a step's layout: its key (role and name, `#2` for the second of the same), its region, and its box
/// relative to the region.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Element {
    pub key: String,
    pub region: String,
    pub rect: Rect,
}

/// The layout of one step at one viewport.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Step {
    pub number: usize,
    pub viewport: String,
    /// The regions in reading order, each with its box in the page.
    pub regions: Vec<(String, Rect)>,
    pub elements: Vec<Element>,
}

/// One measured element, as the checks read it: its box in the page and how it draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Measured {
    pub key: String,
    pub role: String,
    /// A region, which the checks other than its own size leave out.
    pub region: bool,
    /// A button, link, tab, menu item or option (not a field), whose text a clip cuts.
    pub control: bool,
    pub rect: Rect,
    pub visible: bool,
    pub overflow_hidden: bool,
    pub scroll_w: f64,
    pub client_w: f64,
    pub ellipsis: bool,
    pub has_text: bool,
    pub inline: bool,
    pub in_scroller: bool,
    /// The indices of the measured elements it is inside.
    pub ancestors: Vec<usize>,
}

/// The page around the measured elements.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Page {
    pub inner_width: f64,
    pub inner_height: f64,
    pub scroll_width: f64,
    pub scroll_height: f64,
    /// The cumulative layout shift from the step's action to settle.
    pub cls: f64,
}

/// The failures of a step's layout that need no recorded value, as they are bugs at any time: a horizontal scroll,
/// clipped text, two controls that overlap, a control out of reach, a button or link too small to tap on a phone,
/// and a layout shift.
pub(crate) fn always_failures(page: &Page, items: &[Measured], phone: bool) -> Vec<String> {
    let mut out = Vec::new();
    if page.scroll_width > page.inner_width + 0.5 {
        out.push(format!(
            "horizontal scroll: the page is {} px wide in a {} px window",
            page.scroll_width.round(),
            page.inner_width.round()
        ));
    }
    let shown = |item: &Measured| item.visible && !item.region && item.rect.w > 1.0 && item.rect.h > 1.0;
    for item in items.iter().filter(|item| shown(item)) {
        if item.control
            && item.overflow_hidden
            && item.scroll_w > item.client_w + 1.0
            && !item.ellipsis
            && item.has_text
        {
            out.push(format!(
                "clipped text: {} shows {} of its {} px",
                item.key,
                item.client_w.round(),
                item.scroll_w.round()
            ));
        }
        let r = item.rect;
        if !item.in_scroller
            && (r.x + r.w <= 0.0 || r.y + r.h <= 0.0 || r.x >= page.scroll_width || r.y >= page.scroll_height)
        {
            out.push(format!("off screen: {} at {}", item.key, r.text()));
        }
        let tappable = matches!(item.role.as_str(), "button" | "link") && !(item.inline && item.role == "link");
        if phone && tappable && (r.w < TAP_PX || r.h < TAP_PX) {
            out.push(format!(
                "too small to tap: {} is {} × {} px",
                item.key,
                r.w.round(),
                r.h.round()
            ));
        }
    }
    for (i, a) in items.iter().enumerate().filter(|(_, item)| shown(item)) {
        for (j, b) in items.iter().enumerate().skip(i + 1).filter(|(_, item)| shown(item)) {
            if a.ancestors.contains(&j) || b.ancestors.contains(&i) {
                continue;
            }
            let wide = (a.rect.x + a.rect.w).min(b.rect.x + b.rect.w) - a.rect.x.max(b.rect.x);
            let high = (a.rect.y + a.rect.h).min(b.rect.y + b.rect.h) - a.rect.y.max(b.rect.y);
            if wide > OVERLAP_PX && high > OVERLAP_PX {
                out.push(format!(
                    "overlap: {} and {} by {} × {} px",
                    a.key,
                    b.key,
                    wide.round(),
                    high.round()
                ));
            }
        }
    }
    if page.cls > MAX_SHIFT {
        out.push(format!(
            "layout shift: {:.3} from the action to settle (at most {MAX_SHIFT})",
            page.cls
        ));
    }
    out
}

/// The text of the layout steps, each `## step N <viewport>` with its region and element lines.
pub(crate) fn format(steps: &[Step]) -> String {
    let mut out = String::new();
    for (index, step) in steps.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&format!("## step {} {}\n", step.number, step.viewport));
        for (name, rect) in &step.regions {
            out.push_str(&format!("region {name} {}\n", rect.text()));
        }
        for element in &step.elements {
            out.push_str(&format!(
                "{} region={} {}\n",
                element.key,
                element.region,
                element.rect.text()
            ));
        }
    }
    out
}

fn rect_of(text: &str) -> Rect {
    let mut rect = Rect::default();
    for part in text.split_whitespace() {
        if let Some((name, value)) = part.split_once('=') {
            let value = value.parse().unwrap_or(0.0);
            match name {
                "x" => rect.x = value,
                "y" => rect.y = value,
                "w" => rect.w = value,
                "h" => rect.h = value,
                _ => {}
            }
        }
    }
    rect
}

/// The steps of a layout file's text.
pub(crate) fn parse(text: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("## step ") {
            let (number, viewport) = rest.split_once(' ').unwrap_or((rest, ""));
            steps.push(Step {
                number: number.parse().unwrap_or(0),
                viewport: viewport.trim().to_string(),
                ..Step::default()
            });
            continue;
        }
        let Some(step) = steps.last_mut() else { continue };
        let Some(at) = line.rfind(" x=") else { continue };
        let rect = rect_of(&line[at..]);
        if let Some(name) = line[..at].strip_prefix("region ") {
            step.regions.push((name.to_string(), rect));
        } else if let Some(region_at) = line[..at].rfind(" region=") {
            step.elements.push(Element {
                key: line[..region_at].to_string(),
                region: line[region_at + " region=".len()..at].to_string(),
                rect,
            });
        }
    }
    steps
}

/// The steps of `file` with those of `viewport` replaced by `new`: a record of one viewport keeps the other's.
pub(crate) fn merge(file: Vec<Step>, viewport: &str, new: &[Step]) -> Vec<Step> {
    let mut out: Vec<Step> = file.into_iter().filter(|step| step.viewport != viewport).collect();
    out.extend(new.iter().cloned());
    out.sort_by(|a, b| {
        a.number
            .cmp(&b.number)
            .then_with(|| viewport_order(&a.viewport).cmp(&viewport_order(&b.viewport)))
    });
    out
}

fn viewport_order(viewport: &str) -> (u8, String) {
    match viewport {
        "desktop" => (0, String::new()),
        "phone" => (1, String::new()),
        other => (2, other.to_string()),
    }
}

/// Each change of `new` from the recorded `old` with its grade: an element that moves or resizes by 8 px or less, or 5
/// % of its region, is the same; by more in the same region, minor (it needs a reason); one that moves to another
/// region, appears or disappears is significant, as is a region that changes size by more than 10 %, appears,
/// disappears or changes order.
pub(crate) fn grade(old: &Step, new: &Step) -> Vec<(Grade, String)> {
    let mut out = Vec::new();
    let old_regions: BTreeMap<&str, Rect> = old.regions.iter().map(|(name, rect)| (name.as_str(), *rect)).collect();
    let new_regions: BTreeMap<&str, Rect> = new.regions.iter().map(|(name, rect)| (name.as_str(), *rect)).collect();
    for (name, rect) in &old_regions {
        match new_regions.get(name) {
            None => out.push((Grade::Significant, format!("region {name} is gone"))),
            Some(now) => {
                let grew = |was: f64, is: f64| (is - was).abs() > REGION_SHARE * was.max(1.0);
                if grew(rect.w, now.w) || grew(rect.h, now.h) {
                    out.push((
                        Grade::Significant,
                        format!("region {name} changed size from {} to {}", rect.text(), now.text()),
                    ));
                }
            }
        }
    }
    for name in new_regions.keys().filter(|name| !old_regions.contains_key(*name)) {
        out.push((Grade::Significant, format!("region {name} is new")));
    }
    let order = |step: &Step, other: &BTreeMap<&str, Rect>| -> Vec<String> {
        step.regions
            .iter()
            .map(|(name, _)| name.clone())
            .filter(|name| other.contains_key(name.as_str()))
            .collect()
    };
    if order(old, &new_regions) != order(new, &old_regions) {
        out.push((Grade::Significant, "the regions changed order".to_string()));
    }
    let old_elements: BTreeMap<&str, &Element> = old.elements.iter().map(|e| (e.key.as_str(), e)).collect();
    let new_elements: BTreeMap<&str, &Element> = new.elements.iter().map(|e| (e.key.as_str(), e)).collect();
    for (key, was) in &old_elements {
        let Some(now) = new_elements.get(key) else {
            out.push((Grade::Significant, format!("{key} is gone from region {}", was.region)));
            continue;
        };
        if was.region != now.region {
            out.push((
                Grade::Significant,
                format!("{key} moved from region {} to region {}", was.region, now.region),
            ));
            continue;
        }
        let region = new_regions.get(now.region.as_str()).copied().unwrap_or_default();
        let wide = SAME_PX.max(SAME_SHARE * region.w);
        let high = SAME_PX.max(SAME_SHARE * region.h);
        let (a, b) = (was.rect, now.rect);
        if (a.x - b.x).abs() > wide || (a.w - b.w).abs() > wide || (a.y - b.y).abs() > high || (a.h - b.h).abs() > high
        {
            out.push((
                Grade::Minor,
                format!("{key} in region {} moved from {} to {}", now.region, a.text(), b.text()),
            ));
        }
    }
    for (key, now) in &new_elements {
        if !old_elements.contains_key(key) {
            out.push((Grade::Significant, format!("{key} is new in region {}", now.region)));
        }
    }
    out
}
