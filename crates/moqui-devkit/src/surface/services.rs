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

//! `services.txt`: one line for each service a component defines, each of its in and out parameters (with
//! `auto-parameters` expanded as the validation expands them, as typegen does; a nested one by its dotted path), and
//! each service ECA rule.

use moqui_core::service::define::{ParamDef, Required, ServiceDef};
use moqui_db::model::EntityModel;

use super::fact::Fact;
use super::owned::Owned;

fn parameter(service: &str, direction: &str, path: &str, param: &ParamDef, inputs: bool, out: &mut Vec<Fact>) {
    if param.name.is_empty() || param.required == Required::Disabled {
        return;
    }
    let name = if path.is_empty() {
        param.name.clone()
    } else {
        format!("{path}.{}", param.name)
    };
    let default = param
        .default_value
        .clone()
        .or_else(|| param.default_expr.clone())
        .unwrap_or_default();
    let mut fact = Fact::new(["service", service, direction, &name]).with("type", &param.java_type);
    if inputs {
        fact = fact
            .flag("required", param.required == Required::True)
            .with("default", default)
            .with("allow-html", format!("{:?}", param.allow_html));
    }
    out.push(fact);
    for child in &param.children {
        parameter(service, direction, &name, child, inputs, out);
    }
}

/// The facts of the component's services, each read by `lookup` (which reads a service file on the first lookup of
/// one of its names, as a call does).
#[must_use]
pub fn facts(
    lookup: &dyn Fn(&str) -> Option<std::sync::Arc<ServiceDef>>,
    model: Option<&EntityModel>,
    owned: &Owned,
    notes: &mut Vec<String>,
) -> Vec<Fact> {
    let mut out = Vec::new();
    for name in owned.names("service") {
        let Some(def) = lookup(name) else {
            notes.push(format!("service {name} is in the index but not registered"));
            continue;
        };
        out.push(
            Fact::new(["service", name])
                .with("type", &def.service_type)
                .with("authenticate", format!("{:?}", def.authenticate))
                .with("transaction", format!("{:?}", def.transaction))
                .flag("read-only", def.read_only),
        );
        let inputs = crate::typegen::services::expand(&def, &def.in_params, model, notes);
        for param in &inputs {
            parameter(name, "in", "", param, true, &mut out);
        }
        for param in &def.out_params {
            parameter(name, "out", "", param, false, &mut out);
        }
    }
    for (key, on) in owned.ecas.get("seca").into_iter().flatten() {
        out.push(Fact::new(["seca", key]).with("on", on));
    }
    out
}
