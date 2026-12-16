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

//! Payment gateway configurations with their Authorize.Net and PayTrace options (plans/archive/data-model-review/Accounting.md
//! 6.7 and 7). Java kept each gateway's login on its extension row, encrypted; MR keeps it on the configuration's
//! `SystemMessageRemote`, so each extension row also gives a remote under an id made from its configuration's, with the
//! login opened by the Java key (the source settings' `crypt`) and sealed again by the target, as `java-identifications`
//! does with an identification's value. The configuration names that remote and the MR services of its gateway. An
//! extension row keeps only its non-secret options: Authorize.Net's duplicate window, PayTrace's integrator id (opened
//! too: it is no credential in MR).
//!
//! The endpoint is the one MR calls, by the host Java named: Authorize.Net's AIM URL (`.../gateway/transact.dll`) becomes
//! the JSON API (`xml/v1/request.api`) of the sandbox or production, with the usage code and the webhook's message type
//! and signature as the seed's `AuthorizeNetSandbox` remote has them; PayTrace's host its sandbox or production API. A
//! host of neither fails as `gateway_endpoint_unknown`, and a configuration of either type with no extension row as
//! `gateway_login_missing`.
//!
//! A configuration the target installs (the test gateways both seed) is the target's own when it is of the same type and
//! Java's row holds no login, and its remote and options are left out (`config-installed`). One of another type, or one
//! whose Java row has a login, fails as `installed-config-differs`: an operator's credentials are never dropped unseen. A
//! source without the Authorize.Net or PayTrace component has no such table, and the set leaves its mappings out.

use std::collections::BTreeMap;

use moqui_core::entity::crypto::CryptConfig;
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

use super::{
    java_secret,
    overlap::Installed,
    shared::{camel, field, java_id, project_columns, table, Pages},
    Journal, Mapper, Mapping, Outcome, SnapshotSource, Table,
};

const CONFIG: &str = "mantle.account.method.PaymentGatewayConfig";
const REMOTE: &str = "moqui.service.message.SystemMessageRemote";

/// A gateway whose login moved to the remote.
struct Gateway {
    table: &'static str,
    entity: &'static str,
    /// Its `PaymentGatewayType`.
    kind: &'static str,
    description: &'static str,
    /// MR's services of the gateway, in `mantle.ext.account.gateway`.
    services: &'static str,
    /// The Java column of the endpoint, and the encrypted username and password.
    endpoint: &'static str,
    username: &'static str,
    password: &'static str,
    /// The columns the extension row keeps; an encrypted one is opened.
    keeps: &'static [(&'static str, bool)],
    columns: &'static str,
    /// MR's endpoint and usage code for the host Java named.
    endpoint_of: fn(&str) -> Option<(&'static str, &'static str)>,
    /// What the remote has besides, as the seed's remote of the gateway.
    remote: &'static [(&'static str, &'static str)],
}

