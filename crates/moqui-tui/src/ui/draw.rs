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

//! The frame of section 1.2 and the canvas: the title line, the drawer, the levels, the message line and the key line.
//! Every widget follows the vocabulary of section 1.4, and every color cue has a glyph or text beside it.

use std::cell::Cell as Shared;

use revue::layout::Rect;
use revue::widget::RenderContext;

use crate::components::Line;
use crate::forms::FocusKind;
use crate::keys::Action;
use crate::layout::{
    display_width, dotted_label, frame_with, layout_levels, parts_height, truncate_width, Breakpoints, FormLine, Frame,
    Inline, LabelMode, LaidBox, LaidCol, LaidField, LaidList, LaidOut, LaidStatus, LaidTree, Part, Piece, TreeMark,
    WidthClass,
};
use crate::model::{Cell, Node, Widget};
use crate::session::{DrawerRow, Session};
use crate::theme::{Glyph, Role, Theme};

use super::overlays;
use super::paint::{Hits, Look, Painter, Spots, Target};

/// What the view keeps between frames that a frame reads and writes: the canvas scroll (free while the wheel moved
/// it), how far the dialogs over it are scrolled, and the click areas it records.
pub struct Kept<'a> {
    pub scroll: &'a Shared<usize>,
    pub free_scroll: &'a Shared<bool>,
    pub dialogs: &'a std::cell::RefCell<overlays::Scrolls>,
    pub reading: &'a std::cell::RefCell<Reading>,
    pub hits: &'a mut Hits,
}

/// The rows of a screen with a text that others write, as they were drawn last, and how often that was shown anew by then.
#[derive(Debug, Default)]
pub struct Reading {
    followed: u64,
    rows: Vec<String>,
}

/// Where the canvas is to be shown from, so that the reader has the same lines before them in `new` as in `old`, of which `rows`
/// were shown from `top` on: by the first of these that is there still, the nearest one where several are alike.
fn same_place(old: &[String], new: &[&str], top: usize, rows: usize) -> usize {
    let says = |line: &str| line.chars().filter(|ch| ch.is_alphanumeric()).count() > 2;
    let shown = old.iter().enumerate().skip(top).take(rows);
    let found = shown.filter(|(_, line)| says(line)).find_map(|(at, line)| {
        let alike = (0..new.len()).filter(|now| new[*now] == line);
        alike.min_by_key(|now| now.abs_diff(at)).map(|now| (at, now))
    });
    found.map_or(top, |(at, now)| (top + now).saturating_sub(at))
}

/// Draw the whole screen.
pub fn draw(
    session: &Session,
    theme: &Theme,
    breakpoints: &Breakpoints,
    kept: Kept,
    clock: Option<&str>,
    log: Option<&std::collections::VecDeque<String>>,
    ctx: &mut RenderContext,
) {
    let Kept {
        scroll,
        free_scroll,
        dialogs,
        reading,
        hits,
    } = kept;
    let mut dialogs = dialogs.borrow_mut();
    dialogs.is_free = free_scroll.get();
    let width = ctx.area.width;
    let height = ctx.area.height;
    if width < 10 || height < 3 {
        return;
    }
    // The Assist pane: a right column while the canvas beside it stays md, else over the canvas while it has the keys.
    let assist = crate::assist::draw::place(session, width, breakpoints);
    let pane_columns = assist.as_ref().filter(|at| at.docked).map_or(0, |at| at.width);
    let mut framed = frame_with(width - pane_columns, breakpoints, session.drawer_choice());
    framed.terminal = width;
    if let Some((id, lines)) = session.kiosk_lines(width.saturating_sub(2)) {
        kiosk(
            session,
            theme,
            breakpoints,
            &framed,
            (&id, &lines),
            (hits, &mut dialogs),
            ctx,
        );
        return;
    }
    let roomy = height >= 10;
    let (body_top, mut body_bottom) = if roomy {
        (2, height - 3)
    } else {
        (1, height.saturating_sub(2))
    };
    // The log pane: a bottom split of 10 rows over the message line (section 1.2).
    let pane = log
        .filter(|_| body_bottom > body_top + 14)
        .map(|lines| (body_bottom - 10, lines));
    if let Some((top, _)) = pane {
        body_bottom = top;
    }
    let mut spots = Spots::new();
    let mut paint = Painter {
        ctx,
        theme,
        top: body_top,
        bottom: body_bottom,
        scroll: 0,
        left: 0,
        right: width,
        spots: &mut spots,
        hits,
        aim: None,
    };
    title_line(&mut paint, session, &framed, clock);
    if roomy {
        rule(&mut paint, 1, width, &framed, Joint::Top);
        rule(&mut paint, height - 3, width, &framed, Joint::Bottom);
        if let Some(at) = assist.as_ref().filter(|at| at.x > 0) {
            let (top, bottom) = if paint.theme.ascii { ("+", "+") } else { ("┬", "┴") };
            paint.fixed(at.x, 1, top, Look::role(Role::Border), 1);
            paint.fixed(at.x, height - 3, bottom, Look::role(Role::Border), 1);
        }
    }
    let canvas_x = framed.drawer;
    let laid = layout_levels(
        session.nav().models(),
        framed.canvas.saturating_sub(2),
        breakpoints,
        session,
    );
    let body_rows = usize::from(body_bottom.saturating_sub(body_top));
    let mut top = scroll.get().min(laid.height().saturating_sub(1));
    // what others wrote came into the text: the reader has the same lines before them, wherever the focus is now
    let mut reading = reading.borrow_mut();
    match session.followed() {
        Some(followed) => {
            let rows = laid.texts();
            if followed != reading.followed && !reading.rows.is_empty() {
                top = same_place(&reading.rows, &rows, scroll.get(), body_rows);
                free_scroll.set(true);
            }
            *reading = Reading {
                followed,
                rows: rows.into_iter().map(str::to_string).collect(),
            };
        }
        None => *reading = Reading::default(),
    }
    // The wheel scrolled: the canvas stays where it went, no further than its last page, until a key or a click.
    top = if free_scroll.get() {
        top.min(laid.height().saturating_sub(body_rows))
    } else {
        follow_focus(&laid, session, top, body_rows)
    };
    scroll.set(top);
    paint.scroll = top;
    paint.left = canvas_x + 1;
    paint.right = (width - pane_columns).saturating_sub(1).max(canvas_x + 2);
    let mut y = 0;
    for piece in &laid.pieces {
        draw_piece(&mut paint, session, piece, canvas_x + 1, y);
        y += piece.height();
    }
    paint.left = 0;
    paint.right = width;
    if let Some((top, lines)) = pane {
        log_pane(&mut paint, top, top + 10, width, lines);
    }
    if framed.drawer > 0 || session.drawer_focus().is_some() {
        drawer(&mut paint, session, &framed, body_top, body_bottom);
    }
    if let Some(at) = &assist {
        crate::assist::draw::pane(&mut paint, session, at, body_top, body_bottom);
    }
    if height >= 2 {
        message_line(&mut paint, session, height - 2, width);
        key_line(&mut paint, session, height - 1, width);
    }
    // The overlays keep to the canvas left of the pane; a review whose choices would be cut there goes over the pane.
    let cut = |at: &crate::assist::draw::PaneAt| {
        let room = usize::from(at.x.saturating_sub(canvas_x));
        session.confirm().is_some_and(|confirm| confirm.least_width() > room)
    };
    let canvas_width = assist
        .as_ref()
        .filter(|at| !cut(at))
        .map_or(framed.canvas, |at| at.x.saturating_sub(canvas_x).max(10));
    let canvas = Rect::new(canvas_x, body_top, canvas_width, body_bottom - body_top);
    overlays::draw(&mut paint, session, breakpoints, canvas, framed.class, &mut dialogs);
}

/// Kiosk mode: the component alone, without the title, the rules, the drawer and the key line. A message still shows
/// on the last row, and the dialogs over it.
fn kiosk(
    session: &Session,
    theme: &Theme,
    breakpoints: &Breakpoints,
    framed: &Frame,
    (id, lines): (&str, &[Line]),
    (hits, dialogs): (&mut Hits, &mut overlays::Scrolls),
    ctx: &mut RenderContext,
) {
    let width = ctx.area.width;
    let height = ctx.area.height;
    let mut spots = Spots::new();
    let mut paint = Painter {
        ctx,
        theme,
        top: 0,
        bottom: height,
        scroll: 0,
        left: 1,
        right: width.saturating_sub(1),
        spots: &mut spots,
        hits,
        aim: None,
    };
    let message = !session.message().is_empty();
    let rows = usize::from(height) - usize::from(message);
    paint.target(Target::Focus(id.to_string()), |paint| {
        for (at, line) in lines.iter().take(rows).enumerate() {
            draw_line(paint, line, 1, at, true);
        }
    });
    paint.left = 0;
    paint.right = width;
    if message {
        message_line(&mut paint, session, height - 1, width);
    }
    overlays::draw(
        &mut paint,
        session,
        breakpoints,
        Rect::new(0, 0, width, height),
        framed.class,
        dialogs,
    );
}

#[derive(Clone, Copy)]
enum Joint {
    Top,
    Bottom,
}

fn rule(paint: &mut Painter, row: u16, width: u16, framed: &Frame, joint: Joint) {
    let line = paint.theme.glyph(Glyph::Rule).repeat(usize::from(width));
    paint.fixed(0, row, &line, Look::role(Role::Border), usize::from(width));
    if framed.drawer > 0 {
        let mark = match (paint.theme.ascii, joint) {
            (true, _) => "+",
            (false, Joint::Top) => "┬",
            (false, Joint::Bottom) => "┴",
        };
        paint.fixed(framed.drawer.saturating_sub(1), row, mark, Look::role(Role::Border), 1);
    }
}

