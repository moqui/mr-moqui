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

//! The production start refusals of plans/archive/Sealed-Secrets.md §3.8 (S9), one test each.

use moqui_lib::node::MNode;

use super::{check, refusals, TARPIT_TYPES};
use crate::context::conf_env::{Outcome, Override, Source};

/// The framework's default conf, as a production start merges it with nothing else.
fn default_conf() -> MNode {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    MNode::parse_file(root.join("runtime/components/base/framework/conf/MoquiDefaultConf.xml")).unwrap()
}

fn webroot(conf: &MNode) -> MNode {
    conf.first_named("webapp-list")
        .and_then(|list| list.first_named_attrs("webapp", &[("name", "webroot")]))
        .unwrap()
}

/// A secret attribute's environment name, applied from `source` (its value already set in the conf).
fn secret_override(name: &str, selector: &str, source: Source) -> Override {
    Override {
        name: name.to_string(),
        source,
        selector: Some(selector.to_string()),
        secret: true,
        outcome: Outcome::Set,
    }
}

#[test]
fn a_default_production_start_is_not_refused() {
    let conf = default_conf();
    assert_eq!(refusals(&conf, &[], false), Vec::<String>::new());
}

#[test]
fn allow_origins_with_a_star_is_refused() {
    let conf = default_conf();
    webroot(&conf).set_attribute("allow-origins", "https://a.example, *");
    let found = refusals(&conf, &[], false);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("allow-origins has *"), "{found:?}");
}

#[test]
fn a_tarpit_off_or_missing_for_screens_transitions_services_or_rest_is_refused() {
    for kind in TARPIT_TYPES {
        let conf = default_conf();
        let facade = conf.first_named("artifact-execution-facade").unwrap();
        facade
            .first_named_attrs("artifact-execution", &[("type", kind)])
            .unwrap()
            .set_attribute("tarpit-enabled", "false");
        let found = refusals(&conf, &[], false);
        assert_eq!(found.len(), 1, "{kind}: {found:?}");
        assert!(found[0].contains(&format!("tarpit of {kind} is off")), "{found:?}");
        // no entry at all is off too
        facade.remove_where(|child| child.attribute_is("type", kind));
        assert_eq!(refusals(&conf, &[], false).len(), 1, "{kind} with no entry");
    }
    // the entity tarpit ships off and is not refused
    let conf = default_conf();
    let entity = conf
        .first_named("artifact-execution-facade")
        .and_then(|facade| facade.first_named_attrs("artifact-execution", &[("type", "AT_ENTITY")]))
        .unwrap();
    assert!(entity.attribute_is("tarpit-enabled", "false"));
    assert!(refusals(&conf, &[], false).is_empty());
}

#[test]
fn a_secret_an_operator_gave_as_changeme_is_refused_and_the_conf_files_placeholder_is_not() {
    let conf = default_conf();
    let selector = "media-server/turn-server@auth-secret";
    // at CHANGEME in the conf files the store answers it
    assert!(refusals(&conf, &[], false).is_empty());
    let name = "moqui_conf__media_server__turn_server__auth_secret";
    let given = [secret_override(name, selector, Source::Environment)];
    let found = refusals(&conf, &given, false);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains(selector) && found[0].contains("the environment"),
        "{found:?}"
    );
    // a runtime/.env value the seal ignored was put back for the store
    let dotenv = [secret_override(name, selector, Source::DotEnv)];
    assert!(refusals(&conf, &dotenv, true).is_empty());
    assert_eq!(refusals(&conf, &dotenv, false).len(), 1);
    // the decrypt-only alternate keeps its public sentinel on purpose
    let old = [secret_override(
        "moqui_conf__entity_facade__crypt_pass_old",
        "entity-facade@crypt-pass-old",
        Source::Environment,
    )];
    assert!(refusals(&conf, &old, false).is_empty());
}

#[test]
fn plain_http_at_a_public_address_with_no_proxy_is_refused() {
    let conf = default_conf();
    let web = webroot(&conf);
    web.set_attribute("http-listen-enabled", "true");
    web.set_attribute("http-bind", "");
    let found = refusals(&conf, &[], false);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("plain HTTP"), "{found:?}");
    web.set_attribute("http-bind", "127.0.0.1");
    assert!(
        refusals(&conf, &[], false).is_empty(),
        "on loopback for a proxy on this machine"
    );
    web.set_attribute("http-bind", "0.0.0.0");
    web.set_attribute("trusted-proxies", "10.0.0.0/8");
    assert!(refusals(&conf, &[], false).is_empty(), "a proxy believed in front");
}

#[test]
fn an_instance_that_is_not_production_starts_with_them() {
    let conf = default_conf();
    webroot(&conf).set_attribute("allow-origins", "*");
    conf.first_named("instance").unwrap().set_attribute("purpose", "dev");
    check(&conf, &[], false).unwrap();
    conf.first_named("instance")
        .unwrap()
        .set_attribute("purpose", "production");
    if !crate::seal::test_run() {
        let refused = check(&conf, &[], false).unwrap_err().to_string();
        assert!(
            refused.contains("refuses to start") && refused.contains("allow-origins"),
            "{refused}"
        );
    }
}