/// The host of a URL or of a bare host name, in lower case.
fn host(endpoint: &str) -> String {
    let rest = endpoint.split_once("://").map_or(endpoint, |(_, rest)| rest);
    rest.split(['/', ':', '?'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn authorize_net(endpoint: &str) -> Option<(&'static str, &'static str)> {
    match host(endpoint).as_str() {
        "test.authorize.net" | "apitest.authorize.net" => {
            Some(("https://apitest.authorize.net/xml/v1/request.api", "T"))
        }
        "secure.authorize.net" | "secure2.authorize.net" | "api.authorize.net" | "api2.authorize.net" => {
            Some(("https://api.authorize.net/xml/v1/request.api", "P"))
        }
        _ => None,
    }
}

fn pay_trace(endpoint: &str) -> Option<(&'static str, &'static str)> {
    match host(endpoint).as_str() {
        "api.sandbox.paytrace.com" => Some(("https://api.sandbox.paytrace.com", "T")),
        "api.paytrace.com" => Some(("https://api.paytrace.com", "P")),
        _ => None,
    }
}

const GATEWAYS: [Gateway; 2] = [
    Gateway {
        table: "payment_gateway_authorize_net",
        entity: "mantle.account.method.PaymentGatewayAuthorizeNet",
        kind: "PgtAuthorizeNet",
        description: "Authorize.Net",
        services: "AuthorizeNetServices",
        endpoint: "transaction_url",
        username: "login",
        password: "tran_key",
        keeps: &[("duplicate_window", false)],
        columns: "transaction_url login tran_key duplicate_window",
        endpoint_of: authorize_net,
        remote: &[
            ("systemMessageTypeId", "AuthorizeNetWebhook"),
            ("messageAuthEnumId", "SmatHmacSha512"),
            ("authHeaderName", "X-ANET-Signature"),
        ],
    },
    Gateway {
        table: "payment_gateway_pay_trace",
        entity: "mantle.account.method.PaymentGatewayPayTrace",
        kind: "PgtPayTrace",
        description: "PayTrace",
        services: "PayTraceServices",
        endpoint: "host_name",
        username: "username",
        password: "password",
        keeps: &[("integrator_id", true)],
        columns: "host_name username password integrator_id",
        endpoint_of: pay_trace,
        remote: &[],
    },
];

fn config() -> Table {
    table(
        "payment_gateway_config",
        "payment_gateway_config_id",
        "payment_gateway_type_enum_id description authorize_service_name capture_service_name release_service_name \
         refund_service_name details_service_name system_message_remote_id last_updated_stamp",
    )
}

/// The remote of a configuration's gateway login.
fn remote_id(config: &str) -> Value {
    java_id("GR", &[config])
}

pub(super) fn prepare<'a>(
    source: &mut dyn SnapshotSource,
    target: &'a dyn Installed,
    crypt: Option<CryptConfig>,
) -> Result<(Vec<Mapping>, impl Mapper + 'a), Error> {
    let mut present = Vec::new();
    for gateway in &GATEWAYS {
        let wanted = table(gateway.table, "payment_gateway_config_id", gateway.columns);
        if source
            .table("public", gateway.table, &wanted.columns, &wanted.key)
            .is_ok()
        {
            present.push(gateway.table);
        }
    }
    let of = |name: &str, entity: &str, role: &str, table: Table| Mapping {
        name: name.into(),
        entity: entity.into(),
        role: role.into(),
        table,
    };
    let mut mappings = Vec::new();
    for gateway in GATEWAYS.iter().filter(|g| present.contains(&g.table)) {
        let t = table(gateway.table, "payment_gateway_config_id", gateway.columns);
        mappings.push(of(&format!("{}_remote", gateway.table), REMOTE, "remote", t));
    }
    mappings.push(of("payment_gateway_config", CONFIG, "primary", config()));
    for gateway in GATEWAYS.iter().filter(|g| present.contains(&g.table)) {
        let t = table(gateway.table, "payment_gateway_config_id", gateway.columns);
        mappings.push(of(gateway.table, gateway.entity, "primary", t));
    }
    Ok((
        mappings,
        Gateways {
            target,
            crypt,
            logins: BTreeMap::new(),
        },
    ))
}

struct Gateways<'a> {
    target: &'a dyn Installed,
    crypt: Option<CryptConfig>,
    /// The configurations with an extension row, by id: whether it holds a login.
    logins: BTreeMap<String, bool>,
}

impl Gateways<'_> {
    /// A Java encrypted value, plain; `Null` stays `Null`.
    fn open(&self, source: &ValueMap, column: &str) -> Result<Value, &'static str> {
        if source[column].is_null() {
            return Ok(Value::Null);
        }
        let crypt = self.crypt.as_ref().ok_or("source-key-missing")?;
        java_secret(&source[column], crypt, &[]).map_err(|_| "source-decryption")
    }

    /// What a configuration the target installs comes to: none when it installs none; the target's own when of the same
    /// type with no Java login (`own`: the configuration's, else `config-installed`), and `installed-config-differs`
    /// otherwise.
    fn held(&self, id: &Value, kind: Option<&str>, own: Outcome) -> Result<Option<Outcome>, Error> {
        let login = self
            .logins
            .get(id.as_str().unwrap_or_default())
            .copied()
            .unwrap_or(false);
        Ok(match self.installed(id, kind)? {
            None => None,
            Some(true) if !login => Some(own),
            Some(_) => Some(Outcome::Failed("installed-config-differs")),
        })
    }

    /// Whether the target installs the configuration, and if so whether of this type.
    fn installed(&self, id: &Value, kind: Option<&str>) -> Result<Option<bool>, Error> {
        let mut held = None;
        let fields = ["paymentGatewayConfigId", "paymentGatewayTypeEnumId"].map(String::from);
        self.target
            .rows(CONFIG, &fields, Some(("paymentGatewayConfigId", id)), &mut |saved| {
                held = Some(saved["paymentGatewayTypeEnumId"].as_str() == kind);
                Ok(())
            })?;
        Ok(held)
    }

    fn remote(&self, gateway: &Gateway, source: &ValueMap) -> Result<Outcome, Error> {
        // an installed configuration keeps its own remote
        let installed = Outcome::Excluded("config-installed");
        if let Some(held) = self.held(&source["payment_gateway_config_id"], Some(gateway.kind), installed)? {
            return Ok(held);
        }
        let config = field(source, "payment_gateway_config_id").unwrap_or_default();
        let (username, password) = match (self.open(source, gateway.username), self.open(source, gateway.password)) {
            (Ok(username), Ok(password)) => (username, password),
            (Err(reason), _) | (_, Err(reason)) => return Ok(Outcome::Failed(reason)),
        };
        let Some((endpoint, usage)) = field(source, gateway.endpoint).and_then(gateway.endpoint_of) else {
            return Ok(Outcome::Failed("gateway_endpoint_unknown"));
        };
        let id = remote_id(config);
        let mut row = ValueMap::default();
        for (name, value) in [
            ("systemMessageRemoteId", id.clone()),
            (
                "description",
                Value::string(format!("{} of {config}, imported", gateway.description)),
            ),
            ("sendUrl", Value::string(endpoint)),
            ("usageCode", Value::string(usage)),
            ("username", username),
            ("password", password),
        ] {
            row.insert(name.into(), value);
        }
        for (name, value) in gateway.remote {
            row.insert((*name).into(), Value::string(*value));
        }
        Ok(Outcome::Write { key: vec![id], row })
    }

    fn config(&self, source: &ValueMap, j: &Journal) -> Result<Outcome, Error> {
        let id = source["payment_gateway_config_id"].clone();
        let kind = field(source, "payment_gateway_type_enum_id");
        // the target's own services and remote stay
        if let Some(held) = self.held(&id, kind, Outcome::Reconciled(vec![id.clone()]))? {
            return Ok(held);
        }
        let gateway = GATEWAYS.iter().find(|g| Some(g.kind) == kind);
        let mut row = project_columns(source);
        if let Some(gateway) = gateway {
            // its login was on the extension row: with none it would wait for a remote that never comes
            if !self.logins.contains_key(id.as_str().unwrap_or_default()) {
                return Ok(Outcome::Failed("gateway_login_missing"));
            }
            let mapping = format!("{}_remote", gateway.table);
            if j.resolve(&mapping, std::slice::from_ref(&id))?.is_none() {
                return Ok(Outcome::Blocked { mapping, key: vec![id] });
            }
            let config = id.as_str().unwrap_or_default();
            row.insert("systemMessageRemoteId".into(), remote_id(config));
            let service = |verb: &str| Value::string(format!("mantle.ext.account.gateway.{}.{verb}", gateway.services));
            for (name, verb) in [
                ("authorizeServiceName", "authorize#Payment"),
                ("captureServiceName", "capture#Payment"),
                ("releaseServiceName", "release#Payment"),
                ("refundServiceName", "refund#Payment"),
                ("detailsServiceName", "get#PaymentGatewayDetails"),
            ] {
                row.insert(name.into(), service(verb));
            }
        }
        Ok(Outcome::Write { key: vec![id], row })
    }

    fn options(&self, gateway: &Gateway, source: &ValueMap, j: &Journal) -> Result<Outcome, Error> {
        let id = source["payment_gateway_config_id"].clone();
        if let Some(held) = self.held(&id, Some(gateway.kind), Outcome::Excluded("config-installed"))? {
            return Ok(held);
        }
        if j.resolve("payment_gateway_config", std::slice::from_ref(&id))?
            .is_none()
        {
            return Ok(Outcome::Blocked {
                mapping: "payment_gateway_config".into(),
                key: vec![id],
            });
        }
        let mut row = ValueMap::default();
        row.insert("paymentGatewayConfigId".into(), id.clone());
        for (column, secret) in gateway.keeps {
            let value = if *secret {
                match self.open(source, column) {
                    Ok(value) => value,
                    Err(reason) => return Ok(Outcome::Failed(reason)),
                }
            } else {
                source[*column].clone()
            };
            row.insert(camel(column), value);
        }
        Ok(Outcome::Write { key: vec![id], row })
    }
}

