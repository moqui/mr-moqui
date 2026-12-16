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

use moqui_core::entity::crypto::{self, CryptConfig};

use super::*;

fn crypt() -> CryptConfig {
    CryptConfig {
        pass: "isolated-snapshot-test".into(),
        salt: "20201202".into(),
        iterations: 10,
        algorithm: "PBEWithHmacSHA256AndAES_128".into(),
    }
}

/// The rows of each table, `column=value ...`; `@text` is Java's ciphertext of `text`.
fn source(set: &Set, rows: &[(&str, &[&str])]) -> MemorySource {
    let mut tables: Vec<Table> = set.mappings.iter().map(|m| m.table.clone()).collect();
    tables.sort_by(|a, b| a.name.cmp(&b.name));
    tables.dedup_by(|a, b| a.name == b.name);
    let tables = tables
        .into_iter()
        .map(|t| {
            let texts = rows
                .iter()
                .find(|(name, _)| *name == t.name)
                .map_or(&[][..], |(_, texts)| *texts);
            let parsed = texts
                .iter()
                .map(|text| {
                    let mut row = named(&t, &text.replace('@', "SEALED"));
                    for value in row.values_mut() {
                        if let Some(plain) = value.as_str().and_then(|v| v.strip_prefix("SEALED")) {
                            *value = Value::string(crypto::encrypt(plain, &crypt()).unwrap());
                        }
                    }
                    row
                })
                .collect();
            (t, parsed)
        })
        .collect();
    MemorySource::new(tables)
}

fn tables() -> MemorySource {
    let names = [
        ("payment_gateway_config", "payment_gateway_config_id", "payment_gateway_type_enum_id description authorize_service_name capture_service_name release_service_name refund_service_name details_service_name system_message_remote_id last_updated_stamp"),
        ("payment_gateway_authorize_net", "payment_gateway_config_id", "transaction_url login tran_key duplicate_window"),
        ("payment_gateway_pay_trace", "payment_gateway_config_id", "host_name username password integrator_id"),
    ];
    MemorySource::new(
        names
            .map(|(name, key, columns)| (shared::table(name, key, columns), vec![]))
            .to_vec(),
    )
}

