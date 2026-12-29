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

//! The Assist pane drawn: a 48-column right column while the canvas beside it stays md (168 columns with the app drawer
//! hidden, 194 with it), else over the canvas while it has the keys. From the top: the title, the thread (messages, step
//! rows, done lines, the canvas line), the cards waiting for the user, the status line and the composer.

use revue::layout::Rect;

use super::state::{Row, RowKind};
use super::{plan, tool, Area, Card, PANE_WIDTH};
use crate::layout::{display_width, truncate_width, wrap, Breakpoints};
use crate::session::Session;
use crate::theme::{Glyph, Role};
use crate::ui::paint::{Look, Painter};

/// Where the pane goes: its first column and width, and whether it docks beside the canvas.
pub struct PaneAt {
    pub x: u16,
    pub width: u16,
    pub docked: bool,
}

/// The pane on a terminal `width` wide, or None when it does not show. It docks while the canvas left beside it is md,
/// with the app drawer when the user keeps the drawer open; otherwise it covers the canvas's right side while it has
/// the keys (all of it below 80 columns).
pub fn place(session: &Session, width: u16, breakpoints: &Breakpoints) -> Option<PaneAt> {
    let assist = session.assist();
    if !assist.open {
        return None;
    }
    let room = width.saturating_sub(PANE_WIDTH);
    let drawer = if session.drawer_choice() == Some(true) {
        breakpoints.drawer
    } else {
        0
    };
    if room >= breakpoints.md + drawer {
        return Some(PaneAt {
            x: room,
            width: PANE_WIDTH,
            docked: true,
        });
    }
    if !assist.focused {
        return None;
    }
    let pane = if width < breakpoints.sm {
        width
    } else {
        PANE_WIDTH.min(width)
    };
    Some(PaneAt {
        x: width - pane,
        width: pane,
        docked: false,
    })
}

/// The key line while the pane has the keys.
pub fn key_line(session: &Session) -> String {
    match session.assist().area {
        Area::Composer if session.assist().thread.opened_from.is_some() => {
            " Enter=Back  Tab=Next  F2=Close  Esc=Screen"
        }
        Area::Composer if !session.assist().modes().is_empty() => {
            " Enter=Send  Shift+Tab=Mode  F4=Lines  Tab=Next  Alt+X=Stop  F10=Assist  F2=Close  Esc=Screen"
        }
        Area::Composer => " Enter=Send  F4=Lines  Tab=Next  Alt+X=Stop  F10=Assist  F2=Close  Esc=Screen",
        Area::Cards if matches!(session.assist().card(), Some(Card::Worker(_))) => {
            " Enter=Choose  o=Open  s=Stop  Up/Down=Card  Tab=Next  F10=Assist  Esc=Screen"
        }
        Area::Cards => " Enter=Review  Up/Down=Card  Tab=Next  o=Canvas  F10=Assist  Esc=Screen",
        Area::Transcript => " Up/Down/PgUp/PgDn=Scroll  Tab=Next  o=Canvas  F10=Assist  Esc=Screen",
    }
    .to_string()
}

/// Draw the pane in rows `top..bottom`.
pub fn pane(paint: &mut Painter, session: &Session, at: &PaneAt, top: u16, bottom: u16) {
    let (left, right) = (paint.left, paint.right);
    paint.left = 0;
    paint.right = at.x + at.width;
    let height = bottom.saturating_sub(top);
    paint.clear(Rect::new(at.x, top, at.width, height));
    let side = if paint.theme.ascii { "|" } else { "│" };
    for row in top..bottom {
        paint.fixed(at.x, row, side, Look::role(Role::Border), 1);
    }
    let x = at.x + 2;
    let room = usize::from(at.width.saturating_sub(3));
    if height >= 6 && room >= 10 {
        draw_body(paint, session, x, room, top, bottom);
    }
    paint.left = left;
    paint.right = right;
}

