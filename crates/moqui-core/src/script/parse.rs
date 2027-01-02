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

//! JavaScript parse through `oxc_parser`. Groovy leftovers are rejected by the service loader.

use std::cell::RefCell;

use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, SourceType, Statement};
use oxc_parser::{ParseOptions, Parser};

use crate::context::Error;

/// Parse JavaScript. An expression or a program is accepted. `1 + 1` is accepted.
///
/// Groovy that is not also JavaScript fails the parse: Elvis `?:`, closures `{ x -> }`, map
/// literals `[a:1]`, and `as` casts. Optional chaining `?.` is JavaScript and is accepted.
pub fn parse_js(expr: &str) -> Result<(), Error> {
    let expr = expr.trim();
    if expr.is_empty() {
        return Ok(());
    }
    if parse_expression(expr).is_ok() || parse_program(expr).is_ok() {
        return Ok(());
    }
    let shown = clip(expr);
    Err(Error::new(match groovy_hint(expr) {
        Some(kind) => format!("expression `{shown}` is Groovy ({kind})"),
        None => format!("expression `{shown}` is not JavaScript"),
    }))
}

/// The stack a parse of untrusted text runs on ([`on_parse_stack`]): oxc's parser recurses for each level of nesting
/// with no stack check (an arrow, an assignment, a `?:` or an `else if` chain, brackets), and so does its ESTree
/// writer, so an expression nested deep enough would overflow a worker's stack and end the process (SEC-SCR-82). The
/// stack is reserved, not used: only the pages a parse touches are taken.
pub(crate) const PARSE_STACK: usize = 64 * 1024 * 1024;

/// The longest expression of untrusted text (a template's, a theme's) parsed (SEC-SCR-82): with [`PARSE_STACK`] it
/// bounds how deep oxc's parser recurses, at about a kilobyte of stack for each byte of the deepest chain in a debug
/// build.
pub(crate) const MAX_EXPRESSION: usize = 16 * 1024;

/// Run `body` on a thread of its own with a [`PARSE_STACK`] stack, for a parse of untrusted text.
///
/// # Errors
///
/// The thread did not start, or `body` panicked.
pub(crate) fn on_parse_stack<R: Send>(body: impl FnOnce() -> R + Send) -> Result<R, Error> {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .name("moqui-parse".to_string())
            .stack_size(PARSE_STACK)
            .spawn_scoped(scope, body)
            .map_err(|err| Error::new(format!("the parse thread did not start: {err}")))?;
        thread.join().map_err(|_| Error::new("the parse stopped"))
    })
}

/// The deepest syntax tree [`estree`] reads, in the levels of its JSON (a level of the script is two or three): past any
/// script a person or a compiler writes, and far within [`PARSE_STACK`].
const MAX_TREE: usize = 8192;

/// The syntax tree oxc wrote as ESTree JSON, past the 128 levels `serde_json` reads by default, which a template nested
/// some forty deep has. Call it in [`on_parse_stack`] and drop the tree there: reading, walking and dropping it recurse.
///
/// # Errors
///
/// The tree is deeper than [`MAX_TREE`], or is not JSON.
pub(crate) fn estree(json: &str) -> Result<serde_json::Value, Error> {
    if depth_of(json) > MAX_TREE {
        return Err(Error::new(format!("the script nests deeper than {MAX_TREE} levels")));
    }
    let mut reader = serde_json::Deserializer::from_str(json);
    reader.disable_recursion_limit();
    serde::Deserialize::deserialize(&mut reader).map_err(|err| Error::new(err.to_string()))
}

