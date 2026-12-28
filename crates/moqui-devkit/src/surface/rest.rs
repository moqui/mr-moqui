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

//! `rest.txt`: one line for each REST path and method of a component's `*.rest.xml` files: the service or the entity
//! operation it runs, and whether it needs an authenticated user (`require-authentication`, inherited from the
//! resource above it, true when none says).

use moqui_lib::node::MNode;

use super::fact::Fact;

fn walk(node: &MNode, path: &str, authenticated: &str, out: &mut Vec<Fact>) {
    let authenticated = node
        .attribute("require-authentication")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| authenticated.to_string());
    for child in node.child_iter() {
        match child.name().as_str() {
            "method" => {
                let method = child.attribute("type").unwrap_or_default().to_ascii_lowercase();
                let authenticated = child
                    .attribute("require-authentication")
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| authenticated.clone());
                let mut fact = Fact::new(["rest", path, &method]).with("authentication", &authenticated);
                for run in child.child_iter() {
                    match run.name().as_str() {
                        "service" => fact = fact.with("service", run.attribute("name").unwrap_or_default()),
                        "entity" => {
                            fact = fact
                                .with("entity", run.attribute("name").unwrap_or_default())
                                .with("operation", run.attribute("operation").unwrap_or_default());
                        }
                        _ => {}
                    }
                }
                out.push(fact);
            }
            "resource" => {
                let name = child.attribute("name").unwrap_or_default();
                walk(&child, &format!("{path}/{name}"), &authenticated, out);
            }
            "id" => {
                let name = child.attribute("name").unwrap_or_default();
                walk(&child, &format!("{path}/{{{name}}}"), &authenticated, out);
            }
            _ => {}
        }
    }
}

/// The facts of one REST API file, whose root is `root`.
#[must_use]
pub fn facts(root: &MNode) -> Vec<Fact> {
    let mut out = Vec::new();
    if root.name() != "resource" {
        return out;
    }
    let name = root.attribute("name").unwrap_or_default();
    walk(root, &format!("/{name}"), "true", &mut out);
    out
}
