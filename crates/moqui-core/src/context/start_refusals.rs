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

//! The unsafe settings a production start refuses (plans/archive/Sealed-Secrets.md §3.8, S9): checked on the merged conf
//! before the factory is built, each refusal naming its setting and what to do. The `dev` seal is refused by the seal
//! itself, and an empty `entity-facade@crypt-pass` by the entity facade when it opens, on every instance.

use moqui_lib::node::MNode;

use super::conf_env::{self, Override, Source};
use super::Error;

/// The CORS origins of the webroot webapp: `*` lets any site make credentialed calls.
pub(crate) const ALLOW_ORIGINS: &str = "webapp-list/webapp[webroot]@allow-origins";

/// The artifact types whose tarpit a production instance keeps on: screens, transitions, services and REST paths.
/// Entities and Git repositories ship with theirs off.
pub(crate) const TARPIT_TYPES: [&str; 4] = ["AT_XML_SCREEN", "AT_XML_SCREEN_TRANS", "AT_SERVICE", "AT_REST_PATH"];

/// The decrypt-only alternate pass, which keeps its public sentinel on purpose (S1 skips it as an alternate).
const CRYPT_PASS_OLD: &str = "entity-facade@crypt-pass-old";

/// Whether the merged `conf` is a production start: `instance@purpose` production, outside a test run
/// ([`crate::seal::set_test_run`]), as the seal treats it.
pub(super) fn production(conf: &MNode) -> bool {
    conf_env::conf_attribute(conf, conf_env::PURPOSE) == "production" && !crate::seal::test_run()
}

/// Refuse a production start whose merged `conf` has an unsafe setting ([`refusals`]), every reason in one error.
/// `dotenv_ignored` says the seal put the `runtime/.env` secrets back to the store.
///
/// # Errors
///
/// Lists each refused setting with what to do about it.
pub(super) fn check(conf: &MNode, overrides: &[Override], dotenv_ignored: bool) -> Result<(), Error> {
    if !production(conf) {
        return Ok(());
    }
    let found = refusals(conf, overrides, dotenv_ignored);
    if found.is_empty() {
        return Ok(());
    }
    Err(Error::new(format!(
        "this production instance (instance@purpose) refuses to start: {}",
        found.join("; ")
    )))
}

/// The unsafe settings of `conf` a production start refuses, each a sentence naming the setting:
/// - `allow-origins` with `*`;
/// - a secret an operator gave (the environment, `-D`, a `runtime/.env` the seal still reads) that ends in `CHANGEME`,
///   which the generator cannot replace; one left at `CHANGEME` in the conf files is the store's to answer, and the
///   decrypt-only `crypt-pass-old` keeps its sentinel on purpose;
/// - the tarpit off, or no entry, for screens, transitions, services or REST paths;
/// - plain HTTP bound at a public address with no proxy believed in front.
pub(crate) fn refusals(conf: &MNode, overrides: &[Override], dotenv_ignored: bool) -> Vec<String> {
    let mut found = Vec::new();
    if conf_env::conf_attribute(conf, ALLOW_ORIGINS)
        .split(',')
        .any(|origin| origin.trim() == "*")
    {
        found.push(format!(
            "{ALLOW_ORIGINS} has *, which lets any web site make calls with a user's session; name the origins"
        ));
    }
    for item in overrides {
        if !item.secret || !item.applied() || (dotenv_ignored && item.source == Source::DotEnv) {
            continue;
        }
        let Some(selector) = item.selector.as_deref() else {
            continue;
        };
        let selector = crate::seal::secrets::canonical(selector);
        if selector != CRYPT_PASS_OLD && conf_env::conf_attribute(conf, &selector).ends_with("CHANGEME") {
            found.push(format!(
                "the secret {selector} is still CHANGEME in {} ({}); remove it for a generated or stored one, or set \
                 its value",
                item.source.name(),
                item.name
            ));
        }
    }
    let executions = conf.first_named("artifact-execution-facade");
    for kind in TARPIT_TYPES {
        let on = executions
            .as_ref()
            .and_then(|facade| facade.first_named_attrs("artifact-execution", &[("type", kind)]))
            .is_some_and(|execution| execution.attribute_is("tarpit-enabled", "true"));
        if !on {
            found.push(format!(
                "the tarpit of {kind} is off (artifact-execution-facade/artifact-execution[{kind}]@tarpit-enabled); \
                 turn it on, as the default conf has it"
            ));
        }
    }
    let (switch, bind, proxies) = crate::listeners::PLAIN_HTTP_SELECTORS;
    if crate::listeners::plain_http_public(
        conf_env::switch_on(&conf_env::conf_attribute(conf, switch)),
        &conf_env::conf_attribute(conf, bind),
        &conf_env::conf_attribute(conf, proxies),
    ) {
        found.push(format!(
            "plain HTTP ({switch}) is bound at a public address ({bind}) with no proxy believed in front ({proxies}): \
             sign-ins and sessions would cross the network unencrypted; bind it to 127.0.0.1, name the proxy, or turn \
             it off for HTTPS"
        ));
    }
    found
}

#[cfg(test)]
#[path = "start_refusals_tests.rs"]
mod tests;