/// What the title line says of the screen: that it changed since it was read, and who else has it open.
fn notices(session: &Session) -> Vec<(String, String)> {
    let changed = session.changed_notice();
    let people = session.people_notice();
    let of = |notice: &Option<crate::session::Notice>, short: bool| match notice {
        Some(notice) => format!("{}  ", if short { &notice.short } else { &notice.text }),
        None => String::new(),
    };
    let hint = people.as_ref().map(|people| people.hint.as_str()).unwrap_or_default();
    let mut out = Vec::new();
    if let Some(people) = people.as_ref().filter(|_| !hint.is_empty()) {
        out.push((of(&changed, false), format!("{}{hint}  ", people.text)));
    }
    out.push((of(&changed, false), of(&people, false)));
    if people.is_some() {
        out.push((of(&changed, false), of(&people, true)));
    }
    if changed.is_some() {
        out.push((of(&changed, true), of(&people, true)));
        out.push((of(&changed, true), String::new()));
    }
    out
}

/// `≡ Gallery ▸ Detail · Enumeration` on the left; the user, the clock and the spinner on the right, and before them what
/// is said of the screen ([`notices`]).
fn title_line(paint: &mut Painter, session: &Session, framed: &Frame, clock: Option<&str>) {
    let width = usize::from(framed.terminal);
    let crumb = format!(" {} ", paint.theme.glyph(Glyph::Crumb));
    let names = session.crumbs();
    let mut left = String::from(" ");
    if framed.drawer == 0 {
        left.push_str(paint.theme.glyph(Glyph::Menu));
        left.push(' ');
    }
    left.push_str(&names.join(&crumb));
    // where the record shown is in the list it was opened from (`3 of 212`, F5), kept before the counters at every width
    let spin = match session.walk_place() {
        Some((_, place)) if session.is_busy() => format!("{}  {place}  ", spinner(paint.theme.ascii)),
        Some((_, place)) => format!("{place}  "),
        None if session.is_busy() => format!("{}  ", spinner(paint.theme.ascii)),
        None => String::new(),
    };
    // The counters: `Today 3  Chat 1  Notif 2`, then `Tdy 3 Cht 1 Ntf 2`, then `T3 C1 N2`, the first that does not cut
    // the crumbs (the long one from the md width); then the user and the clock, dropped in that order while the crumbs
    // still do not fit.
    let order = |name: &str| {
        ["today", "chat", "notifications"]
            .iter()
            .position(|known| *known == name)
            .unwrap_or(9)
    };
    let mut counts: Vec<(&String, &i64)> = session.counts().iter().collect();
    counts.sort_by_key(|(name, _)| order(name));
    let (mut long, mut middle, mut short) = (String::new(), String::new(), String::new());
    for (name, count) in counts {
        if *count == 0 {
            continue;
        }
        let word = match name.as_str() {
            "notifications" => "Notif".to_string(),
            other => {
                let mut chars = other.chars();
                chars
                    .next()
                    .map(|first| first.to_uppercase().chain(chars).collect())
                    .unwrap_or_default()
            }
        };
        short.push_str(&format!("{}{count} ", word.chars().next().unwrap_or(' ')));
        middle.push_str(&format!("{} {count} ", short_word(&word)));
        long.push_str(&format!("{word} {count}  "));
    }
    if !short.is_empty() {
        short.push(' ');
    }
    let user = &session.shell().user;
    let user = if user.is_empty() {
        String::new()
    } else {
        format!("{user}  ")
    };
    let clock = match clock {
        Some(clock) => format!("{clock} "),
        None => format!("{} ", jiff::ZonedDateTime::now().strftime("%a %H:%M")),
    };
    // the chips of the shell's indicators (Marble's organization: `[ACME]`), first on the right, each a link to its screen;
    // dropped, with the user, before the counters when the crumbs need the room
    let chips: String = session
        .indicators()
        .iter()
        .map(|chip| format!("[{}]  ", chip.label))
        .collect();
    let mut choices = Vec::new();
    if framed.class >= WidthClass::Md {
        choices.push(format!("{chips}{spin}{long}{user}{clock}"));
    }
    if !middle.is_empty() {
        middle.push(' ');
        choices.push(format!("{chips}{spin}{middle}{user}{clock}"));
    }
    choices.push(format!("{chips}{spin}{short}{user}{clock}"));
    choices.push(format!("{spin}{short}{user}{clock}"));
    choices.push(format!("{spin}{short}{clock}"));
    choices.push(format!("{spin}{short}"));
    let mut said = notices(session);
    let least = said.len() - 1;
    // the longest notice that fits with any of the choices, as the counters are worth less than what is said of the screen
    let fits = |notice: &(String, String), choice: &String| {
        display_width(&left) + display_width(&notice.0) + display_width(&notice.1) + display_width(choice) < width
    };
    let found = said
        .iter()
        .enumerate()
        .find_map(|(at, notice)| Some((at, choices.iter().position(|choice| fits(notice, choice))?)));
    let (notice, right) = match found {
        Some((at, index)) => (said.swap_remove(at), choices.swap_remove(index)),
        None => (said.swap_remove(least), choices.pop().unwrap_or_default()),
    };
    let said = format!("{}{}", notice.0, notice.1);
    let right = format!("{said}{right}");
    let room = width.saturating_sub(display_width(&right) + 1);
    paint.fixed(0, 0, &truncate_width(&left, room), Look::role(Role::Text).bold(), room);
    // A click on the crumbs is the palette; on the `≡` of a hidden drawer, the drawer.
    paint.area(Rect::new(0, 0, u16::try_from(room).unwrap_or(0), 1), Target::Title);
    if framed.drawer == 0 {
        paint.area(Rect::new(1, 0, 1, 1), Target::DrawerToggle);
    }
    let x = u16::try_from(width.saturating_sub(display_width(&right))).unwrap_or(0);
    paint.fixed(x, 0, &right, Look::role(Role::Muted), display_width(&right));
    if !said.is_empty() {
        let changed = display_width(&notice.0);
        paint.fixed(x, 0, notice.0.trim_end(), Look::role(Role::Warning), changed);
        let at = x.saturating_add(u16::try_from(changed).unwrap_or(0));
        paint.fixed(
            at,
            0,
            notice.1.trim_end(),
            Look::role(Role::Info),
            display_width(&notice.1),
        );
        if changed > 0 {
            let shown = u16::try_from(display_width(notice.0.trim_end())).unwrap_or(0);
            paint.area(Rect::new(x, 0, shown, 1), Target::KeyLine(Action::Refresh));
        }
    }
    if !chips.is_empty() && right[said.len()..].starts_with(&chips) {
        let mut at = x.saturating_add(u16::try_from(display_width(&said)).unwrap_or(0));
        for chip in session.indicators() {
            let shown = u16::try_from(display_width(&chip.label) + 2).unwrap_or(0);
            paint.fixed(
                at,
                0,
                &format!("[{}]", chip.label),
                Look::role(Role::Primary),
                usize::from(shown),
            );
            if !chip.url.is_empty() {
                paint.area(
                    Rect::new(at, 0, shown, 1),
                    Target::Tab(crate::session::terminal_url(&chip.url)),
                );
            }
            at = at.saturating_add(shown + 2);
        }
    }
}

/// A counter's word in three letters: its first and the consonants after it (`Today` is `Tdy`, `Notif` is `Ntf`), or
/// its first three letters when it has too few consonants.
fn short_word(word: &str) -> String {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let consonants: String = chars
        .filter(|c| c.is_alphabetic() && !"aeiouAEIOU".contains(*c))
        .take(2)
        .collect();
    if consonants.chars().count() == 2 {
        format!("{first}{consonants}")
    } else {
        word.chars().take(3).collect()
    }
}

fn spinner(ascii: bool) -> &'static str {
    let frames: &[&str] = if ascii {
        &["|", "/", "-", "\\"]
    } else {
        &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"]
    };
    let tick = usize::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_millis() / 100)
            .unwrap_or(0)
            % 64,
    )
    .unwrap_or(0);
    frames[tick % frames.len()]
}

/// The app menu tree: `▾` items with their screens, `•` the screen shown, `◂ Home` the link to all the apps.
fn drawer(paint: &mut Painter, session: &Session, framed: &Frame, top: u16, bottom: u16) {
    let width = if framed.drawer > 0 {
        framed.drawer
    } else {
        26.min(framed.terminal)
    };
    let rows = session.drawer_rows();
    let focus = session.drawer_focus();
    paint.area(Rect::new(0, top, width, bottom.saturating_sub(top)), Target::Block);
    for row in top..bottom {
        paint.fill_row(0, row, usize::from(width), Look::default());
        let side = if paint.theme.ascii { "|" } else { "│" };
        paint.fixed(width.saturating_sub(1), row, side, Look::role(Role::Border), 1);
    }
    let marks = crate::session::drawer_active(&rows, &session.paths(), session.parameters());
    for (at, row) in rows.iter().enumerate() {
        let DrawerRow {
            title,
            url,
            depth,
            disabled,
        } = row;
        let Some(row) = top
            .checked_add(u16::try_from(at).unwrap_or(u16::MAX))
            .filter(|row| *row < bottom)
        else {
            break;
        };
        let path = url.split('?').next().unwrap_or(url);
        // Home is the link to all the apps, not a group, and is never the screen shown
        let home = *depth == 0 && path == "/apps";
        let active = marks.get(at).copied().unwrap_or(false);
        // a disabled item has no url either: dimmed, not bold, and no click target
        let heading = url.is_empty() && !disabled;
        // ▾ only on a row whose items follow it: an app, or a screen of the path with its own subscreens under it
        let parent = rows.get(at + 1).is_some_and(|next| next.depth > *depth);
        let mark = match (*depth, active) {
            _ if heading || *disabled => " ",
            _ if home => paint.theme.glyph(Glyph::Apps),
            _ if parent => paint.theme.glyph(Glyph::Open),
            (_, true) => paint.theme.glyph(Glyph::Active),
            _ => " ",
        };
        let text = format!(" {}{mark} {title}", "  ".repeat(*depth));
        let look = if heading {
            Look::role(Role::Muted).bold()
        } else if *disabled {
            Look::role(Role::Muted)
        } else if active {
            Look::role(Role::Primary).bold()
        } else {
            Look::role(Role::Text)
        };
        paint.fixed(
            0,
            row,
            &text,
            look.focused(focus == Some(at)),
            usize::from(width.saturating_sub(1)),
        );
        if !heading && !disabled {
            paint.area(Rect::new(0, row, width.saturating_sub(1), 1), Target::Drawer(at));
        }
    }
}