fn draw_body(paint: &mut Painter, session: &Session, x: u16, room: usize, top: u16, bottom: u16) {
    let assist = session.assist();
    let thread = &assist.thread;
    let focused = session.assist_focused();
    // the title
    let title = if thread.title.is_empty() {
        "New conversation"
    } else {
        thread.title.as_str()
    };
    let name = assist.agent_name();
    let used = paint.fixed(x, top, &name, Look::role(Role::Primary).bold(), room);
    paint.fixed(
        x + u16::try_from(used).unwrap_or(0),
        top,
        &format!(" · {}{title}", if assist.private().on { "Private · " } else { "" }),
        Look::role(Role::Muted),
        room.saturating_sub(used),
    );
    let rule = paint.theme.glyph(Glyph::Rule).repeat(room);
    paint.fixed(x, top + 1, &rule, Look::role(Role::Border), room);
    // the composer and the status line
    let composer_row = bottom - 1;
    let on_composer = focused && assist.area == Area::Composer;
    let crumb = paint.theme.glyph(Glyph::Crumb);
    // the mode by its name, its color beside it
    let mode = (!assist.modes().is_empty()).then(|| {
        let role = match thread.mode() {
            plan::PLAN => Role::Info,
            plan::AUTO => Role::Warning,
            _ => Role::Muted,
        };
        (plan::label(thread.mode(), assist.for_assist()), role)
    });
    let mark = mode.map_or_else(|| format!("{crumb} "), |(name, _)| format!("{name} {crumb} "));
    let field = Look::role(Role::Field).focused(on_composer);
    paint.fill_row(x, composer_row, room, field);
    paint.fixed(x, composer_row, &mark, field, room);
    if let Some((name, role)) = mode {
        paint.fixed(x, composer_row, name, Look::role(role).bold(), room);
    }
    let inner = room.saturating_sub(display_width(&mark));
    let text_x = x + u16::try_from(display_width(&mark)).unwrap_or(2);
    if thread.opened_from.is_some() {
        let says = "A worker's thread, to read. Enter goes back";
        paint.fixed(text_x, composer_row, says, Look::role(Role::Muted), inner);
    } else if assist.composer.is_empty() && !on_composer {
        paint.fixed(
            text_x,
            composer_row,
            &format!("Ask {name} (F2)"),
            Look::role(Role::Muted),
            inner,
        );
    } else {
        // the end of a long message, the cursor shown
        let chars: Vec<char> = assist.composer.chars().collect();
        let cursor = assist.cursor.min(chars.len());
        let mut start = 0;
        while start < cursor && display_width(&chars[start..cursor].iter().collect::<String>()) + 1 > inner {
            start += 1;
        }
        let shown: String = chars[start..].iter().collect();
        paint.fixed(text_x, composer_row, &truncate_width(&shown, inner), field, inner);
        if on_composer {
            let before: String = chars[start..cursor].iter().collect();
            let cx = text_x + u16::try_from(display_width(&before)).unwrap_or(0);
            let under = chars.get(cursor).map_or_else(|| " ".to_string(), char::to_string);
            paint.fixed(cx, composer_row, &under, Look::role(Role::Focus), 1);
        }
    }
    let status_row = composer_row - 1;
    let (status, look) = match &assist.bootstrap {
        Some(boot) if !boot.enabled => (boot.reason.clone(), Look::role(Role::Negative)),
        _ if assist.has_no_agent() => (super::NO_AGENT.to_string(), Look::role(Role::Negative)),
        _ if assist.composer.starts_with("/doc") => (
            r#"/document {"kind":"board","wikiPageId":"…"}"#.to_string(),
            Look::role(Role::Muted),
        ),
        _ if assist.composer.starts_with("/file") || assist.composer.starts_with("/cite") => (
            "/files [search] · /file DRIVE PATH · /cite REF".to_string(),
            Look::role(Role::Muted),
        ),
        _ if assist.composer.starts_with('/') && !assist.composer.contains(char::is_whitespace) => {
            (plan::help(assist.modes()), Look::role(Role::Muted))
        }
        _ if !thread.owner.following && !thread.owner.client_id.is_empty() && thread.active_run.is_some() => {
            ("Following in another window".to_string(), Look::role(Role::Muted))
        }
        _ if !assist.documents.is_empty() => (
            format!("{} attached · /files · {}", assist.documents.len(), thread.status()),
            Look::role(Role::Info),
        ),
        _ => (thread.status(), Look::role(Role::Info)),
    };
    paint.fixed(x, status_row, &truncate_width(&status, room), look, room);
    // the cards, above the status line, at most half the pane
    let thread_top = top + 2;
    let mut cards = card_lines(session, room);
    let most = usize::from(status_row.saturating_sub(thread_top)) / 2;
    if cards.len() > most {
        let focus = cards.iter().position(|line| line.focused).unwrap_or(0);
        let start = focus.min(cards.len() - most);
        cards = cards.into_iter().skip(start).take(most).collect();
    }
    let cards_top = status_row - u16::try_from(cards.len()).unwrap_or(0);
    for (at, line) in cards.iter().enumerate() {
        let row = cards_top + u16::try_from(at).unwrap_or(0);
        paint.fixed(x, row, &line.text, line.look, room);
    }
    // the thread, its end at the bottom, scrolled up in the transcript
    let lines = thread_lines(&thread.rows(), room);
    let shown = usize::from(cards_top.saturating_sub(thread_top));
    if lines.is_empty() && shown > 0 {
        let hint = format!("Ask about this screen, or tell {name} what to do.");
        for (at, line) in wrap(&hint, room).iter().enumerate().take(shown) {
            let row = thread_top + u16::try_from(at).unwrap_or(0);
            paint.fixed(x, row, line, Look::role(Role::Muted), room);
        }
        return;
    }
    let scroll = assist.scroll.min(lines.len().saturating_sub(shown));
    let end = lines.len() - scroll;
    let start = end.saturating_sub(shown);
    for (at, (line, look)) in lines[start..end].iter().enumerate() {
        let row = thread_top + u16::try_from(at).unwrap_or(0);
        paint.fixed(x, row, line, *look, room);
    }
    if start > 0 && focused && assist.area == Area::Transcript {
        let up = paint.theme.glyph(Glyph::Up);
        paint.fixed(
            x + u16::try_from(room).unwrap_or(1) - 1,
            thread_top,
            up,
            Look::role(Role::Muted),
            1,
        );
    }
}

