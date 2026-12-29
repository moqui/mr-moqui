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

//! Who owns the target of a HEMP link (plans/archive/Dev-HEMP.md §3.5, "Rules of the walk": a link whose target is not
//! loaded is "not verifiable", not broken). The check and the trace tell a broken link from one not verifiable by this
//! one rule, [`target_loaded`].
//!
//! - A HEMP reference and an artifact named by a location (`screen:component://my-site/...`, `file:component://...`)
//!   name their component: loaded when the index has the component.
//! - An entity, field, relationship, service or REST path is named without its component: its package stands for it
//!   (every segment of the entity's or the service's path but its name: `mantle.order` for
//!   `entity:mantle.order.OrderHeader`, for `field:mantle.order.OrderHeader.statusId`, and for
//!   `service:mantle.order.OrderServices.place#Order`; a REST path's first segment). Loaded when the index has an
//!   artifact of the kind in that package, asked with one bounded query.
//! - A file of the framework's crates (`file:crate://moqui-host/src/smtp.rs`) names its crate, loaded when the index has
//!   any crate's file: a checkout has them, a package none.
//! - Anything else does not tell: not verifiable, as a component not loaded.

use super::Reference;
use crate::autodoc::source::DocIndex;
use crate::index::hemp::CRATE_SCHEME;
use crate::index::ToKind;

/// What owns a link's target, for telling a target not there from one not loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    /// A component the target names (a HEMP reference, a `component://` location).
    Component(String),
    /// A package, by the id prefix its artifacts have (`entity:mantle.order.`) and the package as written
    /// (`mantle.order`).
    Package { prefix: String, package: String },
    /// The name does not tell.
    Unknown,
}

impl Owner {
    /// The component or package, as a problem names it (`component mantle-usl`, `package mantle.order`); `None` when
    /// not known.
    #[must_use]
    pub fn label(&self) -> Option<String> {
        match self {
            Self::Component(component) => Some(format!("component {component}")),
            Self::Package { package, .. } => Some(format!("package {package}")),
            Self::Unknown => None,
        }
    }
}

/// The owner of a link's target written as `to_name`, by how the link names it (`to_kind`: [`ToKind::Hemp`] for a
/// HEMP reference, else an index id or a location).
#[must_use]
pub fn owner_of(to_kind: &str, to_name: &str) -> Owner {
    if to_kind == ToKind::Hemp.as_str() {
        return Reference::parse(to_name)
            .and_then(|reference| reference.component)
            .map_or(Owner::Unknown, Owner::Component);
    }
    if let Some((_, location)) = to_name.split_once("component://") {
        return location
            .split('/')
            .next()
            .filter(|component| !component.is_empty())
            .map_or(Owner::Unknown, |component| Owner::Component(component.to_string()));
    }
    // the framework's Rust: a package has none, so no file of any crate is in its index
    if let Some((before, location)) = to_name.split_once(CRATE_SCHEME) {
        let name = location.split('/').next().unwrap_or_default();
        return Owner::Package {
            prefix: format!("{before}{CRATE_SCHEME}"),
            package: name.to_string(),
        };
    }
    let Some((kind, name)) = to_name.split_once(':') else {
        return Owner::Unknown;
    };
    if crate::index::hemp::is_hemp_kind(kind) {
        return name
            .split_once(':')
            .map_or(Owner::Unknown, |(component, _)| Owner::Component(component.to_string()));
    }
    // every segment but the last of a dotted name
    let parent = |name: &str| name.rsplit_once('.').map(|(parent, _)| parent.to_string());
    let package = match kind {
        "entity" | "view-entity" | "extend-entity" => parent(name),
        "field" => parent(name).and_then(|entity| parent(&entity)),
        "relationship" => name.split_once('@').and_then(|(entity, _)| parent(entity)),
        // the service's path without its verb, then without the service file's name
        "service" => parent(name.split('#').next().unwrap_or(name)).and_then(|path| parent(&path)),
        // a REST path's first segment (`/mantle/orders`): the resource the API's file defines
        "rest" => {
            let first = name.trim_start_matches('/').split('/').next().unwrap_or_default();
            return if first.is_empty() {
                Owner::Unknown
            } else {
                Owner::Package {
                    prefix: format!("rest:/{first}"),
                    package: first.to_string(),
                }
            };
        }
        _ => None,
    };
    let id_kind = match kind {
        "service" => "service",
        _ => "entity",
    };
    package
        .filter(|package| !package.is_empty())
        .map_or(Owner::Unknown, |package| Owner::Package {
            prefix: format!("{id_kind}:{package}."),
            package,
        })
}

/// Whether `owner` is loaded in `index`: `Some(true)` when it is (a link into it that does not resolve is broken),
/// `Some(false)` when not and `None` when the owner is not known (both not verifiable). An index that cannot be read
/// is taken as having it.
#[must_use]
pub fn owner_loaded(index: &dyn DocIndex, owner: &Owner) -> Option<bool> {
    match owner {
        Owner::Component(component) => Some(index.loaded(component)),
        Owner::Package { prefix, .. } => Some(index.has_id_prefix(prefix).unwrap_or(true)),
        Owner::Unknown => None,
    }
}

/// Whether the owner of a link's target ([`owner_of`]) is loaded in `index` ([`owner_loaded`]): the one rule by which
/// the check and the trace call an unresolved link broken (`Some(true)`) or not verifiable (`Some(false)`, `None`).
#[must_use]
pub fn target_loaded(index: &dyn DocIndex, to_kind: &str, to_name: &str) -> Option<bool> {
    owner_loaded(index, &owner_of(to_kind, to_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(to_name: &str) -> Option<(String, String)> {
        match owner_of("id", to_name) {
            Owner::Package { prefix, package } => Some((prefix, package)),
            _ => None,
        }
    }

    #[test]
    fn a_names_package_owns_it_and_a_location_or_reference_its_component() {
        let order = Some(("entity:mantle.order.".to_string(), "mantle.order".to_string()));
        assert_eq!(package("entity:mantle.order.OrderHeader"), order);
        assert_eq!(package("field:mantle.order.OrderHeader.statusId"), order);
        assert_eq!(package("relationship:mantle.order.OrderHeader@Party"), order);
        assert_eq!(
            package("service:mantle.order.OrderServices.place#Order"),
            Some(("service:mantle.order.".to_string(), "mantle.order".to_string()))
        );
        assert_eq!(
            package("rest:/mantle/orders"),
            Some(("rest:/mantle".to_string(), "mantle".to_string()))
        );
        assert_eq!(owner_of("id", "entity:OrderHeader"), Owner::Unknown);
        assert_eq!(
            owner_of("id", "form:component://my-site/screen/A.xml#F"),
            Owner::Component("my-site".to_string())
        );
        assert_eq!(
            owner_of("hemp", "mantle-usl:story/PackShipment#a1b2"),
            Owner::Component("mantle-usl".to_string())
        );
        assert_eq!(
            owner_of("id", "outline:my-site:outline/Pack"),
            Owner::Component("my-site".to_string())
        );
        assert_eq!(
            package("file:crate://moqui-host/src/smtp.rs"),
            Some(("file:crate://".to_string(), "moqui-host".to_string()))
        );
        assert_eq!(owner_of("id", "bogus"), Owner::Unknown);
    }
}