/// How deep the arrays and objects of `json` nest.
fn depth_of(json: &str) -> usize {
    let (mut depth, mut deepest, mut quoted, mut escaped) = (0usize, 0, false, false);
    for byte in json.bytes() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b'[' | b'{' if !quoted => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' if !quoted => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

/// An arena past this after a parse is let go rather than kept for the next.
const ARENA_KEEP: usize = 4 << 20;

thread_local! {
    /// The parser's arena for this thread, reset after each parse: a new one for each would allocate its first chunks
    /// every time, and the service loader checks every expression of every service.
    static ARENA: RefCell<Allocator> = RefCell::new(Allocator::default());
}

/// `body` with the thread's arena, empty. A parse inside another parse's body gets an arena of its own.
pub(crate) fn with_arena<R>(body: impl FnOnce(&Allocator) -> R) -> R {
    ARENA.with(|arena| match arena.try_borrow_mut() {
        Ok(mut arena) => {
            let out = body(&arena);
            if arena.capacity() > ARENA_KEEP {
                *arena = Allocator::default();
            } else {
                arena.reset();
            }
            out
        }
        Err(_) => body(&Allocator::default()),
    })
}

/// Parse a whole generated script. The error names the first problem the parser reports.
pub(crate) fn check_program(source: &str) -> Result<(), Error> {
    with_arena(|allocator| {
        let parsed = Parser::new(allocator, source, SourceType::default()).parse();
        if parsed.fatal_error || parsed.diagnostics.has_errors() {
            let detail = parsed
                .diagnostics
                .errors()
                .next()
                .map_or_else(|| "syntax error".to_string(), |diagnostic| diagnostic.to_string());
            return Err(Error::new(format!("generated script is not JavaScript: {detail}")));
        }
        Ok(())
    })
}

/// `Parser::parse_expression` stops after the first expression and ignores what follows, so
/// `a b` and `def x = 1` would pass. A parenthesized program must consume every token.
fn parse_expression(source: &str) -> Result<(), Error> {
    let wrapped = format!("({source}\n)");
    with_arena(|allocator| {
        let parsed = Parser::new(allocator, &wrapped, SourceType::default()).parse();
        if parsed.fatal_error || parsed.diagnostics.has_errors() {
            return Err(Error::new("not a JavaScript expression"));
        }
        Ok(())
    })
}

/// Whether `source`, untrusted text, is one JavaScript expression alone: parenthesized, it parses as a program of one
/// expression statement whose expression is that one parenthesized expression from the first character to the last, so
/// it closes no parenthesis it did not open (`0), (x`) and adds no statement. Parsed on [`on_parse_stack`], at most
/// [`MAX_EXPRESSION`] bytes (SEC-AI-102).
pub(crate) fn is_single_expression(source: &str) -> bool {
    if source.trim().is_empty() || source.len() > MAX_EXPRESSION {
        return false;
    }
    let wrapped = format!("({source}\n)");
    let whole = u32::try_from(wrapped.len()).unwrap_or(u32::MAX);
    on_parse_stack(move || {
        with_arena(|allocator| {
            let parsed = Parser::new(allocator, &wrapped, SourceType::default()).parse();
            if parsed.fatal_error || parsed.diagnostics.has_errors() || !parsed.program.directives.is_empty() {
                return false;
            }
            match parsed.program.body.as_slice() {
                [Statement::ExpressionStatement(statement)] => match &statement.expression {
                    Expression::ParenthesizedExpression(outer) => outer.span.start == 0 && outer.span.end == whole,
                    _ => false,
                },
                _ => false,
            }
        })
    })
    .unwrap_or(false)
}

/// A `<script>` body runs inside the function the action macros emit, so a top-level `return`
/// ends the script, as it ended a Groovy script.
fn parse_program(source: &str) -> Result<(), Error> {
    let options = ParseOptions {
        allow_return_outside_function: true,
        ..ParseOptions::default()
    };
    with_arena(|allocator| {
        let parsed = Parser::new(allocator, source, SourceType::default())
            .with_options(options)
            .parse();
        if parsed.fatal_error || parsed.diagnostics.has_errors() {
            return Err(Error::new("not JavaScript"));
        }
        Ok(())
    })
}

/// Whether a script file, run as [`file_function`] makes it, gives a module whose value may be kept for the rest of
/// the outermost script run ([`crate::script::runtime::facades`], `ec.resource.script`): what it does at its top level
/// only declares, so running it again would make the same functions over the same constants. Each top-level statement
/// is a function declaration, a `const` of an inert value (a function, a literal, a table of literals, a `Set` or
/// `Map` of them, another module by `ec.resource.script("...")`, or names taken apart from one), or the value given
/// back last (an object of names and functions, a name, or a function). A loop, a call, a `let` or a `var` at the top
/// level (a memo for one run, rows read from the database) keeps the file out.
pub(crate) fn module_is_inert(source: &str) -> bool {
    module_not_inert(source).is_none()
}

/// What keeps a script file out of [`module_is_inert`]: the first statement that does, as text.
pub(crate) fn module_not_inert(source: &str) -> Option<String> {
    use std::collections::HashSet;

    use oxc_ast::ast::{
        ArrayExpressionElement, BindingPattern, Expression, ObjectPropertyKind, Statement, VariableDeclarationKind,
    };
    /// The names the module declares at its top level: its functions and its constants, destructured ones included.
    fn declared<'a>(body: &'a [Statement<'a>]) -> HashSet<&'a str> {
        fn bound<'a>(pattern: &'a BindingPattern<'a>, names: &mut HashSet<&'a str>) {
            match pattern {
                BindingPattern::BindingIdentifier(name) => {
                    names.insert(name.name.as_str());
                }
                BindingPattern::ObjectPattern(object) => {
                    for property in &object.properties {
                        bound(&property.value, names);
                    }
                    if let Some(rest) = &object.rest {
                        bound(&rest.argument, names);
                    }
                }
                BindingPattern::ArrayPattern(array) => {
                    for element in array.elements.iter().filter_map(|element| element.as_binding_pattern()) {
                        bound(element, names);
                    }
                    if let Some(rest) = &array.rest {
                        bound(&rest.argument, names);
                    }
                }
                BindingPattern::AssignmentPattern(assignment) => bound(&assignment.left, names),
            }
        }
        let mut names = HashSet::new();
        for statement in body {
            match statement {
                Statement::FunctionDeclaration(function) => {
                    if let Some(id) = &function.id {
                        names.insert(id.name.as_str());
                    }
                }
                Statement::VariableDeclaration(declaration) if declaration.kind == VariableDeclarationKind::Const => {
                    for declarator in &declaration.declarations {
                        bound(&declarator.id, &mut names);
                    }
                }
                _ => {}
            }
        }
        names
    }
    /// A value that is the same each time the module's top level runs: a function, a literal, a table of them, a
    /// `Set` or `Map` of them, another module by `ec.resource.script("...")`, a literal text localized
    /// (`ec.l10n.localize("...")`, or a module helper that only does that), the module's own names and what is read
    /// from them, and operators over all of these. A localized text is the same for the rest of the run: the run is one
    /// request, job or call, in one session locale.
    fn inert(expression: &Expression<'_>, names: &HashSet<&str>, localizers: &HashSet<&str>, depth: usize) -> bool {
        if depth > 32 {
            return false;
        }
        let again = |value: &Expression<'_>| inert(value, names, localizers, depth + 1);
        match expression {
            Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BigIntLiteral(_)
            | Expression::RegExpLiteral(_)
            | Expression::StringLiteral(_)
            | Expression::ArrowFunctionExpression(_)
            | Expression::FunctionExpression(_) => true,
            Expression::TemplateLiteral(template) => template.expressions.iter().all(again),
            Expression::Identifier(name) => name.name == "undefined" || names.contains(name.name.as_str()),
            Expression::ParenthesizedExpression(inner) => again(&inner.expression),
            Expression::UnaryExpression(unary) => again(&unary.argument),
            Expression::BinaryExpression(binary) => again(&binary.left) && again(&binary.right),
            Expression::LogicalExpression(logical) => again(&logical.left) && again(&logical.right),
            Expression::ConditionalExpression(choice) => {
                again(&choice.test) && again(&choice.consequent) && again(&choice.alternate)
            }
            Expression::StaticMemberExpression(member) => again(&member.object),
            Expression::ComputedMemberExpression(member) => again(&member.object) && again(&member.expression),
            Expression::ArrayExpression(array) => array.elements.iter().all(|element| match element {
                ArrayExpressionElement::SpreadElement(spread) => again(&spread.argument),
                ArrayExpressionElement::Elision(_) => true,
                other => other.as_expression().is_some_and(again),
            }),
            Expression::ObjectExpression(object) => object.properties.iter().all(|property| match property {
                ObjectPropertyKind::ObjectProperty(property) => {
                    (!property.key.is_computed() || property.key.as_expression().is_some_and(again))
                        && again(&property.value)
                }
                // a method, getter or setter is a function, as a function expression value is
                ObjectPropertyKind::MethodProperty(_) => false,
                ObjectPropertyKind::SpreadProperty(spread) => again(&spread.argument),
            }),
            Expression::NewExpression(new) => {
                matches!(&new.callee, Expression::Identifier(name) if name.name == "Set" || name.name == "Map")
                    && new
                        .arguments
                        .iter()
                        .all(|argument| argument.as_expression().is_some_and(again))
            }
            Expression::CallExpression(call) => module_load(call) || literal_localized(call, localizers),
            _ => false,
        }
    }
    /// `ec.l10n.localize`, as a callee.
    fn is_localize(callee: &Expression<'_>) -> bool {
        let Expression::StaticMemberExpression(localize) = callee else {
            return false;
        };
        let Expression::StaticMemberExpression(l10n) = &localize.object else {
            return false;
        };
        localize.property.name == "localize"
            && l10n.property.name == "l10n"
            && matches!(&l10n.object, Expression::Identifier(ec) if ec.name == "ec")
    }
    /// `ec.l10n.localize("...")`, or `L("...")` with `L` a module helper of [`localizers`]: one literal text.
    fn literal_localized(call: &oxc_ast::ast::CallExpression<'_>, localizers: &HashSet<&str>) -> bool {
        let helper = matches!(&call.callee, Expression::Identifier(name) if localizers.contains(name.name.as_str()));
        (helper || is_localize(&call.callee))
            && call.arguments.len() == 1
            && matches!(call.arguments[0].as_expression(), Some(Expression::StringLiteral(_)))
    }
    /// The module's `const L = text => ec.l10n.localize(text)` helpers: an arrow of one parameter whose body is the
    /// localization of that parameter alone.
    fn localizers<'a>(body: &'a [Statement<'a>]) -> HashSet<&'a str> {
        let mut found = HashSet::new();
        for statement in body {
            let Statement::VariableDeclaration(declaration) = statement else {
                continue;
            };
            if declaration.kind != VariableDeclarationKind::Const {
                continue;
            }
            for declarator in &declaration.declarations {
                let (BindingPattern::BindingIdentifier(name), Some(Expression::ArrowFunctionExpression(arrow))) =
                    (&declarator.id, &declarator.init)
                else {
                    continue;
                };
                let params = &arrow.params;
                let [param] = params.items.as_slice() else {
                    continue;
                };
                let BindingPattern::BindingIdentifier(param) = &param.pattern else {
                    continue;
                };
                if params.rest.is_some() {
                    continue;
                }
                let oxc_ast::ast::ArrowFunctionBody::CallExpression(call) = &arrow.body else {
                    continue;
                };
                let passes_param = call.arguments.len() == 1
                    && matches!(call.arguments[0].as_expression(),
                        Some(Expression::Identifier(argument)) if argument.name == param.name);
                if is_localize(&call.callee) && passes_param {
                    found.insert(name.name.as_str());
                }
            }
        }
        found
    }
    /// `ec.resource.script("component://...")`.
    fn module_load(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
        let Expression::StaticMemberExpression(script) = &call.callee else {
            return false;
        };
        let Expression::StaticMemberExpression(resource) = &script.object else {
            return false;
        };
        script.property.name == "script"
            && resource.property.name == "resource"
            && matches!(&resource.object, Expression::Identifier(ec) if ec.name == "ec")
            && call.arguments.len() == 1
            && matches!(call.arguments[0].as_expression(), Some(Expression::StringLiteral(_)))
    }
    let options = ParseOptions {
        allow_return_outside_function: true,
        ..ParseOptions::default()
    };
    with_arena(|allocator| {
        let parsed = Parser::new(allocator, source, SourceType::script())
            .with_options(options)
            .parse();
        if parsed.fatal_error || parsed.diagnostics.has_errors() {
            return Some("does not parse".to_string());
        }
        let body = &parsed.program.body;
        let Some((last, declarations)) = body.split_last() else {
            return Some("empty".to_string());
        };
        let excerpt = |span: oxc_span::Span| {
            let text = &source[span.start as usize..span.end as usize];
            text.chars().take(90).collect::<String>().replace('\n', " ")
        };
        let names = declared(body);
        let localizers = localizers(body);
        let gives_back = match last {
            Statement::ExpressionStatement(statement) => inert(&statement.expression, &names, &localizers, 0),
            Statement::ReturnStatement(statement) => statement
                .argument
                .as_ref()
                .is_some_and(|value| inert(value, &names, &localizers, 0)),
            _ => false,
        };
        if !gives_back {
            return Some(format!("gives back {}", excerpt(oxc_span::GetSpan::span(last))));
        }
        declarations
            .iter()
            .find(|statement| match statement {
                Statement::FunctionDeclaration(_) | Statement::EmptyStatement(_) => false,
                Statement::VariableDeclaration(declaration) => {
                    declaration.kind != VariableDeclarationKind::Const
                        || !declaration.declarations.iter().all(|declarator| {
                            declarator
                                .init
                                .as_ref()
                                .is_some_and(|init| inert(init, &names, &localizers, 0))
                        })
                }
                _ => true,
            })
            .map(|statement| excerpt(oxc_span::GetSpan::span(statement)))
    })
}

/// A script file as the body of a function called at once, the way the action macros run a `<script>` body.
///
/// The thread's engine keeps global code's declarations: a top-level `let` or `const` would fail as a redeclaration at
/// the next run, and a `var` or `function` would become a global that hides the context name for every later script on
/// the thread. In the function they are the file's own. A bare assignment still sets the context, `return` ends the
/// script with its value, and a last expression statement is returned, as Groovy returns the last expression. The
/// wrapper opens on the file's first line, so a line number in an error is the file's.
pub(crate) fn file_function(source: &str) -> String {
    let mut out = String::with_capacity(source.len() + 32);
    out.push_str("(function(){");
    out.push_str(&completion_body(source));
    out.push_str("\n})()");
    out
}

/// A script as a function body that returns the script's value: its last statement, when that is an expression
/// statement, gets a `return` (a script that does not parse is left as it is, for the engine to report).
fn completion_body(source: &str) -> String {
    let options = ParseOptions {
        allow_return_outside_function: true,
        ..ParseOptions::default()
    };
    let last = with_arena(|allocator| {
        // Not a module: the file runs as sloppy script code.
        let parsed = Parser::new(allocator, source, SourceType::script())
            .with_options(options)
            .parse();
        // A file that does not parse is wrapped as it is, and QuickJS reports the error at its line.
        if parsed.fatal_error || parsed.diagnostics.has_errors() {
            None
        } else {
            match parsed.program.body.last() {
                Some(Statement::ExpressionStatement(statement)) => usize::try_from(statement.span.start).ok(),
                _ => None,
            }
        }
    });
    match last.and_then(|at| source.split_at_checked(at)) {
        Some((before, last)) => format!("{before}return {last}"),
        None => source.to_string(),
    }
}

/// Why a failed parse looks like Groovy, to make the message useful. It never decides a parse.
fn groovy_hint(text: &str) -> Option<&'static str> {
    if text.contains("?:") {
        return Some("?:");
    }
    if has_groovy_arrow(text) {
        return Some("->");
    }
    if has_closure_call(text) {
        return Some("closure");
    }
    None
}

pub fn has_groovy_arrow(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes
        .windows(2)
        .enumerate()
        .any(|(index, pair)| pair == b"->" && (index == 0 || bytes[index - 1] != b'='))
}

pub fn has_closure_call(text: &str) -> bool {
    const WORDS: &[&str] = &[
        "eachWithIndex",
        "findAll",
        "collect",
        "inject",
        "every",
        "each",
        "find",
        "any",
        "sort",
        "with",
    ];
    for word in WORDS {
        for (at, _) in text.match_indices(word) {
            let Some((before, after)) = text.split_at_checked(at) else {
                continue;
            };
            let after = after.strip_prefix(word).unwrap_or(after);
            let before_ok = !before.bytes().next_back().is_some_and(is_ident);
            let after_ok = !after.bytes().next().is_some_and(is_ident);
            if before_ok && after_ok && after.trim_start().starts_with('{') {
                return true;
            }
        }
    }
    false
}

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn clip(text: &str) -> String {
    let mut out: String = text.chars().take(240).collect();
    if text.chars().nth(240).is_some() {
        out.push_str("...");
    }
    out
}
