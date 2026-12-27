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

use super::{in_expression, in_template};

/// `expression` with `~'words'~` where a call of localize is expected.
fn marked(expression: &str) -> String {
    let mut out = String::new();
    for (index, part) in expression.split('~').enumerate() {
        out.push_str(if index % 2 == 1 { "ec.l10n.localize(" } else { "" });
        out.push_str(part);
        out.push_str(if index % 2 == 1 { ")" } else { "" });
    }
    out
}

#[test]
fn the_literals_an_expression_shows_are_localized() {
    for expected in [
        "ready ? ~'Ready'~ : ~'Not ready'~",
        "a ? ~\"One\"~ : (b ? ~`Two`~ : '')",
        "name || ~'none'~",
        "name ?? ~'none'~",
        "late && ~' (late)'~",
        "count + ~' of '~ + total",
        "({d: ~'Day'~, w: ~'Week'~})[interval || 'w']",
        "[~'Low'~, ~'High'~][level]",
        "é ? ~'Año'~ : ''",
    ] {
        assert_eq!(in_expression(&expected.replace('~', "")), marked(expected));
    }
}

#[test]
fn a_literal_that_is_code_stays() {
    for expression in [
        "status == 'PscApproved'",
        "status === 'Open' ? 1 : 2",
        "ec.l10n.localize('Ready')",
        "ec.l10n.format(day, 'yyyy-MM-dd')",
        "map['Ready']",
        "'Ready'.length",
        "on ? 'Y' : 'N'",
        "on ? 'true' : 'false'",
        "a ? ' · ' : ''",
        "not javascript 'Ready' at all",
        "`Order ${orderId}`",
    ] {
        assert_eq!(in_expression(expression), expression);
    }
}

#[test]
fn a_template_keeps_its_text_and_its_escapes() {
    assert_eq!(
        in_template("Seat ${n}: ${free ? 'free' : 'taken'}, 'now' ${x || 'none'}."),
        "Seat ${n}: ${free ? ec.l10n.localize('free') : ec.l10n.localize('taken')}, 'now' ${x || ec.l10n.localize('none')}."
    );
    for text in [
        "Plain 'words'",
        "\\${a ? 'One' : 'Two'}",
        "${a ? 'One' : 'Two'",
        "${name}",
    ] {
        assert_eq!(in_template(text), text);
    }
}

/// An expression too long for the caller's stack is read on a stack of its own, one past the cap not at all.
#[test]
fn a_deep_expression_does_not_end_the_process() {
    let deep = format!("{}'Ready'{}", "(".repeat(6000), ")".repeat(6000));
    assert!(in_expression(&deep).contains("ec.l10n.localize('Ready')"));
    let past = format!("{}'Ready'{}", "(".repeat(9000), ")".repeat(9000));
    assert_eq!(in_expression(&past), past);
}
