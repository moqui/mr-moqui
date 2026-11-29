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

use super::*;

/// Each service has a name of its own, a selector that parses, and is listed under the first listener that carries it.
#[test]
fn each_service_has_a_name_of_its_own_and_a_selector() {
    let mut names: Vec<&str> = SUB_SERVICES.iter().map(|service| service.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), SUB_SERVICES.len());
    for service in SUB_SERVICES {
        assert!(
            moqui_lib::node::path::AttrPath::parse(service.selector).is_ok(),
            "{}",
            service.selector
        );
        assert!(!service.listeners.is_empty(), "{}", service.name);
    }
    assert_eq!(
        sub_service("https", " NOTWS ").map(|service| service.selector),
        Some(NOTWS.selector)
    );
    assert_eq!(sub_service("HTTP", "dav"), Some(&DAV));
    assert_eq!(sub_service("gRPC", "otlp-grpc"), Some(&OTLP_GRPC));
    assert_eq!(sub_service("gRPC", "dav"), None, "the gRPC listener carries no DAV");
    assert_eq!(sub_service("SSH", "notws"), None);
    assert_eq!(sub_service("SSH", "sftp"), Some(&SSH_SFTP));
    assert_eq!(sub_service("HTTPS", "ci-runner"), Some(&CI_RUNNER));
    assert_eq!(
        sub_service("HTTP", "ci-runner").map(|service| service.selector),
        Some("git-ci@runner-enabled")
    );
}

/// Each service's [`SubService::shipped_on`] is what `MoquiDefaultConf.xml` ships: its switch's value there read as the
/// switch reads it, or the reading's default where the file writes none (DAV, whose element it does not write); SSH's
/// four on, XMPP over WebSocket and the agent protocols off, the CI runner REST on, `/agentws` on a dev instance only.
#[test]
fn each_service_is_shipped_as_the_default_conf_writes_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/framework/conf/MoquiDefaultConf.xml");
    let conf = moqui_lib::node::MNode::parse_file(&path).unwrap();
    for service in SUB_SERVICES {
        let written = match service.reading {
            Reading::Switch { path, attr, .. } | Reading::Flag { path, attr, .. } => path
                .split('/')
                .try_fold(conf.clone(), |node, step| node.first_named(step))
                .and_then(|node| node.attribute(attr)),
            Reading::Endpoint { path, .. } => conf
                .first_named("webapp-list")
                .and_then(|list| list.first_named_attrs("webapp", &[("name", "webroot")]))
                .and_then(|webroot| webroot.first_named_attrs("endpoint", &[("path", path)]))
                .and_then(|endpoint| endpoint.attribute("enabled")),
        };
        let shipped = match (&written, service.reading) {
            // an empty value of a switch reads off, but the file writes each of SSH's and XMPP's
            (Some(value), _) => service.value_on(value),
            (None, Reading::Switch { .. }) => panic!("{} is not written in the default conf", service.selector),
            (None, _) => service.value_on(""),
        };
        assert_eq!(service.shipped_on(), shipped, "{} ({written:?})", service.selector);
    }
    for service in [
        SSH_TUI, SSH_SFTP, SSH_GIT, SSH_SHELL, DAV, NOTWS, CI_RUNNER, GIT_HTTP, OTLP,
    ] {
        assert!(service.shipped_on(), "{}", service.name);
    }
    for service in [XMPP_WEBSOCKET, MCP, A2A, GATEWAY, WEBHOOKS, OTLP_GRPC] {
        assert!(!service.shipped_on(), "{}", service.name);
    }
    assert_eq!(AGENTWS.shipped_on(), crate::devtools::is_dev_instance());
}

/// A switch reads the running conf as its route does: a flag `true` or `false` with its default otherwise, an endpoint
/// `true`, `false` or `dev` with its default when the conf gives none, and a service under another off while that one
/// is.
#[test]
fn a_switch_reads_the_running_conf_with_its_default() {
    let context = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf>
            <webapp-list><webapp name="webroot"><endpoint path="/notws" enabled="false"/></webapp></webapp-list>
            <llm-facade enabled="false"><mcp server-enabled="true"/><a2a enabled="true"/></llm-facade>
            <git-server http-enabled="maybe"/>
            <telemetry><receiver enabled="false" grpc-enabled="true"/></telemetry>
        </moqui-conf>"#,
    );
    let factory = context.factory();
    assert!(!NOTWS.on(factory));
    assert!(TERMWS.on(factory), "no endpoint is its default, true");
    assert_eq!(AGENTWS.on(factory), crate::devtools::is_dev_instance(), "dev");
    assert!(DAV.on(factory), "no dav-server is its default, true");
    assert!(GIT_HTTP.on(factory), "a value that is no flag is its default");
    assert!(MCP.switched_on(factory) && !MCP.under_on(factory) && !MCP.on(factory));
    assert!(!A2A.on(factory), "under the facade too");
    assert!(!GATEWAY.switched_on(factory), "off by default");
    assert!(!OTLP.on(factory));
    assert!(
        OTLP_GRPC.switched_on(factory) && !OTLP_GRPC.on(factory),
        "under the receiver"
    );

    // how a value a change would write reads
    assert!(DAV.value_on("") && DAV.value_on("true") && !DAV.value_on(" false "));
    assert!(!MCP.value_on("") && MCP.value_on("true") && !MCP.value_on("TRUE"));
    assert!(NOTWS.value_on("") && !NOTWS.value_on("off"));
    assert_eq!(AGENTWS.value_on(""), crate::devtools::is_dev_instance());
    assert!(AGENTWS.value_on("true"));
    assert!(SSH_SFTP.value_on("TRUE") && !SSH_SFTP.value_on(""));
}

/// What the host built is told once, and a service it did not build is listed as not in this build.
#[test]
fn a_service_the_host_did_not_build_is_said_so() {
    let context = ExecutionContextFactory::test_context();
    let factory = context.factory();
    assert_eq!(built(factory, &DAV), None, "no host said");
    set_built(factory, vec!["dav", "notws"]);
    assert_eq!(built(factory, &DAV), Some(true));
    assert_eq!(built(factory, &MCP), Some(false));
}