/// The newest log lines, warnings and errors in their colors.
fn log_pane(paint: &mut Painter, top: u16, bottom: u16, width: u16, lines: &std::collections::VecDeque<String>) {
    let title = format!("{} Log · Alt+L closes ", paint.theme.glyph(Glyph::Rule));
    let rule = format!("{title}{}", paint.theme.glyph(Glyph::Rule).repeat(usize::from(width)));
    paint.fixed(0, top, &rule, Look::role(Role::Border), usize::from(width));
    let rows = usize::from(bottom - top - 1);
    for (at, line) in lines.iter().skip(lines.len().saturating_sub(rows)).enumerate() {
        let row = top + 1 + u16::try_from(at).unwrap_or(0);
        paint.fill_row(0, row, usize::from(width), Look::default());
        let look = if line.contains(" ERROR ") {
            Look::role(Role::Negative)
        } else if line.contains(" WARN ") {
            Look::role(Role::Warning)
        } else {
            Look::role(Role::Muted)
        };
        paint.fixed(1, row, line, look, usize::from(width.saturating_sub(1)));
    }
}

fn message_line(paint: &mut Painter, session: &Session, row: u16, width: u16) {
    let mark = session
        .focus()
        .and_then(|item| session.mark(&item.key))
        .map(str::to_string);
    let (text, look) = if !session.message().is_empty() {
        let look = if session.message_is_error() {
            Look::role(Role::Negative).bold()
        } else {
            Look::role(Role::Positive)
        };
        let lead = if session.message_is_error() { "! " } else { "" };
        (format!(" {lead}{}", session.message()), look)
    } else if let Some(mark) = mark {
        (format!(" ! {mark}"), Look::role(Role::Negative))
    } else {
        // The focused field's full title, which the label may have cut, and its tooltip; for an action disabled for a
        // reason, the reason.
        let field_hint = |node: &str| {
            session.index().fields.get(node).map(|field| {
                if field.tooltip.is_empty() {
                    field.title.clone()
                } else if field.title.is_empty() {
                    field.tooltip.clone()
                } else {
                    format!("{} · {}", field.title, field.tooltip)
                }
            })
        };
        let reason_hint = |node: &str| {
            session
                .index()
                .links
                .get(node)
                .filter(|link| link.disabled && !link.reason.is_empty())
                .map(|link| format!("{} · {}", link.text, link.reason))
        };
        let hint = session
            .focus()
            .and_then(|item| field_hint(&item.node).or_else(|| reason_hint(&item.node)))
            .unwrap_or_default();
        (format!(" {hint}"), Look::role(Role::Muted))
    };
    paint.fixed(0, row, &text, look, usize::from(width));
}

/// The keys that apply to the focused element, then the global ones, cut to the width (section 1.2).
fn key_line(paint: &mut Painter, session: &Session, row: u16, width: u16) {
    if session.assist_focused() {
        let line = crate::assist::draw::key_line(session);
        paint.fixed(0, row, &line, Look::role(Role::Muted), usize::from(width));
        return;
    }
    let keys = session.keys();
    let mut actions = vec![Action::Help];
    match session.focus_kind() {
        Some(FocusKind::Text) => {
            if matches!(
                session.field_widget(session.focus_id()),
                Some(
                    Widget::DateTime { .. }
                        | Widget::DateFind { .. }
                        | Widget::DatePeriod { .. }
                        | Widget::TimeRange { .. }
                        | Widget::TextFind { .. }
                )
            ) {
                actions.push(Action::Prompt);
            }
            actions.push(Action::Submit);
        }
        Some(FocusKind::DropDown | FocusKind::Check) => actions.push(Action::Prompt),
        Some(FocusKind::List) => {
            let list = session.focus_id();
            if session
                .index()
                .rows
                .contains_key(&(list.to_string(), session.row_at(list)))
            {
                actions.push(Action::EditRow);
            }
            actions.extend([Action::PageNext, Action::Sort]);
            // `f` opens the list's find fields: offered only where there are some.
            if session
                .index()
                .lists
                .get(list)
                .is_some_and(|list| !list.header_fields.is_empty())
            {
                actions.push(Action::Find);
            }
            if session.list(list).is_some_and(|list| list.views.is_some()) {
                actions.push(Action::View);
            }
            if session.list(list).is_some_and(|list| list.row_selection.is_some()) {
                actions.push(Action::Select);
            }
            actions.push(Action::Actions);
        }
        Some(FocusKind::Menu) => actions.push(Action::Actions),
        Some(FocusKind::Component) if session.view_of(session.focus_id()).is_some() => actions.push(Action::View),
        _ => {}
    }
    // the screen's own keys (`h=Hold`) come after Back, before the keys every screen has
    let mut hints: Vec<(String, Target)> = actions
        .into_iter()
        .chain([Action::Back])
        .filter_map(|action| keys.hint(action).map(|hint| (hint, Target::KeyLine(action))))
        .collect();
    // on a record opened from a list, its keys to the one before and after it (`[ ]=Prev/Next`, F5)
    if session.walk_place().is_some() {
        if let (Some(prev), Some(next)) = (
            keys.chords(Action::RecordPrev).first(),
            keys.chords(Action::RecordNext).first(),
        ) {
            hints.push((
                format!("{} {}=Prev/Next", prev.label(), next.label()),
                Target::KeyLine(Action::RecordNext),
            ));
        }
    }
    hints.extend(session.shortcuts().into_iter().map(|shortcut| {
        (
            format!("{}={}", shortcut.key, shortcut.label),
            Target::Shortcut(shortcut.key),
        )
    }));
    hints.extend(
        [
            Action::Refresh,
            Action::Drawer,
            Action::Cancel,
            Action::NumberLinks,
            Action::Quit,
            Action::Palette,
            Action::QuickCreate,
            Action::Mouse,
        ]
        .into_iter()
        .filter_map(|action| keys.hint(action).map(|hint| (hint, Target::KeyLine(action)))),
    );
    let mut line = String::new();
    let mut entries = Vec::new();
    for (hint, target) in hints {
        if display_width(&line) + display_width(&hint) + 2 > usize::from(width) {
            break;
        }
        line.push(' ');
        entries.push((display_width(&line), display_width(&hint), target));
        line.push_str(&hint);
        line.push(' ');
    }
    paint.fixed(0, row, &line, Look::role(Role::Muted), usize::from(width));
    // A click on an entry presses its key.
    for (start, used, target) in entries {
        let (Ok(start), Ok(used)) = (u16::try_from(start), u16::try_from(used)) else {
            continue;
        };
        paint.area(Rect::new(start, row, used, 1), target);
    }
}

// ---- the focus row, for scrolling ----

/// The first of the `rows` rows to show of `laid`, now shown from `top` on, so that what has the focus is among them.
pub fn follow_focus(laid: &LaidOut, session: &Session, top: usize, rows: usize) -> usize {
    let Some((y, h)) = focus_rows(laid, session) else {
        return top;
    };
    // The first thing to focus has nothing to focus above it, only the screen's header lines: going back up to it
    // shows them too, as far as it stays in view (Marble's home, whose first link is under its title and text). A
    // list, tree or component counts at its top only (its first row), so moving up its rows scrolls a row at a time.
    let first = session.focus().is_some_and(|focus| {
        session.focus_order().first().is_some_and(|item| item.key == focus.key)
            && match focus.kind {
                FocusKind::List => session.row_at(&focus.key) == 0,
                FocusKind::Tree | FocusKind::Component => false,
                _ => true,
            }
    });
    if first && y + h <= top + rows {
        top.min((y + h).saturating_sub(rows).min(y))
    } else if y < top {
        y
    } else if y + h > top + rows {
        (y + h).saturating_sub(rows)
    } else {
        top
    }
}

fn focus_rows(laid: &LaidOut, session: &Session) -> Option<(usize, usize)> {
    let item = session.focus()?;
    let mut y = 0;
    for piece in &laid.pieces {
        if let Some(found) = find_in(piece, &item.node, session, y) {
            return Some(found);
        }
        y += piece.height();
    }
    None
}

fn find_in(piece: &Piece, id: &str, session: &Session, y: usize) -> Option<(usize, usize)> {
    match piece {
        Piece::Stack(pieces) => {
            let mut at = y;
            for piece in pieces {
                if let Some(found) = find_in(piece, id, session, at) {
                    return Some(found);
                }
                at += piece.height();
            }
            None
        }
        Piece::Row(placed) => placed.iter().find_map(|item| find_in(&item.piece, id, session, y)),
        Piece::Box(laid) => {
            let mut at = y + 1 + laid.toolbar.len();
            if laid.id == id {
                return Some((y, 2));
            }
            // a toolbar button: the box's top down to its line
            if let Some(line) = laid
                .toolbar
                .iter()
                .position(|line| line.iter().any(|item| item.id() == id))
            {
                return Some((y, 2 + line));
            }
            for piece in &laid.body {
                if let Some(found) = find_in(piece, id, session, at) {
                    return Some(found);
                }
                at += piece.height();
            }
            None
        }
        Piece::Form(form) => {
            let mut at = y;
            for line in &form.lines {
                let height = match line {
                    FormLine::Field(field) => field.height(),
                    FormLine::Cells(cells) => cells.iter().map(|(_, f)| f.height()).max().unwrap_or(1),
                    FormLine::Text(text) => text.lines.len(),
                    FormLine::Buttons(_) | FormLine::Group(_) => 1,
                    FormLine::Link(link) => link.height(),
                    FormLine::Parts(parts) => parts_height(parts),
                };
                let found = match line {
                    FormLine::Field(field) => field.id == id,
                    FormLine::Cells(cells) => cells.iter().any(|(_, field)| field.id == id),
                    FormLine::Parts(parts) => parts
                        .iter()
                        .any(|(_, part)| matches!(part, Part::Field(field) if field.id == id)),
                    FormLine::Buttons(items) => items.iter().any(|item| item.id() == id),
                    FormLine::Link(link) => link.link.id() == id,
                    FormLine::Text(_) | FormLine::Group(_) => false,
                };
                if found {
                    return Some((at, height));
                }
                at += height;
            }
            None
        }
        Piece::Inline(items) => items.iter().any(|item| item.id() == id).then_some((y, 1)),
        Piece::List(list) if list.id == id => {
            let row = session.row_at(id);
            let height = list.heights.get(row).copied().unwrap_or(1);
            // The header with the first row, else the row.
            Some(if row == 0 {
                (y, list.header_rows() + height)
            } else {
                (y + list.header_rows() + list.row_top(row), height)
            })
        }
        Piece::Tree(tree) if tree.id == id => {
            let at = session.tree(id).map_or(0, |state| state.at);
            Some((y + at.min(tree.rows.len().saturating_sub(1)), 1))
        }
        Piece::Lines(lines) if lines.id == id => {
            // The highlighted line of a component, else its top.
            let at = lines
                .lines
                .iter()
                .position(|line| line.iter().any(|span| span.reverse))
                .unwrap_or(0);
            Some((y + at, 1))
        }
        _ => None,
    }
}