impl Mapper for Gateways<'_> {
    /// Which configurations have an extension row, and which of those a login.
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        _: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        self.logins.clear();
        for m in mappings.iter().filter(|m| m.role == "remote") {
            let gateway = GATEWAYS
                .iter()
                .find(|g| g.table == m.table.name)
                .ok_or_else(|| Error::new(format!("Unknown gateway mapping {}", m.name)))?;
            let mut pages = Pages::new(&m.table, limit);
            while let Some(page) = pages.next(source)? {
                for row in page {
                    let login = [gateway.username, gateway.password]
                        .iter()
                        .any(|column| field(&row, column).is_some_and(|value| !value.is_empty()));
                    let id = field(&row, "payment_gateway_config_id").unwrap_or_default();
                    self.logins.insert(id.to_owned(), login);
                }
            }
        }
        Ok(())
    }

    fn project(&mut self, m: &Mapping, source: &ValueMap, _: Option<&[Value]>, j: &Journal) -> Result<Outcome, Error> {
        if m.name == "payment_gateway_config" {
            return self.config(source, j);
        }
        let gateway = GATEWAYS
            .iter()
            .find(|g| g.table == m.table.name)
            .ok_or_else(|| Error::new(format!("Unknown gateway mapping {}", m.name)))?;
        if m.role == "remote" {
            self.remote(gateway, source)
        } else {
            self.options(gateway, source, j)
        }
    }
}