/// The thread's rows wrapped to the pane: each paragraph of a message on its own lines, a blank line before each
/// message of the user's but the first.
fn thread_lines(rows: &[Row], room: usize) -> Vec<(String, Look)> {
    let mut lines = Vec::new();
    for row in rows {
        let look = match row.kind {
            RowKind::User => Look::role(Role::Text).bold(),
            RowKind::Assistant => Look::role(Role::Text),
            RowKind::Step => Look::role(Role::Muted),
            RowKind::StepFailed | RowKind::Error => Look::role(Role::Negative),
            RowKind::Note | RowKind::Canvas => Look::role(Role::Info),
            RowKind::Done => Look::role(Role::Positive),
        };
        if row.kind == RowKind::User && !lines.is_empty() {
            lines.push((String::new(), look));
        }
        for paragraph in row.text.split('\n') {
            if paragraph.trim().is_empty() {
                lines.push((String::new(), look));
                continue;
            }
            lines.extend(wrap(paragraph, room).into_iter().map(|line| (line, look)));
        }
    }
    lines
}

/// A line of a waiting card.
struct CardLine {
    text: String,
    look: Look,
    /// The line is of the focused card.
    focused: bool,
}

/// The cards waiting, as lines.
fn card_lines(session: &Session, room: usize) -> Vec<CardLine> {
    let assist = session.assist();
    let thread = &assist.thread;
    let on_cards = session.assist_focused() && assist.area == Area::Cards;
    let current = assist.card();
    let mut lines = Vec::new();
    for card in assist.cards() {
        let focused = on_cards && current == Some(card);
        let mut push = |text: &str, look: Look| {
            for text in wrap(text, room) {
                lines.push(CardLine { text, look, focused });
            }
        };
        push("", Look::default());
        match card {
            Card::Approval(at) => {
                let card = &thread.approvals[at];
                if let Some(plan) = &card.plan {
                    push(
                        &format!("! {}", card.summary),
                        Look::role(Role::Warning).bold().focused(focused),
                    );
                    for line in plan.lines() {
                        push(&line, Look::role(Role::Text));
                    }
                    if !card.hidden.is_empty() {
                        push(&format!("! {}", card.hidden), Look::role(Role::Warning));
                    }
                    for choice in plan::choices(assist.for_assist(), plan.next.iter().any(|mode| mode == plan::AUTO)) {
                        push(&format!("[ {choice} ]"), Look::role(Role::Primary));
                    }
                    continue;
                }
                let kind = if card.classification.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", card.classification)
                };
                let of = thread
                    .worker_of(&card.run_id)
                    .map(|task| format!(" · for {}", task.title))
                    .unwrap_or_default();
                push(
                    &format!("! Approval{kind}{of}"),
                    Look::role(Role::Warning).bold().focused(focused),
                );
                push(&card.summary, Look::role(Role::Text));
                if !card.hidden.is_empty() {
                    push(&format!("! {}", card.hidden), Look::role(Role::Warning));
                }
                let shown = (session.path(), session.parameters());
                let (told, details) = tool::card_lines(card.tool.as_ref(), &card.changes, &assist.agent_name(), shown);
                for line in told {
                    push(&line, Look::role(Role::Changed));
                }
                if !details.is_empty() {
                    push("> Details: Enter, then Details", Look::role(Role::Muted));
                }
                let buttons = if card.can_edit {
                    "[ Approve ]  [ Edit in screen ]  [ Reject ]"
                } else {
                    "[ Approve ]  [ Reject ]"
                };
                lines.push(CardLine {
                    text: truncate_width(buttons, room),
                    look: Look::role(Role::Primary),
                    focused,
                });
            }
            Card::Question(at) => {
                let card = &thread.questions[at];
                push(
                    &format!("? {}", card.text),
                    Look::role(Role::Info).bold().focused(focused),
                );
                for (n, (label, recommended)) in card.options.iter().enumerate() {
                    let mark = if *recommended { " (recommended)" } else { "" };
                    push(&format!("  {}. {label}{mark}", n + 1), Look::role(Role::Text));
                }
                if card.free_text || card.options.is_empty() {
                    push("  Other: type an answer", Look::role(Role::Muted));
                }
            }
            Card::Worker(at) => {
                let task = &thread.tasks[at];
                let role = if task.asks { Role::Warning } else { Role::Info };
                let mark = if task.asks { "!" } else { "·" };
                push(
                    &format!("{mark} {}: {}", task.title, task.state),
                    Look::role(role).bold().focused(focused),
                );
                push(&format!("  {}", task.meta), Look::role(Role::Muted));
                let buttons = match &task.answer {
                    Some(answer) => {
                        // the first of it; its box has all
                        let lines: Vec<&str> = answer.text.lines().collect();
                        for line in lines.iter().take(3) {
                            push(&format!("  | {line}"), Look::role(Role::Text));
                        }
                        if lines.len() > 3 {
                            push("  | …", Look::role(Role::Text));
                        }
                        "  [ Read and decide ]  [ Open ]"
                    }
                    None => {
                        if !task.line.is_empty() && !task.asks {
                            push(
                                &format!("  {}", truncate_width(&task.line, room.saturating_sub(2))),
                                Look::role(Role::Muted),
                            );
                        }
                        "  [ Open ]  [ Stop ]"
                    }
                };
                push(buttons, Look::role(Role::Primary));
            }
            Card::Handoff(at) => {
                let card = &thread.handoffs[at];
                push(
                    &format!(
                        "{} filled {} — review, then Enter on Save",
                        assist.agent_name(),
                        card.form
                    ),
                    Look::role(Role::Warning).bold().focused(focused),
                );
                for (label, value) in &card.values {
                    push(&format!("  {label}: {value}"), Look::role(Role::Changed));
                }
            }
        }
    }
    lines
}