// ---- pieces ----

pub fn draw_piece(paint: &mut Painter, session: &Session, piece: &Piece, x: u16, y: usize) {
    match piece {
        Piece::Stack(pieces) => {
            let mut at = y;
            for piece in pieces {
                draw_piece(paint, session, piece, x, at);
                at += piece.height();
            }
        }
        Piece::Row(placed) => {
            for item in placed {
                let child_x = x.saturating_add(item.x);
                let right = paint.right;
                paint.right = right.min(child_x.saturating_add(item.w));
                draw_piece(paint, session, &item.piece, child_x, y);
                paint.right = right;
            }
        }
        Piece::Box(laid) => draw_box(paint, session, laid, x, y, piece.height()),
        Piece::Form(form) => {
            let mut at = y;
            for line in &form.lines {
                at += draw_form_line(paint, session, line, x, at);
            }
        }
        Piece::Inline(items) => {
            draw_inline(paint, session, items, x, y);
        }
        Piece::Text(text) => {
            let look = toned_look(&text.style, &text.tone);
            for (at, line) in text.lines.iter().enumerate() {
                let line = if text.style == "image" {
                    format!("{} {line}", paint.theme.glyph(Glyph::Image))
                } else if text.style == "crumbs" {
                    line.replace(" ▸ ", &format!(" {} ", paint.theme.glyph(Glyph::Crumb)))
                } else {
                    line.clone()
                };
                paint.text(x, y + at, &line, look, usize::from(paint.right.saturating_sub(x)));
            }
        }
        Piece::List(list) => draw_list(paint, session, list, x, y),
        Piece::Tree(tree) => draw_tree(paint, session, tree, x, y),
        Piece::Status(status) => draw_status(paint, status, x, y),
        Piece::Lines(lines) => {
            let focused = session.focus_id() == lines.id;
            paint.target(Target::Focus(lines.id.clone()), |paint| {
                for (at, line) in lines.lines.iter().enumerate() {
                    draw_line(paint, line, x, y + at, focused);
                }
            });
        }
        Piece::Tabs(tabs) => {
            let mut col = x;
            let mut line = 0;
            for (at, (title, active)) in tabs.items.iter().enumerate() {
                if at > 0 && tabs.line_starts.get(line + 1) == Some(&at) {
                    line += 1;
                    col = x;
                }
                let y = y + line;
                let text = crate::layout::LaidTabs::text(at, title);
                let url = tabs.urls.get(at).cloned().unwrap_or_default();
                let look = if *active {
                    Look::role(Role::Primary).bold().reverse()
                } else if url.is_empty() {
                    Look::role(Role::Muted)
                } else {
                    Look::role(Role::Text)
                };
                let room = usize::from(paint.right.saturating_sub(col));
                // a disabled tab (no url) is no click target
                let used = if url.is_empty() {
                    paint.text(col, y, &text, look, room)
                } else {
                    paint.target(Target::Tab(url), |paint| paint.text(col, y, &text, look, room))
                };
                col = col.saturating_add(u16::try_from(used + 2).unwrap_or(u16::MAX));
            }
        }
        Piece::Placeholder { text, url, .. } => {
            let line = format!(
                "{} {} has a browser-only part{}",
                paint.theme.glyph(Glyph::Image),
                if text.is_empty() { "This screen" } else { text },
                if url.is_empty() {
                    String::new()
                } else {
                    " · o=Open in browser".to_string()
                }
            );
            paint.text(
                x,
                y,
                &line,
                Look::role(Role::Muted).italic(),
                usize::from(paint.right.saturating_sub(x)),
            );
        }
        Piece::Error { text, .. } => {
            paint.text(
                x,
                y,
                &format!("! {text}"),
                Look::role(Role::Negative),
                usize::from(paint.right.saturating_sub(x)),
            );
        }
    }
}

/// A text's look with its tone (`Node::Text`'s, a status-chip's color): the style's look in the tone's role, so a strong
/// chip keeps its weight; with no tone, or one the theme has no role for, the style's look.
fn toned_look(style: &str, tone: &str) -> Look {
    let mut look = text_look(style);
    if let Some(role) = Role::of_tone(tone) {
        look.role = Some(role);
    }
    look
}

fn text_look(style: &str) -> Look {
    match style {
        "h1" => Look::role(Role::Text).bold().underline(),
        "h2" | "h3" => Look::role(Role::Text).bold(),
        "h4" | "h5" | "h6" | "strong" => Look::role(Role::Text).bold(),
        "pre" | "code" => Look::role(Role::Info),
        "quote" => Look::role(Role::Muted).italic(),
        "i" | "em" => Look::role(Role::Text).italic(),
        "rule" => Look::role(Role::Border),
        "crumbs" => Look::role(Role::Muted),
        _ => Look::role(Role::Text),
    }
}

fn draw_box(paint: &mut Painter, session: &Session, laid: &LaidBox, x: u16, y: usize, height: usize) {
    let edge = Role::of_type(&laid.kind);
    // A collapsible box shows its state before the title; its title is where its focus is.
    let mark = if !laid.collapsible {
        ""
    } else if laid.collapsed {
        paint.theme.glyph(Glyph::Closed)
    } else {
        paint.theme.glyph(Glyph::Open)
    };
    let title = match (laid.title.is_empty(), mark.is_empty()) {
        (true, true) => String::new(),
        (true, false) => format!(" {mark} "),
        (false, true) => format!(" {} ", laid.title),
        (false, false) => format!(" {mark} {} ", laid.title),
    };
    paint.frame(x, y, laid.w, height, &title, edge);
    if laid.collapsible && !title.is_empty() {
        paint.canvas_area(x + 2, y, display_width(&title), 1, Target::Focus(laid.id.clone()));
    }
    if laid.collapsible && session.focus_id() == laid.id && !title.is_empty() {
        let width = display_width(&title);
        paint.text(x + 2, y, &title, Look::role(Role::Text).bold().reverse(), width);
    }
    if laid.collapsed {
        return;
    }
    let inner_x = x + 2;
    let mut at = y + 1;
    let right = paint.right;
    paint.right = (x + laid.w).saturating_sub(1).min(right);
    for line in &laid.toolbar {
        draw_inline(paint, session, line, inner_x, at);
        at += 1;
    }
    for piece in &laid.body {
        draw_piece(paint, session, piece, inner_x, at);
        at += piece.height();
    }
    paint.right = right;
}

fn draw_form_line(paint: &mut Painter, session: &Session, line: &FormLine, x: u16, y: usize) -> usize {
    match line {
        FormLine::Field(field) => paint.target(Target::Focus(field.id.clone()), |paint| {
            draw_field(paint, session, field, x, y)
        }),
        FormLine::Cells(cells) => cells
            .iter()
            .map(|(cell_x, field)| {
                paint.target(Target::Focus(field.id.clone()), |paint| {
                    draw_field(paint, session, field, x + cell_x, y)
                })
            })
            .max()
            .unwrap_or(1),
        FormLine::Buttons(items) => {
            draw_inline(paint, session, items, x, y);
            1
        }
        FormLine::Group(title) => {
            paint.text(
                x,
                y,
                title,
                Look::role(Role::Text).bold(),
                usize::from(paint.right.saturating_sub(x)),
            );
            1
        }
        FormLine::Link(link) => {
            let (value_x, value_y) = match link.mode {
                LabelMode::Beside => {
                    let focused = session.focus_id() == link.link.id();
                    let label = dotted_label(&link.title, link.label_width + 2);
                    let look = if focused {
                        Look::role(Role::Text).bold()
                    } else {
                        Look::role(Role::Text)
                    };
                    paint.text(x, y, &label, look, link.label_width + 2);
                    let colon_x = x + u16::try_from(link.label_width + 2).unwrap_or(0);
                    paint.text(colon_x, y, ":", Look::role(Role::Muted), 1);
                    (x + u16::try_from(link.label_width + 4).unwrap_or(0), y)
                }
                LabelMode::Above => {
                    let room = usize::from(paint.right.saturating_sub(x));
                    paint.text(x, y, &link.title, Look::role(Role::Text).bold(), room);
                    (x + 2, y + 1)
                }
            };
            draw_inline(paint, session, std::slice::from_ref(&link.link), value_x, value_y);
            link.height()
        }
        FormLine::Text(text) => {
            for (at, row) in text.lines.iter().enumerate() {
                paint.text(
                    x,
                    y + at,
                    row,
                    toned_look(&text.style, &text.tone),
                    usize::from(paint.right.saturating_sub(x)),
                );
            }
            text.lines.len()
        }
        FormLine::Parts(parts) => {
            for (part_x, part) in parts {
                let at = x + part_x;
                let room = usize::from(paint.right.saturating_sub(at));
                match part {
                    Part::Label { text, label_width } => {
                        let label = dotted_label(text, label_width + 2);
                        paint.text(at, y, &label, Look::role(Role::Text), label_width + 2);
                        let colon = at + u16::try_from(label_width + 2).unwrap_or(0);
                        paint.text(colon, y, ":", Look::role(Role::Muted), 1);
                    }
                    Part::Text(text) => {
                        paint.text(at, y, text, Look::role(Role::Text), room);
                    }
                    Part::Field(field) => {
                        paint.target(Target::Focus(field.id.clone()), |paint| {
                            draw_field(paint, session, field, at, y)
                        });
                    }
                }
            }
            parts_height(parts)
        }
    }
}

