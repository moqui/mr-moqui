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

//! The words a localized text writes inside its `${}` expressions, localized on their own:
//! `${ready ? 'Ready' : 'Not ready'}` runs as
//! `${ready ? ec.l10n.localize('Ready') : ec.l10n.localize('Not ready')}`.
//!
//! Only a literal that is itself the expression's result, or a part of it joined with `+`, is one: a branch of `?:`, a
//! side of `||` or `??`, the right side of `&&`, a value of an object or list literal read by `[key]`. A literal that
//! is compared, an argument, a key or a method's subject is code and stays as written. The expression comes from the
//! screen or script, never from its translation, which may add none (`l10n::translation_adds_expression`), and what a
//! translation gives is only text: it is not read as a template again.

use std::borrow::Cow;

use oxc_ast::ast::{
    ArrayExpressionElement, BinaryOperator, Expression, LogicalOperator, ObjectPropertyKind, SourceType, Statement,
};
use oxc_parser::Parser;

/// The longest expression parsed on the caller's own stack; a longer one is parsed on `parse::on_parse_stack`, as oxc
/// recurses for each level of nesting.
const OWN_STACK: usize = 1024;

/// `text` with the words of each `${}` expression localized. The text itself when it has none.
pub(crate) fn in_template(text: &str) -> Cow<'_, str> {
    if !text.contains("${") || !text.contains(['\'', '"', '`']) {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    let mut copied = 0;
    let mut from = 0;
    while let Some(at) = text[from..].find("${").map(|at| at + from) {
        let start = at + 2;
        // `\${` is text, as `template_literal` reads it
        if at > 0 && text.as_bytes()[at - 1] == b'\\' {
            from = start;
            continue;
        }
        let Some(end) = crate::script::template::scan_expression(text, start, b'}') else {
            break;
        };
        if let Cow::Owned(expression) = in_expression(&text[start..end]) {
            out.push_str(&text[copied..start]);
            out.push_str(&expression);
            copied = end;
        }
        from = end + 1;
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

/// Whether the words of a text's expressions are localized: not in a sentence too long for a row of its own
/// (`runtime::LOCALIZE_LIMIT`), which stays in its own language, so its words do too.
pub(crate) fn applies(text: &str) -> bool {
    if text.chars().count() < crate::script::runtime::LOCALIZE_LIMIT {
        return true;
    }
    let mut from = 0;
    while let Some(at) = text[from..].find("${").map(|at| at + from) {
        if has_word(&text[from..at]) {
            return false;
        }
        let Some(end) = crate::script::template::scan_expression(text, at + 2, b'}') else {
            return false;
        };
        from = end + 1;
    }
    !has_word(&text[from..])
}

/// One expression with the words it shows localized; as it is when it shows none or is not JavaScript.
pub(crate) fn in_expression(expression: &str) -> Cow<'_, str> {
    if !expression.contains(['\'', '"', '`']) || expression.len() > crate::script::parse::MAX_EXPRESSION {
        return Cow::Borrowed(expression);
    }
    let words = if expression.len() > OWN_STACK {
        crate::script::parse::on_parse_stack(|| words_of(expression)).unwrap_or_default()
    } else {
        words_of(expression)
    };
    if words.is_empty() {
        return Cow::Borrowed(expression);
    }
    let mut out = String::with_capacity(expression.len() + words.len() * 20);
    let mut copied = 0;
    for (start, end) in words {
        out.push_str(&expression[copied..start]);
        out.push_str("ec.l10n.localize(");
        out.push_str(&expression[start..end]);
        out.push(')');
        copied = end;
    }
    out.push_str(&expression[copied..]);
    Cow::Owned(out)
}

/// Where the literals an expression shows start and end in it, in order.
fn words_of(expression: &str) -> Vec<(usize, usize)> {
    let wrapped = format!("({expression}\n)");
    crate::script::parse::with_arena(|allocator| {
        let parsed = Parser::new(allocator, &wrapped, SourceType::default()).parse();
        if parsed.fatal_error || parsed.diagnostics.has_errors() {
            return Vec::new();
        }
        let mut found = Vec::new();
        if let [Statement::ExpressionStatement(statement)] = parsed.program.body.as_slice() {
            shown(&statement.expression, &mut found);
        }
        // less the parenthesis put before the expression
        found
            .into_iter()
            .map(|(start, end)| (start as usize - 1, end as usize - 1))
            .collect()
    })
}

fn shown(expression: &Expression<'_>, found: &mut Vec<(u32, u32)>) {
    match expression {
        Expression::StringLiteral(literal) => {
            if let Some(text) = literal.value.as_str() {
                add(text, literal.span.start, literal.span.end, found);
            }
        }
        Expression::TemplateLiteral(literal) if literal.expressions.is_empty() => {
            if let Some(text) = literal.quasis.first().and_then(|part| part.value.cooked?.as_str()) {
                add(text, literal.span.start, literal.span.end, found);
            }
        }
        Expression::ParenthesizedExpression(inner) => shown(&inner.expression, found),
        Expression::ConditionalExpression(choice) => {
            shown(&choice.consequent, found);
            shown(&choice.alternate, found);
        }
        Expression::LogicalExpression(logical) => {
            if logical.operator != LogicalOperator::And {
                shown(&logical.left, found);
            }
            shown(&logical.right, found);
        }
        Expression::BinaryExpression(joined) if joined.operator == BinaryOperator::Addition => {
            shown(&joined.left, found);
            shown(&joined.right, found);
        }
        Expression::ComputedMemberExpression(member) => match member.object.get_inner_expression() {
            Expression::ObjectExpression(object) => {
                for property in &object.properties {
                    if let ObjectPropertyKind::ObjectProperty(property) = property {
                        shown(&property.value, found);
                    }
                }
            }
            Expression::ArrayExpression(list) => {
                for element in &list.elements {
                    if let Some(element) = ArrayExpressionElement::as_expression(element) {
                        shown(element, found);
                    }
                }
            }
            _ => {}
        },
        _ => {}
    }
}

/// Two letters together.
fn has_word(text: &str) -> bool {
    text.chars()
        .zip(text.chars().skip(1))
        .any(|(one, two)| one.is_alphabetic() && two.is_alphabetic())
}

/// A literal with a word in it, but for the names JavaScript gives a value.
fn add(text: &str, start: u32, end: u32, found: &mut Vec<(u32, u32)>) {
    if has_word(text) && !matches!(text, "true" | "false" | "null" | "undefined") {
        found.push((start, end));
    }
}

#[cfg(test)]
#[path = "shown_words_tests.rs"]
mod tests;