#[test]
fn a_gateway_login_moves_to_its_remote_sealed_by_the_target_and_an_installed_config_stays() {
    let shape = shared::table("t", "paymentGatewayConfigId", "paymentGatewayTypeEnumId");
    let installed = Held(
        [
            ("TEST_APPROVE", "PgtTest"),
            ("KEPT", "PgtAuthorizeNet"),
            ("LIVE", "PgtAuthorizeNet"),
            ("OTHER", "PgtTest"),
        ]
        .map(|(id, kind)| {
            let text = format!("paymentGatewayConfigId={id} paymentGatewayTypeEnumId={kind}");
            ("mantle.account.method.PaymentGatewayConfig", named(&shape, &text))
        })
        .to_vec(),
    );
    let mut probe = tables();
    let (set, mut mapper) = frozen(
        "java-gateways",
        "gateways",
        gateways::prepare(&mut probe, &installed, Some(crypt())).unwrap(),
    );
    let mut src = source(
        &set,
        &[
            (
                "payment_gateway_config",
                &[
                    "payment_gateway_config_id=ANET payment_gateway_type_enum_id=PgtAuthorizeNet authorize_service_name=AuthorizeServices.authorize#Payment",
                    "payment_gateway_config_id=BROKEN payment_gateway_type_enum_id=PgtPayTrace",
                    "payment_gateway_config_id=KEPT payment_gateway_type_enum_id=PgtAuthorizeNet",
                    "payment_gateway_config_id=LIVE payment_gateway_type_enum_id=PgtAuthorizeNet",
                    "payment_gateway_config_id=LONELY payment_gateway_type_enum_id=PgtAuthorizeNet",
                    "payment_gateway_config_id=OTHER payment_gateway_type_enum_id=PgtPayTrace",
                    "payment_gateway_config_id=PT payment_gateway_type_enum_id=PgtPayTrace",
                    "payment_gateway_config_id=TEST_APPROVE payment_gateway_type_enum_id=PgtTest",
                    "payment_gateway_config_id=TEST_DECLINE payment_gateway_type_enum_id=PgtTest",
                    "payment_gateway_config_id=WEIRD payment_gateway_type_enum_id=PgtAuthorizeNet",
                ],
            ),
            (
                "payment_gateway_authorize_net",
                &[
                    "payment_gateway_config_id=ANET transaction_url=https://secure.authorize.net/gateway/transact.dll login=@api-login tran_key=@tran-key duplicate_window=120",
                    "payment_gateway_config_id=KEPT transaction_url=https://test.authorize.net/gateway/transact.dll",
                    "payment_gateway_config_id=LIVE transaction_url=https://secure.authorize.net/gateway/transact.dll login=@live",
                    "payment_gateway_config_id=WEIRD transaction_url=https://payments.example.org/gateway login=@x",
                ],
            ),
            (
                "payment_gateway_pay_trace",
                &[
                    "payment_gateway_config_id=BROKEN host_name=api.paytrace.com username=not-ciphertext",
                    "payment_gateway_config_id=OTHER host_name=api.sandbox.paytrace.com",
                    "payment_gateway_config_id=PT host_name=api.paytrace.com username=@pt-user password=@pt-pass integrator_id=@INT123",
                ],
            ),
        ],
    );
    let file = File::new();
    let mut sink = Sink::default();
    let mut j = file.open(&set, "gateways", true);
    run(&set, &mut src, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    let get = |id: &Value| sink.rows[&encode(std::slice::from_ref(id)).unwrap()].clone();
    let remote = j
        .resolve("payment_gateway_authorize_net_remote", &[Value::string("ANET")])
        .unwrap()
        .unwrap();
    let login = get(&remote[0]);
    // plain here: the target's entity facade seals the remote's password as it writes it
    assert_eq!(login["username"].as_str(), Some("api-login"));
    assert_eq!(login["password"].as_str(), Some("tran-key"));
    // Java's AIM endpoint becomes MR's JSON API of the same environment, with the seed remote's webhook settings
    assert_eq!(
        login["sendUrl"].as_str(),
        Some("https://api.authorize.net/xml/v1/request.api")
    );
    assert_eq!(login["usageCode"].as_str(), Some("P"));
    assert_eq!(login["systemMessageTypeId"].as_str(), Some("AuthorizeNetWebhook"));
    assert_eq!(login["messageAuthEnumId"].as_str(), Some("SmatHmacSha512"));
    // the configuration is written before its options, which share its key
    let config = |id: &str| get(&Value::string(id));
    let anet = config("ANET");
    assert_eq!(anet["systemMessageRemoteId"], remote[0]);
    assert_eq!(
        anet["authorizeServiceName"].as_str(),
        Some("mantle.ext.account.gateway.AuthorizeNetServices.authorize#Payment")
    );
    let options = &sink.rows[&format!(
        "mantle.account.method.PaymentGatewayAuthorizeNet:{}",
        encode(&[Value::string("ANET")]).unwrap()
    )];
    assert_eq!(options["duplicateWindow"].as_str(), Some("120"));
    assert!(!options.contains_key("login") && !options.contains_key("tranKey"));
    // PayTrace's host becomes the remote's base URL and its integrator id is opened onto its options
    let pt = j
        .resolve("payment_gateway_pay_trace_remote", &[Value::string("PT")])
        .unwrap()
        .unwrap();
    assert_eq!(get(&pt[0])["sendUrl"].as_str(), Some("https://api.paytrace.com"));
    assert_eq!(get(&pt[0])["usageCode"].as_str(), Some("P"));
    assert_eq!(get(&pt[0])["password"].as_str(), Some("pt-pass"));
    let trace = &sink.rows[&format!(
        "mantle.account.method.PaymentGatewayPayTrace:{}",
        encode(&[Value::string("PT")]).unwrap()
    )];
    assert_eq!(trace["integratorId"].as_str(), Some("INT123"));
    // a login that does not open fails alone, and its configuration waits for it
    assert_eq!(
        reason(&j, "payment_gateway_pay_trace_remote", &["BROKEN"]),
        "source-decryption"
    );
    assert!(reason(&j, "payment_gateway_config", &["BROKEN"]).contains("payment_gateway_pay_trace_remote"));
    // the test gateway both seed is the target's own; one the target lacks is written
    assert_eq!(reason(&j, "payment_gateway_config", &["TEST_APPROVE"]), "written");
    assert!(!sink.rows.keys().any(|key| key.contains("TEST_APPROVE")));
    assert_eq!(
        config("TEST_DECLINE")["paymentGatewayTypeEnumId"].as_str(),
        Some("PgtTest")
    );
    // an endpoint of neither environment, and a gateway with no login row
    assert_eq!(
        reason(&j, "payment_gateway_authorize_net_remote", &["WEIRD"]),
        "gateway_endpoint_unknown"
    );
    assert_eq!(
        reason(&j, "payment_gateway_config", &["LONELY"]),
        "gateway_login_missing"
    );
    // installed with no Java login: the target's own, its remote and options left out
    assert_eq!(reason(&j, "payment_gateway_config", &["KEPT"]), "written");
    for mapping in ["payment_gateway_authorize_net_remote", "payment_gateway_authorize_net"] {
        assert_eq!(reason(&j, mapping, &["KEPT"]), "config-installed");
        // installed while Java holds a login, which is never dropped unseen
        assert_eq!(reason(&j, mapping, &["LIVE"]), "installed-config-differs");
    }
    assert_eq!(
        reason(&j, "payment_gateway_config", &["LIVE"]),
        "installed-config-differs"
    );
    // installed as another type
    assert_eq!(
        reason(&j, "payment_gateway_config", &["OTHER"]),
        "installed-config-differs"
    );

    // without the source's key a login is not imported
    let (set, mut mapper) = frozen(
        "java-gateways",
        "gateways",
        gateways::prepare(&mut tables(), &NOTHING, None).unwrap(),
    );
    let file = File::new();
    let mut j = file.open(&set, "keyless", true);
    run(&set, &mut src, &mut j, &mut mapper, &mut Sink::default(), 2, |_| Ok(())).unwrap();
    assert_eq!(
        reason(&j, "payment_gateway_authorize_net_remote", &["ANET"]),
        "source-key-missing"
    );
    // a source without the components has no extension tables, and no mappings of them
    let mut bare = MemorySource::new(vec![(gateways_config(), vec![])]);
    let (mappings, _) = gateways::prepare(&mut bare, &NOTHING, None).unwrap();
    assert_eq!(
        mappings.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
        ["payment_gateway_config"]
    );
}

fn gateways_config() -> Table {
    let mut all = tables();
    all.data.remove(0).0
}