/// One field: its label (dot leaders, `*` when required), then its value in the widget's look. Returns its rows.
fn draw_field(paint: &mut Painter, session: &Session, field: &LaidField, x: u16, y: usize) -> usize {
    let Some(info) = session.index().fields.get(&field.id) else {
        return 0;
    };
    if !session.visible(&field.id) {
        // A hidden field keeps its rows so the layout does not jump while typing; it is blank.
        return field.height();
    }
    let focused_node = session.focus().is_some_and(|item| item.node == field.id);
    let required = if info.required { "* " } else { "" };
    let (value_x, value_y) = match field.mode {
        LabelMode::Beside if field.title.is_empty() && field.label_width == 0 => (x, y),
        LabelMode::Beside if field.title.is_empty() => (x + u16::try_from(field.label_width + 4).unwrap_or(0), y),
        LabelMode::Beside => {
            let label = dotted_label(&format!("{required}{}", field.title), field.label_width + 2);
            let label_look = if focused_node {
                Look::role(Role::Text).bold()
            } else {
                Look::role(Role::Text)
            };
            paint.text(x, y, &label, label_look, field.label_width + 2);
            paint.text(
                x + u16::try_from(field.label_width + 2).unwrap_or(0),
                y,
                ":",
                Look::role(Role::Muted),
                1,
            );
            (x + u16::try_from(field.label_width + 4).unwrap_or(0), y)
        }
        LabelMode::Above => {
            paint.text(
                x,
                y,
                &format!("{required}{}", field.title),
                Look::role(Role::Text).bold(),
                usize::from(paint.right.saturating_sub(x)),
            );
            (x + 2, y + 1)
        }
    };
    paint.spot(&field.id, value_x, value_y);
    draw_value(paint, session, field, &info.widget, value_x, value_y);
    for (at, line) in field.hint.iter().enumerate() {
        paint.text(
            value_x,
            value_y + field.rows + at,
            line,
            Look::role(Role::Text),
            field.value_width,
        );
    }
    field.height()
}

fn draw_value(paint: &mut Painter, session: &Session, field: &LaidField, widget: &Widget, x: u16, y: usize) {
    let id = &field.id;
    let width = field.value_width.max(4);
    let focus_key = session.focus_id();
    // the marks after a part of the value that ends `used` columns from its start, on row `y`
    let after_at = |paint: &mut Painter, used: usize, key: &str, y: usize| {
        let mut col = x + u16::try_from(used).unwrap_or(0);
        if session.is_dirty(key) {
            col += u16::try_from(paint.text(col, y, paint.theme.glyph(Glyph::Changed), Look::role(Role::Changed), 1))
                .unwrap_or(0);
        }
        if session.mark(key).is_some() {
            col += u16::try_from(paint.text(
                col,
                y,
                paint.theme.glyph(Glyph::Error),
                Look::role(Role::Negative).bold(),
                1,
            ))
            .unwrap_or(0);
        }
        // who else is in the field, in a form filled in together
        let others = session.others_in(key);
        if !others.is_empty() {
            let names = format!(" {}", others.join(", "));
            let room = usize::from(paint.right.saturating_sub(col));
            col += u16::try_from(paint.text(col, y, &names, Look::role(Role::Info), room)).unwrap_or(0);
        }
        // A value Assist filled is tagged, so color is not the only cue (plan 4.11).
        if session.assist_filled(key) {
            paint.text(col, y, " Assist", Look::role(Role::Info), 7);
        }
    };
    let after = |paint: &mut Painter, used: usize, key: &str| after_at(paint, used, key, y);
    // from – thru of a range of dates, `width` columns from column `at` of row `row`
    let from_thru = |paint: &mut Painter, at: u16, row: usize, width: usize| {
        let half = width.saturating_sub(3) / 2;
        let from = format!("{id}#from");
        let thru = format!("{id}#thru");
        paint.spot(&from, at, row);
        let used = input(paint, session, &from, at, row, half, false, false);
        after_at(paint, used + usize::from(at - x), &from, row);
        let thru_x = at + u16::try_from(half + 3).unwrap_or(0);
        paint.text(
            at + u16::try_from(half + 1).unwrap_or(0),
            row,
            "–",
            Look::role(Role::Muted),
            1,
        );
        paint.spot(&thru, thru_x, row);
        let used = input(paint, session, &thru, thru_x, row, half, false, false);
        after_at(paint, used + usize::from(thru_x - x), &thru, row);
    };
    // the choice of a date period or a time range takes the first row; its dates go beside it, or under it when the
    // field has a second row for them (`layout::lay_field`)
    let dates_at = |width: usize| {
        if field.rows > 1 {
            (x, y + 1, width)
        } else {
            (
                x + u16::try_from(PERIOD_WIDTH + 2).unwrap_or(0),
                y,
                width.saturating_sub(PERIOD_WIDTH + 2),
            )
        }
    };
    match widget {
        Widget::TextLine { input_type, .. } => {
            let used = input(paint, session, id, x, y, width, input_type == "number", false);
            after(paint, used, id);
        }
        Widget::Password {} => {
            let used = input(paint, session, id, x, y, width, false, true);
            after(paint, used, id);
        }
        Widget::DateTime { .. } => {
            let used = input(paint, session, id, x, y, width, false, false);
            after(paint, used, id);
            if focus_key == id.as_str() {
                paint.text(
                    x + u16::try_from(used + 2).unwrap_or(0),
                    y,
                    "F4",
                    Look::role(Role::Muted),
                    2,
                );
            }
        }
        Widget::TextFind { .. } => {
            let used = input(paint, session, id, x, y, width.saturating_sub(10), false, false);
            after(paint, used, id);
            let op = session.buffer(&format!("{id}#op"));
            let not = session.buffer(&format!("{id}#not")) == "Y";
            if op != "contains" || not {
                let chip = format!("{}{op}", if not { "not " } else { "" });
                paint.text(
                    x + u16::try_from(used + 2).unwrap_or(0),
                    y,
                    &chip,
                    Look::role(Role::Info),
                    12,
                );
            }
        }
        Widget::DatePeriod { choices, .. } => {
            // the period choice ("Last 30 Days"), then from – thru for a range of dates when none is chosen
            let key = format!("{id}#period");
            let chosen = session.buffer(&key);
            // the empty choice is a range of dates, labelled by the server in the user's language
            let label = match label_of(choices, chosen) {
                label if label.is_empty() => "Range".to_string(),
                label => label,
            };
            paint.spot(&key, x, y);
            let inner = PERIOD_WIDTH.saturating_sub(4);
            let shown = format!(
                "[{:<inner$} {}]",
                truncate_width(&label, inner),
                paint.theme.glyph(Glyph::DropDown)
            );
            let used = paint.text(
                x,
                y,
                &shown,
                Look::role(Role::Field).focused(focus_key == key.as_str()),
                PERIOD_WIDTH,
            );
            after(paint, used, &key);
            if chosen.is_empty() {
                let (at, row, room) = dates_at(width);
                from_thru(paint, at, row, room);
            }
        }
        Widget::TimeRange { choices, .. } => {
            // the range's name ("Last 7 days", or "Custom" for texts no quick range has), then from – thru
            let key = format!("{id}#range");
            let from = format!("{id}#from");
            let thru = format!("{id}#thru");
            let current = format!("{}|{}", session.buffer(&from), session.buffer(&thru));
            let label = choices
                .iter()
                .find(|choice| choice.value == current)
                .map_or_else(|| "Custom".to_string(), |choice| choice.label.clone());
            paint.spot(&key, x, y);
            let inner = PERIOD_WIDTH.saturating_sub(4);
            let shown = format!(
                "[{:<inner$} {}]",
                truncate_width(&label, inner),
                paint.theme.glyph(Glyph::DropDown)
            );
            let used = paint.text(
                x,
                y,
                &shown,
                Look::role(Role::Field).focused(focus_key == key.as_str()),
                PERIOD_WIDTH,
            );
            after(paint, used, &key);
            let (at, row, room) = dates_at(width);
            from_thru(paint, at, row, room);
        }
        Widget::DateFind { .. } | Widget::RangeFind { .. } => {
            let half = width.saturating_sub(3) / 2;
            let from = format!("{id}#from");
            let thru = format!("{id}#thru");
            let used = input(paint, session, &from, x, y, half, false, false);
            after(paint, used, &from);
            let thru_x = x + u16::try_from(half + 3).unwrap_or(0);
            paint.text(
                x + u16::try_from(half + 1).unwrap_or(0),
                y,
                "–",
                Look::role(Role::Muted),
                1,
            );
            paint.spot(&thru, thru_x, y);
            let used = input(paint, session, &thru, thru_x, y, half, false, false);
            after(paint, used + usize::from(thru_x - x), &thru);
        }
        Widget::TextArea { editor_type, .. } if editor_type == "md" && session.previewing(id) => {
            // The preview of the source, drawn as markdown-view draws it.
            let room = usize::from(paint.right.saturating_sub(x)).saturating_sub(3);
            let (blocks, _) = crate::markdown::blocks(session.buffer(id));
            let mut lines = Vec::new();
            for block in &blocks {
                let lead = match block.kind.as_str() {
                    "li" => format!(
                        "{}{} ",
                        "  ".repeat(usize::from(block.depth).saturating_sub(1)),
                        block.marker
                    ),
                    "quote" => "│ ".to_string(),
                    _ => String::new(),
                };
                for line in crate::layout::wrap(&format!("{lead}{}", block.text), room) {
                    lines.push((line, block.kind.as_str()));
                }
            }
            // PgUp, PgDn and the wheel scroll the preview.
            let top = session.preview_top(id).min(lines.len().saturating_sub(field.rows));
            for row in 0..field.rows {
                paint.text(
                    x,
                    y + row,
                    area_bar(paint, row, field.rows, top, lines.len()),
                    Look::role(Role::Info),
                    1,
                );
                if let Some((line, kind)) = lines.get(top + row) {
                    paint.text(x + 1, y + row, line, text_look(kind), room);
                }
            }
            paint.text(
                x + u16::try_from(room.saturating_sub(10)).unwrap_or(0),
                y,
                " F4=Source ",
                Look::role(Role::Muted),
                11,
            );
        }
        Widget::TextArea {
            read_only, editor_type, ..
        } => {
            let text = session.buffer(id);
            let lines: Vec<&str> = text.split('\n').collect();
            let focused = focus_key == id.as_str();
            let (cursor_row, cursor_col) = crate::edit::row_col(text, session.cursor(id));
            let room = usize::from(paint.right.saturating_sub(x)).saturating_sub(3);
            // Markdown source is drawn styled (3.8): its text is the value, each character in the look of its part.
            let looks = (editor_type == "md").then(|| crate::markdown::source_looks(text));
            // The lines from the area's top, which follows the cursor; a text longer than the rows scrolls.
            let top = session.area_top(id).min(lines.len().saturating_sub(field.rows));
            let mut line_start: usize = lines.iter().take(top).map(|line| line.chars().count() + 1).sum();
            for shown in 0..field.rows {
                let row = top + shown;
                let line = lines.get(row).copied().unwrap_or("");
                let y = y + shown;
                let bar = area_bar(paint, shown, field.rows, top, lines.len());
                paint.text(x, y, bar, Look::role(Role::Field), 1);
                let look = if *read_only {
                    Look::role(Role::Text)
                } else {
                    Look::role(Role::Field)
                };
                match &looks {
                    Some(looks) => source_line(paint, x + 1, y, line, &looks[line_start.min(looks.len())..], room),
                    None => {
                        paint.text(x + 1, y, &truncate_width(line, room), look, room);
                    }
                }
                if focused {
                    if let Some((from, to)) = session.selection(id) {
                        let mut cx = x + 1;
                        for (at, ch) in line.chars().enumerate() {
                            let width = crate::layout::char_width(ch);
                            if usize::from(cx - x - 1) + width > room {
                                break;
                            }
                            if (from..to).contains(&(line_start + at)) {
                                paint.text(cx, y, &ch.to_string(), Look::role(Role::Selection).underline(), width);
                            }
                            cx += u16::try_from(width).unwrap_or(1);
                        }
                    }
                }
                line_start += line.chars().count() + 1;
                if focused && row == cursor_row {
                    let ch = line.chars().nth(cursor_col).unwrap_or(' ').to_string();
                    let cx = x
                        + 1
                        + u16::try_from(display_width(&line.chars().take(cursor_col).collect::<String>())).unwrap_or(0);
                    paint.text(cx, y, &ch, Look::role(Role::Focus).reverse(), 1);
                }
            }
            // The changed and error marks after the text's room, not over its first column.
            after(paint, room + 1, id);
        }
        Widget::DropDown { options, multiple, .. } => {
            let value = session.buffer(id);
            let label = if *multiple {
                value
                    .split(',')
                    .filter(|part| !part.is_empty())
                    .map(|part| label_of(options, part))
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                label_of(options, value)
            };
            let inner = width.saturating_sub(4);
            let shown = format!(
                "[{:<inner$} {}]",
                truncate_width(&label, inner),
                paint.theme.glyph(Glyph::DropDown)
            );
            let focused = focus_key == id.as_str();
            let used = paint.text(x, y, &shown, Look::role(Role::Field).focused(focused), width);
            after(paint, used, id);
        }
        Widget::Check { options, .. } => {
            let value = session.buffer(id);
            let focused = focus_key == id.as_str();
            let mut col = x;
            for choice in options {
                let on = value.split(',').any(|part| part == choice.value);
                let mark = if on { "[x]" } else { "[ ]" };
                let text = if options.len() == 1 && choice.label.is_empty() {
                    mark.to_string()
                } else {
                    format!("{mark} {}", choice.label)
                };
                let used = paint.text(
                    col,
                    y,
                    &text,
                    Look::role(Role::Field).focused(focused),
                    usize::from(paint.right.saturating_sub(col)),
                );
                col += u16::try_from(used + 2).unwrap_or(0);
            }
            after(paint, usize::from(col - x).saturating_sub(2), id);
        }
        Widget::Radio { options, .. } => {
            let value = session.buffer(id);
            let focused = focus_key == id.as_str();
            let layout = crate::layout::radio_layout(options, width);
            let mut col = x;
            let mut row = y;
            for (choice, lines) in options.iter().zip(layout.labels) {
                let on = choice.value == value;
                let dot = if paint.theme.ascii { "*" } else { "•" };
                for (at, line) in lines.iter().enumerate() {
                    let text = if at == 0 {
                        format!("({}) {line}", if on { dot } else { " " })
                    } else {
                        format!("    {line}")
                    };
                    let used = paint.text(
                        col,
                        row + at,
                        &text,
                        Look::role(Role::Field).focused(focused && on),
                        width.saturating_sub(usize::from(col - x)),
                    );
                    if !layout.stacked {
                        col += u16::try_from(used + 2).unwrap_or(0);
                    }
                }
                if layout.stacked {
                    row += lines.len();
                }
            }
        }
        Widget::Display { text, .. } => {
            // the field's own cell, as the layout counted its rows: in a row of fields a long value wrapped to the
            // screen's edge ran into the next field's label (ACC-UI-007)
            let room = usize::from(paint.right.saturating_sub(x)).min(field.value_width.max(1));
            let text = session.shown_text(id).unwrap_or(text);
            for (at, line) in crate::layout::wrap(text, room).iter().enumerate().take(field.rows) {
                paint.text(x, y + at, line, Look::role(Role::Text), room);
            }
        }
        Widget::Editable { text, .. } => {
            // Click to edit: the value, underlined as something to act on; Enter edits it.
            let room = usize::from(paint.right.saturating_sub(x));
            let shown = if text.is_empty() { "(click to edit)" } else { text };
            let focused = focus_key == id.as_str();
            paint.text(x, y, shown, Look::role(Role::Text).underline().focused(focused), room);
        }
        Widget::Label { text, style } => {
            paint.text(x, y, text, text_look(style), usize::from(paint.right.saturating_sub(x)));
        }
        Widget::Image { alt, .. } => {
            let text = format!("{} {alt}", paint.theme.glyph(Glyph::Image));
            paint.text(
                x,
                y,
                &text,
                Look::role(Role::Muted),
                usize::from(paint.right.saturating_sub(x)),
            );
        }
        Widget::File { .. } => {
            paint.text(
                x,
                y,
                "[ choose… ]  upload in the browser",
                Look::role(Role::Muted),
                usize::from(paint.right.saturating_sub(x)),
            );
        }
        Widget::Hidden { .. } | Widget::Submit { .. } | Widget::Reset { .. } => {}
    }
}

