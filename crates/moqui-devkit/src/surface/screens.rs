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

//! `screens.txt`: one line for each screen a component defines (by its `component://` location), its parameters, its
//! subscreens items, each transition (by name and method, with the service it calls and its response) and each form
//! with each field's widget (from the assembled form, as typegen reads it).

use moqui_core::screen::ScreenDef;
use moqui_lib::node::MNode;

use super::fact::Fact;
use crate::typegen::screens::ScreenSource;

/// The widget of a form field and its `type`: the first element in its first `default-field` or
/// `conditional-field`.
fn widget_of(field: &MNode) -> (String, String) {
    for sub in field.child_iter() {
        if !matches!(sub.name().as_str(), "default-field" | "conditional-field") {
            continue;
        }
        if let Some(widget) = sub.child_iter().next() {
            return (widget.name(), widget.attribute("type").unwrap_or_default());
        }
    }
    (String::new(), String::new())
}

fn screen_facts(location: &str, def: &ScreenDef, out: &mut Vec<Fact>) {
    out.push(
        Fact::new(["screen", location])
            .with("title", &def.default_menu_title)
            .with("authentication", format!("{:?}", def.authentication))
            .with("render-modes", def.render_modes.join(","))
            .flag("standalone", def.standalone),
    );
    for parameter in &def.parameters {
        out.push(Fact::new(["screen", location, "parameter", &parameter.name]).flag("required", parameter.required));
    }
    for item in &def.subscreens.items {
        out.push(
            Fact::new(["screen", location, "subscreen", &item.name])
                .with("location", &item.location)
                .flag("menu-include", item.menu_include),
        );
    }
    for transition in def
        .transitions
        .iter()
        .filter(|transition| transition.implicit == moqui_core::screen::Implicit::None)
    {
        let response = &transition.default_response;
        out.push(
            Fact::new(["screen", location, "transition", &transition.name, &transition.method])
                .with("service", transition.single_service.as_deref().unwrap_or_default())
                .with("response", format!("{:?}:{}", response.kind, response.url))
                .flag("read-only", transition.read_only),
        );
    }
}

/// The facts of the component's screens: `sources` are its screens as typegen reads them.
#[must_use]
pub(crate) fn facts(sources: &[ScreenSource<'_>]) -> Vec<Fact> {
    let mut out = Vec::new();
    for source in sources {
        screen_facts(&source.location, source.def, &mut out);
        for form in &source.forms {
            out.push(
                Fact::new(["screen", &source.location, "form", &form.name])
                    .flag("list", form.list)
                    .flag("dynamic", form.dynamic),
            );
            for field in form.node.child_iter().filter(|child| child.name() == "field") {
                let Some(name) = field.attribute("name") else { continue };
                let (widget, kind) = widget_of(&field);
                out.push(
                    Fact::new(["screen", &source.location, "form", &form.name, "field", &name])
                        .with("widget", widget)
                        .with("type", kind),
                );
            }
        }
    }
    out
}
