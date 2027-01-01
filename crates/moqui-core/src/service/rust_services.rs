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

//! Function registry for `type="rust"` services. Each function registers under its Rust path, down to the function
//! name (`moqui_core::service::tools::print_document`). The service element's `location` is that path.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use crate::entity::EntityFacade;

/// A Rust service body. The service name stays on the definition; the pointer is the `location`.
pub type RustServiceFn = fn(&BTreeMap<String, Value>, &EntityFacade) -> Result<BTreeMap<String, Value>, LibError>;

/// Register `$function` under `module_path!() + "::" + its name`. A second insert of that path is an error.
/// Exported for moqui-llm's services (crate::llm_hooks).
#[doc(hidden)]
#[macro_export]
macro_rules! rust_service {
    ($map:expr, $function:ident) => {{
        let location: &'static str = concat!(module_path!(), "::", stringify!($function));
        debug_assert_eq!(location, ::std::any::type_name_of_val(&$function));
        if $map.insert(location, $function).is_some() {
            Err(format!("duplicate rust service {location}"))
        } else {
            Ok(())
        }
    }};
}

static REGISTRY: OnceLock<BTreeMap<&'static str, RustServiceFn>> = OnceLock::new();

/// The Rust service locations of the features a build may leave out (docs/Build-Test.md), by path prefix; the first
/// prefix that matches decides. A service at one of these locations still loads in a build without the feature, and a
/// call reports that the feature is not built into this host.
const FEATURE_LOCATIONS: &[(&str, &str, bool)] = &[
    ("moqui_core::service::images::", "image", cfg!(feature = "image")),
    ("moqui_core::service::spreadsheet::", "xlsx", cfg!(feature = "xlsx")),
];

/// The feature `location` belongs to when this build leaves that feature out.
pub(crate) fn missing_feature(location: &str) -> Option<&'static str> {
    FEATURE_LOCATIONS
        .iter()
        .find(|(prefix, _, _)| location.starts_with(prefix))
        .and_then(|(_, feature, built)| (!built).then_some(*feature))
        .or_else(|| crate::extension::missing_feature(location))
        .or_else(|| (location.starts_with("moqui_llm::") && !crate::llm_hooks::linked()).then_some("llm"))
}

/// The function registered at `location`, once every module has registered.
pub(crate) fn get(location: &str) -> Option<RustServiceFn> {
    registry().get(location).copied()
}

/// Whether a function of the crate `name` is registered.
pub(crate) fn has_crate(name: &str) -> bool {
    registry()
        .keys()
        .any(|location| location.split("::").next() == Some(name))
}

fn registry() -> &'static BTreeMap<&'static str, RustServiceFn> {
    REGISTRY.get_or_init(build)
}

fn build() -> BTreeMap<&'static str, RustServiceFn> {
    let mut map = BTreeMap::new();
    let mut errors = Vec::new();
    for result in [
        super::account_policy::register(&mut map),
        super::backup::register(&mut map),
        super::bucket::register(&mut map),
        crate::document::register(&mut map),
        crate::context::directory_tree::register(&mut map),
        crate::context::server_directory::register(&mut map),
        super::content::register(&mut map),
        super::object_store::register(&mut map),
        super::expressions::register(&mut map),
        super::external_agent::register(&mut map),
        super::contacts::register(&mut map),
        super::system_sync::register(&mut map),
        super::sso::register(&mut map),
        super::sso_app::register(&mut map),
        super::tools::register(&mut map),
        #[cfg(feature = "image")]
        super::images::register(&mut map),
        #[cfg(feature = "xlsx")]
        super::spreadsheet::register(&mut map),
        super::photo::register(&mut map),
        super::sound::register(&mut map),
        super::subtitle::register(&mut map),
        super::derived::register(&mut map),
        super::book::register(&mut map),
        super::shell::register(&mut map),
        super::initial_admin::register(&mut map),
        super::user_keys::register(&mut map),
        super::recent_auth::register(&mut map),
        super::sign_in_policy::register(&mut map),
        super::protocol_admin::register(&mut map),
        super::web_protection::register(&mut map),
        super::keys::register(&mut map),
        super::key_age::register(&mut map),
        super::secret_access::register(&mut map),
        super::listeners::register(&mut map),
        super::chat_keys::register(&mut map),
        super::chat::register(&mut map),
        super::call_media::register(&mut map),
        super::room_call::register(&mut map),
        super::sip_credential::register(&mut map),
        super::speech::register(&mut map),
        super::chat_link::register(&mut map),
        super::chat_rendition::register(&mut map),
        super::chat_bridge::register(&mut map),
        super::chat_command::register(&mut map),
        super::mesh_admin::register(&mut map),
        super::chat_push::register(&mut map),
        super::chat_expiry::register(&mut map),
        super::chat_schedule::register(&mut map),
        super::web_push::register(&mut map),
        super::edge::register(&mut map),
        super::client_lan::register(&mut map),
        super::clock_sync::register(&mut map),
        crate::resource::malware::services::register(&mut map),
        crate::resource::upload::register(&mut map),
        super::edge_claims::register(&mut map),
        crate::llm_hooks::get().map_or(Ok(()), |hooks| (hooks.register_services)(&mut map)),
    ] {
        if let Err(error) = result {
            errors.push(error);
        }
    }
    for extension in crate::extension::linked() {
        if let Err(error) = (extension.register_services)(&mut map) {
            errors.push(error);
        }
    }
    assert!(errors.is_empty(), "rust service registry: {}", errors.join("; "));
    map
}

#[cfg(test)]
#[path = "rust_services_tests.rs"]
mod tests;