pub fn label_of(options: &[crate::model::Choice], value: &str) -> String {
    options
        .iter()
        .find(|choice| choice.value == value)
        .map_or_else(|| value.to_string(), |choice| choice.label.clone())
}

/// `[value____]` in the field color; focused, reverse video with the cursor cell marked. A number is right-aligned and
/// a password shows dots. Returns the columns used.
#[expect(clippy::too_many_arguments)]
fn input(
    paint: &mut Painter,
    session: &Session,
    key: &str,
    x: u16,
    y: usize,
    width: usize,
    right: bool,
    secret: bool,
) -> usize {
    let inner = width.saturating_sub(2).max(1);
    let raw = session.buffer(key);
    let text: String = if secret {
        let dot = if paint.theme.ascii { '*' } else { '•' };
        std::iter::repeat_n(dot, raw.chars().count()).collect()
    } else {
        raw.to_string()
    };
    let focused = session.focus_id() == key;
    let chars: Vec<char> = text.chars().collect();
    let cursor = session.cursor(key).min(chars.len());
    // Keep the cursor inside the field: drop columns from the left until the text before it, and the cursor cell, fit.
    let mut start = 0;
    if focused {
        let width_of = |from: usize| {
            chars[from..cursor]
                .iter()
                .map(|ch| crate::layout::char_width(*ch))
                .sum::<usize>()
                + 1
        };
        while start < cursor && width_of(start) > inner {
            start += 1;
        }
    }
    let visible: String = chars[start..].iter().collect();
    let shown = truncate_width(&visible, inner);
    let pad = inner.saturating_sub(display_width(&shown));
    let body = if right && !focused {
        format!("{}{shown}", " ".repeat(pad))
    } else {
        format!("{shown}{}", "_".repeat(pad))
    };
    let look = Look::role(Role::Field).focused(focused);
    paint.text(x, y, "[", look, 1);
    paint.text(x + 1, y, &body, look, inner);
    paint.text(x + 1 + u16::try_from(inner).unwrap_or(0), y, "]", look, 1);
    if focused {
        // The selection: in the selection color, underlined and not reversed, inside the reversed field.
        if let Some((from, to)) = session.selection(key) {
            let mut cx = x + 1;
            for (at, ch) in chars.iter().enumerate().skip(start) {
                let width = crate::layout::char_width(*ch);
                if usize::from(cx - x) + width > inner {
                    break;
                }
                if (from..to).contains(&at) {
                    paint.text(cx, y, &ch.to_string(), Look::role(Role::Selection).underline(), width);
                }
                cx += u16::try_from(width).unwrap_or(1);
            }
        }
        // The cursor cell: the focus color, not reversed, inside the reversed field.
        let before: String = chars[start..cursor].iter().collect();
        let cx = x + 1 + u16::try_from(display_width(&before)).unwrap_or(0);
        let under = chars.get(cursor).map_or_else(|| " ".to_string(), char::to_string);
        if usize::from(cx - x) <= inner {
            paint.text(cx, y, &under, Look::role(Role::Focus), 1);
        }
    }
    inner + 2
}

