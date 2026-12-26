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
//! The features of a spec file as its text writes them, read without running it: where each is, its name, and which names
//! of a run's results are its own ([`SpecFeatures::of`]). A `where` row's name has the row's values in place of `#field`, so
//! such a feature has several names.

use oxc_ast::ast::{Argument, BinaryOperator, Expression, ObjectPropertyKind, SourceType, Statement};
use oxc_ast::StaticPropertyName;
use oxc_parser::Parser;
use oxc_span::GetSpan;

/// The name of a case that stands for every feature of a spec that did not run.
pub const EVERY_FEATURE: &str = "(every feature)";

/// A top-level `feature(name, { ... })` of a spec.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpecFeature {
    /// The 1-based line of its call.
    pub line: u32,
    /// The last line of the statement before it, 0 for the first: what is between the two is above this feature.
    pub above: u32,
    /// The texts of its name, with a value that is known only when it runs between two of them: one text for a plain name.
    name: Vec<String>,
}

impl SpecFeature {
    /// Its name as it is shown: `...` for each value that is known only when it runs.
    #[must_use]
    pub fn shown(&self) -> String {
        self.name.join("...")
    }

    /// Whether it has one name, whatever its rows are.
    #[must_use]
    pub fn is_plain(&self) -> bool {
        self.name.len() == 1
    }

    /// Whether `name` can be this feature's in a run.
    fn takes(&self, name: &str) -> bool {
        let [first, middle @ .., last] = self.name.as_slice() else {
            return self.name.first().is_some_and(|own| own == name);
        };
        let Some(mut rest) = name.strip_prefix(first.as_str()) else {
            return false;
        };
        for text in middle {
            let Some(at) = rest.find(text.as_str()) else {
                return false;
            };
            rest = &rest[at + text.len()..];
        }
        rest.len() >= last.len() && rest.ends_with(last.as_str())
    }
}

/// The features of a spec file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpecFeatures(pub Vec<SpecFeature>);

impl SpecFeatures {
    /// Those of the text `source`; `None` for one that does not parse, which no run loads. It is read as
    /// [`super::rewrite_spec`] reads it.
    #[must_use]
    pub fn of(source: &str) -> Option<Self> {
        let ended = super::lines::end_condition_lines(source);
        let source: &str = &ended;
        let allocator = std::default::Default::default();
        let parsed = Parser::new(&allocator, source, SourceType::script()).parse();
        if parsed.fatal_error || parsed.diagnostics.has_errors() {
            return None;
        }
        let mut found = Vec::new();
        let mut above = 0;
        let mut lines = Lines::of(source);
        for statement in &parsed.program.body {
            let span = statement.span();
            let line = lines.at(span.start);
            if let Some(name) = feature_name(statement) {
                found.push(SpecFeature { line, above, name });
            }
            above = lines.at(span.end.max(1) - 1);
        }
        Some(Self(found))
    }

    /// The feature that something on the 1-based line `line` is above, with nothing but comments between them.
    #[must_use]
    pub fn below(&self, line: u32) -> Option<&SpecFeature> {
        self.0
            .iter()
            .find(|feature| feature.above < line && line < feature.line)
    }

    /// Whether a case named `name` is `feature`'s: a plain name is the feature of that name, and any other the one feature
    /// that it can be. A name that could be of two of them is neither's.
    #[must_use]
    pub fn is_of(&self, name: &str, feature: &SpecFeature) -> bool {
        if self.0.iter().any(|other| other.is_plain() && other.takes(name)) {
            return feature.is_plain() && feature.takes(name);
        }
        let mut can = self.0.iter().filter(|other| other.takes(name));
        can.next() == Some(feature) && can.next().is_none()
    }
}

/// The 1-based line of each offset of a text, asked for in rising order.
struct Lines<'a> {
    source: &'a [u8],
    at: usize,
    line: u32,
}

impl<'a> Lines<'a> {
    fn of(source: &'a str) -> Self {
        Self {
            source: source.as_bytes(),
            at: 0,
            line: 1,
        }
    }

    fn at(&mut self, offset: u32) -> u32 {
        let to = (offset as usize).min(self.source.len());
        if to > self.at {
            let ends = self.source[self.at..to].iter().filter(|byte| **byte == b'\n').count();
            self.line += u32::try_from(ends).unwrap_or(0);
            self.at = to;
        }
        self.line
    }
}

/// The texts of the name of a `feature(name, { ... })` statement.
fn feature_name(statement: &Statement<'_>) -> Option<Vec<String>> {
    let Statement::ExpressionStatement(statement) = statement else {
        return None;
    };
    let Expression::CallExpression(call) = &statement.expression else {
        return None;
    };
    if !matches!(&call.callee, Expression::Identifier(name) if name.name == "feature") {
        return None;
    }
    let has_rows = call
        .arguments
        .get(1)
        .and_then(Argument::as_expression)
        .is_some_and(|options| match options {
            Expression::ObjectExpression(object) => object.properties.iter().any(|property| {
                let key = match property {
                    ObjectPropertyKind::ObjectProperty(property) => property.key.static_name(),
                    ObjectPropertyKind::MethodProperty(property) => property.key.static_name(),
                    ObjectPropertyKind::SpreadProperty(_) => return true,
                };
                key.as_ref().and_then(StaticPropertyName::as_str) == Some("where")
            }),
            // an object made elsewhere may have rows
            _ => true,
        });
    let mut name = vec![String::new()];
    add_text(call.arguments.first().and_then(Argument::as_expression), &mut name);
    Some(if has_rows { with_values(&name) } else { name })
}

/// Add what `expression` is to the texts `name`: text to the last of them, and a new one after what is not a text.
fn add_text(expression: Option<&Expression<'_>>, name: &mut Vec<String>) {
    let mut text = |more: &str| match name.last_mut() {
        Some(last) => last.push_str(more),
        None => name.push(more.to_string()),
    };
    match expression {
        Some(Expression::StringLiteral(literal)) => text(&literal.value.display().to_string()),
        Some(Expression::ParenthesizedExpression(inner)) => add_text(Some(&inner.expression), name),
        Some(Expression::BinaryExpression(sum)) if sum.operator == BinaryOperator::Addition => {
            add_text(Some(&sum.left), name);
            add_text(Some(&sum.right), name);
        }
        Some(Expression::TemplateLiteral(template)) => {
            for (at, part) in template.quasis.iter().enumerate() {
                if at > 0 {
                    name.push(String::new());
                }
                let cooked = part.value.cooked.as_ref().map(|cooked| cooked.display().to_string());
                match (name.last_mut(), cooked) {
                    (Some(last), Some(cooked)) => last.push_str(&cooked),
                    _ => name.push(String::new()),
                }
            }
        }
        _ => name.push(String::new()),
    }
}

/// `name` cut at each `#field` in it, which a `where` row's value stands in for.
fn with_values(name: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for text in name {
        let mut kept = String::new();
        let mut rest = text.as_str();
        while let Some(at) = rest.find('#') {
            let field = &rest[at + 1..];
            let is_first = |ch: char| ch.is_ascii_alphabetic() || ch == '_' || ch == '$';
            let length = field
                .find(|ch: char| !(is_first(ch) || ch.is_ascii_digit()))
                .unwrap_or(field.len());
            if field.starts_with(is_first) {
                kept.push_str(&rest[..at]);
                out.push(std::mem::take(&mut kept));
                rest = &field[length..];
            } else {
                kept.push_str(&rest[..=at]);
                rest = field;
            }
        }
        kept.push_str(rest);
        out.push(kept);
    }
    out
}

#[cfg(test)]
#[path = "features_tests.rs"]
mod tests;