/// One line of Markdown source in runs of the same look: headings bold in the primary color, strong bold, emphasis
/// italic, code in the info color, links underlined, quotes and markers muted.
/// The left bar of a text area's row: `▲` on the first row with lines above, `▼` on the last with lines below.
fn area_bar(paint: &Painter, shown: usize, rows: usize, top: usize, lines: usize) -> &'static str {
    let ascii = paint.theme.ascii;
    if shown == 0 && top > 0 {
        if ascii {
            "^"
        } else {
            "▲"
        }
    } else if shown + 1 == rows && top + rows < lines {
        if ascii {
            "v"
        } else {
            "▼"
        }
    } else if ascii {
        "|"
    } else {
        "│"
    }
}

fn source_line(paint: &mut Painter, x: u16, y: usize, line: &str, looks: &[crate::markdown::SourceLook], room: usize) {
    let look_of = |part: &crate::markdown::SourceLook| {
        let mut look = if part.marker || part.quote {
            Look::role(Role::Muted)
        } else if part.code {
            Look::role(Role::Info)
        } else if part.heading || part.link {
            Look::role(Role::Primary)
        } else {
            Look::role(Role::Field)
        };
        if part.heading || part.strong {
            look = look.bold();
        }
        if part.emphasis {
            look = look.italic();
        }
        if part.link && !part.marker {
            look = look.underline();
        }
        look
    };
    let mut col = 0;
    let mut run = String::new();
    let mut current: Option<crate::markdown::SourceLook> = None;
    let flush = |paint: &mut Painter, run: &mut String, part: Option<crate::markdown::SourceLook>, col: &mut usize| {
        if let Some(part) = part.filter(|_| !run.is_empty()) {
            let left = room.saturating_sub(*col);
            *col += paint.text(x + u16::try_from(*col).unwrap_or(0), y, run, look_of(&part), left);
        }
        run.clear();
    };
    for (at, ch) in line.chars().enumerate() {
        let part = looks.get(at).copied().unwrap_or_default();
        if current != Some(part) {
            flush(paint, &mut run, current, &mut col);
            current = Some(part);
        }
        run.push(ch);
    }
    flush(paint, &mut run, current, &mut col);
}

/// Links and buttons on one line, two columns apart.
fn draw_inline(paint: &mut Painter, session: &Session, items: &[Inline], x: u16, y: usize) {
    let mut col = x;
    for item in items {
        let focused = session.focus_id() == item.id();
        let number = session
            .link_number(item.id())
            .map(|n| format!("[{n}]"))
            .unwrap_or_default();
        let (text, look) = match item {
            Inline::Link {
                text,
                btn_type,
                button,
                checked,
                ..
            } => {
                let text = if *checked {
                    format!("{} {text}", paint.theme.glyph(Glyph::Done))
                } else {
                    text.clone()
                };
                if btn_type == "image" {
                    (
                        format!("{number}{} {text}", paint.theme.glyph(Glyph::Image)),
                        Look::role(Role::Primary).underline(),
                    )
                } else if *button {
                    // A button with no type is a plain one, as in the browser, and a primary one is bold too: among
                    // links drawn as tabs (Product 360's), the current tab is the one marked primary, and it stands
                    // out without color.
                    let look = Look::role(Role::of_type(btn_type).unwrap_or(Role::Secondary));
                    let look = if btn_type == "primary" { look.bold() } else { look };
                    (format!("{number}[ {text} ]"), look)
                } else {
                    (format!("{number}{text}"), Look::role(Role::Primary).underline())
                }
            }
            Inline::Menu { text, .. } => (
                format!("[ {text} {} ]", paint.theme.glyph(Glyph::DropDown)),
                Look::role(Role::Secondary),
            ),
            Inline::Button { id, text, primary } => {
                let dirty = session
                    .index()
                    .form_of(id)
                    .is_some_and(|form| session.form_dirty(&form.id));
                if *primary {
                    // Dim while the form is unchanged, strong once a field changes (the outline-until-changed rule).
                    let look = if dirty {
                        Look::role(Role::Primary).bold()
                    } else {
                        Look::role(Role::Primary).dim()
                    };
                    (format!("< {text} >"), look)
                } else {
                    (format!("[ {text} ]"), Look::role(Role::Secondary))
                }
            }
            Inline::Dialog { text, .. } => (format!("{number}[ {text}… ]"), Look::role(Role::Secondary)),
            Inline::Unavailable { text, .. } => (format!("[ {text} ]"), Look::role(Role::Muted).dim()),
        };
        paint.spot(item.id(), col, y);
        let url = match item {
            Inline::Link { id, .. } => session
                .index()
                .links
                .get(id)
                .map(|link| link.url.clone())
                .unwrap_or_default(),
            _ => String::new(),
        };
        let room = usize::from(paint.right.saturating_sub(col));
        let used = paint.target(Target::Focus(item.id().to_string()), |paint| {
            if super::paint::safe_link(&url) {
                paint.link_text(col, y, &text, look.focused(focused), room, &url)
            } else {
                paint.text(col, y, &text, look.focused(focused), room)
            }
        });
        col = col.saturating_add(u16::try_from(used + 2).unwrap_or(u16::MAX));
    }
}

/// A list: header with sort marks, rule, rows with the current row's `▌` and the selection column, the first column
/// fixed while the rest scroll sideways, and the paging footer.
fn draw_list(paint: &mut Painter, session: &Session, laid: &LaidList, x: u16, y: usize) {
    let Some(list) = session.list(&laid.id) else {
        return;
    };
    let focused = session.focus_id() == laid.id;
    let current = session.row_at(&laid.id);
    let selected = session.selected(&laid.id);
    let room = usize::from(paint.right.saturating_sub(x));
    let scroll = session.hscroll(&laid.id).min(laid.columns.len().saturating_sub(1));
    // The columns shown: the first, then from the scrolled one on, a last one too wide shortened to the room left.
    let gutter = 2 + if laid.selection { 4 } else { 0 };
    let fits = laid.drawn(scroll, room);
    let used = gutter + fits.iter().map(|(_, width)| width + 1).sum::<usize>();
    let more_right = fits
        .last()
        .is_some_and(|(last, width)| *last + 1 < laid.columns.len() || *width < laid.columns[*last].width);
    // the records: the show-total row is not one
    let records = list.rows.iter().filter(|row| !row.total).count();
    let total = if list.paging.count > 0 {
        list.paging.count as usize
    } else {
        records
    };
    // Header.
    let order = session.order_by();
    let mut col = x + u16::try_from(gutter).unwrap_or(0);
    for (at, width) in fits.iter().filter(|_| laid.header) {
        let column = LaidCol {
            width: *width,
            ..laid.columns[*at].clone()
        };
        let column = &column;
        let source = &list.columns[*at];
        let mut title = column.title.clone();
        if !source.order_by.is_empty() {
            let bare = source.order_by.trim_start_matches('^');
            if order.trim_start_matches('^') == bare {
                title.push_str(paint.theme.glyph(Glyph::Up));
            } else if order
                .strip_prefix('-')
                .is_some_and(|name| name.trim_start_matches('^') == bare)
            {
                title.push_str(paint.theme.glyph(Glyph::Down));
            }
        }
        let text = fit(&title, column.width, column.right);
        paint.text(col, y, &text, Look::role(Role::Text).bold(), column.width);
        if !source.order_by.is_empty() {
            paint.canvas_area(
                col,
                y,
                column.width,
                1,
                Target::ListSort {
                    list: laid.id.clone(),
                    column: *at,
                },
            );
        }
        col += u16::try_from(column.width + 1).unwrap_or(0);
    }
    if laid.header && scroll > 0 {
        paint.text(x, y, paint.theme.glyph(Glyph::ScrollLeft), Look::role(Role::Muted), 1);
    }
    if laid.header && more_right {
        let edge = x + u16::try_from(room.saturating_sub(1)).unwrap_or(0);
        paint.text(
            edge,
            y,
            paint.theme.glyph(Glyph::ScrollRight),
            Look::role(Role::Muted),
            1,
        );
    }
    let rule_width = used.min(room);
    if laid.header {
        paint.text(
            x,
            y + 1,
            &paint.theme.glyph(Glyph::Rule).repeat(rule_width),
            Look::role(Role::Border),
            rule_width,
        );
    }
    let body = y + laid.header_rows();
    // Rows: a row takes the lines of its tallest cell, as a column that stacks several fields draws them under each other.
    if list.rows.is_empty() {
        paint.text(x + 2, body, "No rows match", Look::role(Role::Muted).italic(), room);
    }
    let here = session.nav().location().path;
    for (at, row) in list.rows.iter().enumerate() {
        let row_y = body + laid.row_top(at);
        let height = laid.heights.get(at).copied().unwrap_or(1);
        let is_current = focused && at == current;
        paint.canvas_area(
            x,
            row_y,
            used.min(room),
            height,
            Target::ListRow {
                list: laid.id.clone(),
                row: at,
            },
        );
        if is_current {
            for line in 0..height {
                paint.text(
                    x,
                    row_y + line,
                    paint.theme.glyph(Glyph::Row),
                    Look::role(Role::Primary).bold(),
                    1,
                );
            }
        }
        let mut col = x + 2;
        // the show-total row: no checkbox, its values bold
        if laid.selection && row.total {
            col += 4;
        } else if laid.selection {
            let id = if row.select_id.is_empty() {
                &row.id
            } else {
                &row.select_id
            };
            let on = selected.is_some_and(|set| set.contains(id));
            paint.text(col, row_y, if on { "[x]" } else { "[ ]" }, Look::role(Role::Field), 3);
            paint.canvas_area(
                col,
                row_y,
                3,
                1,
                Target::ListSelect {
                    list: laid.id.clone(),
                    row: at,
                },
            );
            col += 4;
        }
        for (column_at, width) in &fits {
            let column = &laid.columns[*column_at];
            let width = *width;
            if let Some(cell) = row.cells.get(*column_at) {
                for (line, parts) in cell.lines().into_iter().enumerate().take(height) {
                    // the parts of a line side by side (a cell's row actions), a space apart; one part fills the column
                    let mut part_x = col;
                    let mut left = width;
                    let alone = parts.len() == 1;
                    for part in parts {
                        if left == 0 {
                            break;
                        }
                        let (text, look) = cell_part(paint, session, part);
                        let look = if is_current { look.on(Role::Selection) } else { look };
                        let look = if row.total { look.bold() } else { look };
                        // A link of a cell is its own target over the row's: a click follows that link. The first
                        // column of a row with a link of its own is that link (the record, as the browser's first
                        // column).
                        let link = match part {
                            Cell::Node(node) => match node.as_ref() {
                                Node::Link { id, .. } => Some(id.clone()),
                                _ => None,
                            },
                            _ if *column_at == 0 && crate::link::row_link_target(row, &here).is_some() => {
                                Some(String::new())
                            }
                            _ => None,
                        };
                        let shown = if alone {
                            fit(&text, width, column.right)
                        } else {
                            truncate_width(&text, left)
                        };
                        let span = if alone { width } else { display_width(&shown) };
                        let draw = |paint: &mut Painter| paint.text(part_x, row_y + line, &shown, look, span);
                        match link {
                            Some(link) => {
                                paint.target(
                                    Target::RowLink {
                                        list: laid.id.clone(),
                                        row: at,
                                        link,
                                    },
                                    draw,
                                );
                            }
                            None => {
                                draw(paint);
                            }
                        }
                        let step = (span + 1).min(left);
                        part_x += u16::try_from(step).unwrap_or(0);
                        left -= step;
                    }
                }
            }
            col += u16::try_from(width + 1).unwrap_or(0);
        }
    }
    // Footer: `Rows 21–40 of 312 · Page 2/16`.
    let footer_y = body + laid.body_rows().max(1);
    let page = session.page_index(&laid.id) + 1;
    let pages = session.page_count(&laid.id);
    let low = list
        .paging
        .range_low
        .map_or_else(|| (page - 1) * list.paging.size.max(1) as usize + 1, |low| low as usize);
    let high = list
        .paging
        .range_high
        .map_or(low + records.saturating_sub(1), |high| high as usize);
    let footer = if records == 0 {
        format!("Rows 0 of {total}")
    } else {
        format!("Rows {low}–{high} of {total} · Page {page}/{pages}")
    };
    paint.text(x + 2, footer_y, &footer, Look::role(Role::Muted), room);
    if let Some(find) = filter_summary(session, list) {
        let col = x + 2 + u16::try_from(display_width(&footer) + 3).unwrap_or(0);
        paint.text(
            col,
            footer_y,
            &find,
            Look::role(Role::Info),
            room.saturating_sub(usize::from(col - x)),
        );
    }
}

/// `Status = Approved` for each header field with a value, as qvt's filter summary: a drop-down's, radio's or check's
/// value by its option's label (each of several values), not its id.
pub(crate) fn filter_summary(session: &Session, list: &crate::model::FormList) -> Option<String> {
    let mut parts = Vec::new();
    crate::model::walk(&list.header_fields, &mut |node| {
        if let Node::Field { id, title, w, .. } = node {
            let value = session.buffer(id);
            let from = session.buffer(&format!("{id}#from"));
            let thru = session.buffer(&format!("{id}#thru"));
            let period = format!("{id}#period");
            let chosen = session.buffer(&period);
            if !chosen.is_empty() {
                parts.push(format!(
                    "{title} {}",
                    label_of(session.index().choices(&period), chosen)
                ));
            } else if !value.is_empty() {
                let shown = match w {
                    Widget::DropDown { .. } | Widget::Radio { .. } | Widget::Check { .. } => {
                        let choices = session.index().choices(id);
                        if choices.iter().any(|choice| choice.value == value) {
                            label_of(choices, value)
                        } else {
                            value
                                .split(',')
                                .map(|part| label_of(choices, part.trim()))
                                .collect::<Vec<_>>()
                                .join(", ")
                        }
                    }
                    _ => value.to_string(),
                };
                parts.push(format!("{title} = {shown}"));
            } else if !from.is_empty() || !thru.is_empty() {
                parts.push(format!("{title} {from}–{thru}"));
            }
        }
    });
    (!parts.is_empty()).then(|| format!("Find: {}", parts.join(", ")))
}

/// The columns of a date period's period choice, "[Last 30 Days  ▾]".
const PERIOD_WIDTH: usize = 18;

/// A part of a list cell as drawn: a link with its number, a field of a row form with its current value and marks, or
/// text.
fn cell_part(paint: &Painter, session: &Session, part: &Cell) -> (String, Look) {
    let text_look = Look::role(Role::Text);
    let Cell::Node(node) = part else {
        return (part.text().to_string(), text_look);
    };
    match node.as_ref() {
        Node::Link { id, text, .. } => {
            let number = session.link_number(id).map(|n| format!("[{n}]")).unwrap_or_default();
            (format!("{number}{text}"), Look::role(Role::Primary).underline())
        }
        // a cell's text is plain whatever its style, in its tone when it has one (a status-chip's color)
        Node::Text { text, tone, .. } => (text.clone(), Role::of_tone(tone).map_or(text_look, Look::role)),
        Node::DynamicDialog { button, title, .. } | Node::Dialog { button, title, .. } => {
            let text = if button.is_empty() { title } else { button };
            (format!("[ {text}… ]"), Look::role(Role::Secondary))
        }
        Node::Field { id, w, .. } => {
            let value = session.buffer(id);
            let shown = match w {
                Widget::DropDown { .. } | Widget::Radio { .. } => label_of(session.index().choices(id), value),
                Widget::Check { options, .. } => {
                    let on = options
                        .iter()
                        .any(|choice| value.split(',').any(|part| part == choice.value));
                    if on { "[x]" } else { "[ ]" }.to_string()
                }
                Widget::Submit { text, .. } | Widget::Reset { text } => format!("[ {text} ]"),
                Widget::Display { text, .. } => session.shown_text(id).unwrap_or(text).to_string(),
                Widget::Editable { text, .. } | Widget::Label { text, .. } => text.clone(),
                _ => value.to_string(),
            };
            let mut marks = String::new();
            if session.is_dirty(id) {
                marks.push_str(paint.theme.glyph(Glyph::Changed));
            }
            if session.mark(id).is_some() {
                marks.push_str(paint.theme.glyph(Glyph::Error));
            }
            let look = if w.is_display() {
                text_look
            } else if session.mark(id).is_some() {
                Look::role(Role::Negative)
            } else if session.is_dirty(id) {
                Look::role(Role::Changed)
            } else {
                Look::role(Role::Field)
            };
            (format!("{shown}{marks}"), look)
        }
        _ => (part.text().to_string(), text_look),
    }
}

/// A tree's rows: `▾` an open node, `▸` a closed one, `·` a leaf, the current row reversed while the tree has focus.
fn draw_tree(paint: &mut Painter, session: &Session, tree: &LaidTree, x: u16, y: usize) {
    let room = usize::from(paint.right.saturating_sub(x));
    if tree.rows.is_empty() {
        paint.text(x, y, "Loading…", Look::role(Role::Muted).italic(), room);
        return;
    }
    let focused = session.focus_id() == tree.id;
    let at = session.tree(&tree.id).map_or(0, |state| state.at);
    for (index, row) in tree.rows.iter().enumerate() {
        let mark = match row.mark {
            TreeMark::Open => paint.theme.glyph(Glyph::Open),
            TreeMark::Closed => paint.theme.glyph(Glyph::Closed),
            TreeMark::Leaf => paint.theme.glyph(Glyph::Leaf),
            TreeMark::Loading => paint.theme.glyph(Glyph::Ellipsis),
        };
        let text = format!("{}{mark} {}", "  ".repeat(row.depth), row.text);
        let look = if row.url.is_empty() {
            Look::role(Role::Text)
        } else {
            Look::role(Role::Primary).underline()
        };
        paint.target(
            Target::TreeRow {
                tree: tree.id.clone(),
                row: index,
            },
            |paint| paint.text(x, y + index, &text, look.focused(focused && index == at), room),
        );
    }
}

/// `✓ Placed ─ ● Approved ─ ○ Shipped`: the stages, done, current and to come, or the status alone.
fn draw_status(paint: &mut Painter, status: &LaidStatus, x: u16, y: usize) {
    let room = usize::from(paint.right.saturating_sub(x));
    let mut col = x;
    if !status.text.is_empty() && (status.stages.is_empty() || status.text.starts_with("Step")) {
        let used = paint.text(col, y, &status.text, Look::role(Role::Text).bold(), room);
        col += u16::try_from(used + 2).unwrap_or(0);
    }
    for (at, stage) in status.stages.iter().enumerate() {
        if at > 0 {
            let rule = format!(" {} ", paint.theme.glyph(Glyph::Rule));
            col += u16::try_from(paint.text(col, y, &rule, Look::role(Role::Border), 3)).unwrap_or(0);
        }
        let (glyph, look) = match stage.state.as_str() {
            "done" => (Glyph::Done, Look::role(Role::Muted)),
            "current" => (Glyph::Current, Look::role(Role::Primary).bold()),
            _ => (Glyph::Todo, Look::role(Role::Muted)),
        };
        let text = format!("{} {}", paint.theme.glyph(glyph), stage.label);
        let left = room.saturating_sub(usize::from(col - x));
        col += u16::try_from(paint.text(col, y, &text, look, left)).unwrap_or(0);
    }
}

/// A component's line: its spans in their roles; a reversed span shows the component's choice while it has focus.
fn draw_line(paint: &mut Painter, line: &Line, x: u16, y: usize, focused: bool) {
    let mut col = x;
    for span in line {
        let mut look = Look::role(span.role).colors(span.color, span.fill);
        if span.bold {
            look = look.bold();
        }
        if span.underline {
            look = look.underline();
        }
        if span.italic {
            look = look.italic();
        }
        if span.reverse && focused {
            look = look.reverse();
        } else if span.reverse {
            look = look.underline();
        }
        let left = usize::from(paint.right.saturating_sub(col));
        if left == 0 {
            break;
        }
        col += u16::try_from(paint.text(col, y, &span.text, look, left)).unwrap_or(0);
    }
}

fn fit(text: &str, width: usize, right: bool) -> String {
    let shown = truncate_width(text, width);
    let pad = width.saturating_sub(display_width(&shown));
    if right {
        format!("{}{shown}", " ".repeat(pad))
    } else {
        format!("{shown}{}", " ".repeat(pad))
    }
}
