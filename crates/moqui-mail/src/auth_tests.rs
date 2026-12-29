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

//! Mail authentication with fixed DNS records and no queries ([`Records::offline`]): a message this module signed
//! verifies, SPF and DMARC pass for an aligned sender, a changed body or an unlisted client fails DMARC and the domain's
//! policy decides; the head rewrite drops forged results and spam fields.

use std::sync::{Arc, OnceLock};

use super::*;

/// One key for the tests of this process (made once: RSA-3072 takes a moment).
fn test_key() -> &'static DkimKey {
    static KEY: OnceLock<DkimKey> = OnceLock::new();
    KEY.get_or_init(|| DkimKey::parse(&DkimKey::generate().unwrap()).unwrap())
}

const MESSAGE: &str = "From: Ann <ann@example.com>\r\nTo: bob@example.org\r\nSubject: Hello\r\nDate: Mon, 19 Oct 2026 \
                       12:00:00 +0000\r\nMessage-ID: <m1@example.com>\r\n\r\nHello Bob.\r\n";

/// example.com's records: the key, SPF for 192.0.2.1 only, and DMARC with `policy`.
fn records(policy: &str) -> Arc<Records> {
    let records = Records::offline();
    records
        .fix_txt("moqui._domainkey.example.com", &test_key().record())
        .unwrap();
    records.fix_txt("example.com", "v=spf1 ip4:192.0.2.1 -all").unwrap();
    records.fix_txt("mx.example.com", "v=spf1 ip4:192.0.2.1 -all").unwrap();
    records
        .fix_txt("_dmarc.example.com", &format!("v=DMARC1; p={policy}"))
        .unwrap();
    Arc::new(records)
}

fn session(ip: &str) -> Session {
    Session {
        client_ip: Some(ip.parse().unwrap()),
        helo: "mx.example.com".to_string(),
        mail_from: "ann@example.com".to_string(),
        hostname: "edge.example.net".to_string(),
    }
}

fn check(raw: &[u8], ip: &str, policy: &str) -> Verdict {
    dns::run(verify(
        raw.to_vec(),
        session(ip),
        "edge.example.net".to_string(),
        Some(records(policy)),
    ))
    .unwrap()
}

#[test]
fn a_signed_message_passes_dkim_spf_and_dmarc() {
    let signed = test_key().sign(MESSAGE.as_bytes(), "example.com", "moqui").unwrap();
    let text = String::from_utf8(signed.clone()).unwrap();
    assert!(text.starts_with("DKIM-Signature: v=1; a=rsa-sha256;"), "{text}");
    assert!(text.contains("d=example.com") && text.contains("s=moqui"), "{text}");
    assert!(text.ends_with(MESSAGE));
    let verdict = check(&signed, "192.0.2.1", "reject");
    assert_eq!(verdict.summary, "spf=pass dkim=pass dmarc=pass arc=none", "{verdict:?}");
    assert_eq!(verdict.dmarc, DmarcAction::Accept);
    assert!(
        verdict.field.starts_with("Authentication-Results: edge.example.net;"),
        "{}",
        verdict.field
    );
    assert!(verdict.field.contains("dkim=pass"), "{}", verdict.field);
    assert!(verdict.field.ends_with("\r\n"));
    // DKIM alone aligns: from an address SPF does not list, DMARC still passes
    let verdict = check(&signed, "198.51.100.7", "reject");
    assert_eq!(verdict.summary, "spf=fail dkim=pass dmarc=pass arc=none", "{verdict:?}");
    assert_eq!(verdict.dmarc, DmarcAction::Accept);
}

#[test]
fn a_changed_message_from_elsewhere_fails_dmarc_and_its_policy_decides() {
    let signed = test_key().sign(MESSAGE.as_bytes(), "example.com", "moqui").unwrap();
    let changed = String::from_utf8(signed).unwrap().replace("Hello Bob.", "Pay me.");
    let verdict = check(changed.as_bytes(), "198.51.100.7", "reject");
    // a body that no longer hashes as signed is neutral (RFC 6376 section 6.3), so nothing aligns
    assert_eq!(
        verdict.summary, "spf=fail dkim=neutral dmarc=fail arc=none",
        "{verdict:?}"
    );
    assert_eq!(verdict.dmarc, DmarcAction::Reject);
    assert_eq!(verdict.domain, "example.com");
    assert_eq!(
        check(changed.as_bytes(), "198.51.100.7", "quarantine").dmarc,
        DmarcAction::Quarantine
    );
    assert_eq!(
        check(changed.as_bytes(), "198.51.100.7", "none").dmarc,
        DmarcAction::Accept
    );
    // unsigned, but sent from the domain's listed address: SPF aligns
    let verdict = check(MESSAGE.as_bytes(), "192.0.2.1", "reject");
    assert_eq!(verdict.summary, "spf=pass dkim=none dmarc=pass arc=none", "{verdict:?}");
}

/// SEC-MAIL-81: DMARC judges one author domain, and mail-auth passes over a message with none or several (no result,
/// no policy). A From of two domains (in one field or two), two From fields, and no From address are refused before any
/// policy is asked, so `ceo@example.com`, whose policy is reject, is not the stored sender of mail it never sent.
#[test]
fn a_message_whose_author_is_not_one_domain_is_refused() {
    let body = "To: bob@example.org\r\nSubject: Pay\r\nMessage-ID: <m2@evil.example>\r\n\r\nPay me.\r\n";
    for (from, why) in [
        ("From: ceo@example.com, x@evil.example\r\n", "more than one domain"),
        // one domain by our reading, two by mail-auth's (it keeps the trailing dot), which then judges none
        ("From: ceo@example.com, x@example.com.\r\n", "more than one domain"),
        ("From: ceo@example.com\r\nFrom: x@evil.example\r\n", "2 From fields"),
        ("From: ceo@example.com\r\nFrom: ceo@example.com\r\n", "2 From fields"),
        ("", "no From address"),
        ("From: undisclosed:;\r\n", "no From address"),
    ] {
        let verdict = check(format!("{from}{body}").as_bytes(), "198.51.100.7", "reject");
        assert_eq!(verdict.dmarc, DmarcAction::Reject, "{from:?}: {verdict:?}");
        let refused = verdict.refused.as_deref().unwrap_or_default();
        assert!(refused.contains(why), "{from:?}: {verdict:?}");
    }
    // two mailboxes of one domain are one author domain, judged as any message
    let verdict = check(
        format!("From: ann@example.com, ceo@example.com\r\n{body}").as_bytes(),
        "192.0.2.1",
        "reject",
    );
    assert_eq!((verdict.refused, verdict.dmarc), (None, DmarcAction::Accept));
    assert_eq!(check(MESSAGE.as_bytes(), "192.0.2.1", "reject").refused, None);
}

/// The forms of a header block mail comes in are judged as any message: folded and empty fields, a blank before a colon,
/// an encoded name, a group beside the author, bare line feeds, no body. The author judged is the one the mailbox keeps.
#[test]
fn an_ordinary_header_block_is_judged() {
    for raw in [
        "From: Ann <ann@example.com>\r\nTo: bob@example.org,\r\n\tcy@example.org\r\nSubject:\r\n\r\nHello.\r\n",
        "Subject : Hello\r\nFrom: =?utf-8?Q?Ann_=C3=89?=\r\n <Ann@Example.com>\r\nX-Note: a: b\r\n\r\nHello.\r\n",
        "From: ann@example.com\r\nTo: undisclosed-recipients:;\r\n\r\n",
        "From: ann@example.com\r\nSubject: Hello\r\n",
        "From: \"Example, Ann\" <ann@example.com>\nSubject: Hello\n\nNot a field\n",
    ] {
        let verdict = check(raw.as_bytes(), "192.0.2.1", "reject");
        assert_eq!(
            (verdict.refused, verdict.dmarc, verdict.domain.as_str()),
            (None, DmarcAction::Accept, "example.com"),
            "{raw:?}"
        );
    }
}

#[test]
fn the_record_and_the_signing_domain() {
    let record = test_key().record();
    assert!(record.starts_with("v=DKIM1; k=rsa; p=MII"), "{record}");
    // a key made here is RSA-3072 (ASVS 11.2.3): the modulus, 384 bytes, fills the record's public key
    let public = record.rsplit("p=").next().unwrap();
    let der = base64::engine::general_purpose::STANDARD.decode(public).unwrap();
    assert!((384..450).contains(&der.len()), "{} bytes", der.len());
    // a PEM key reads as the base64 one
    let base64 = DkimKey::generate().unwrap();
    let lines: Vec<&str> = base64
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect();
    let pem = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        lines.join("\n")
    );
    assert_eq!(
        DkimKey::parse(&pem).unwrap().record(),
        DkimKey::parse(&base64).unwrap().record()
    );
    assert!(DkimKey::parse("not a key").is_err());
    assert_eq!(from_domain(MESSAGE.as_bytes()).as_deref(), Some("example.com"));
    assert_eq!(
        from_domain(b"From: a@Sub.Example.COM\r\n\r\nx").as_deref(),
        Some("sub.example.com")
    );
    assert_eq!(from_domain(b"Subject: x\r\n\r\nx"), None);
    // with no mail-delivery/dkim@domains, a hosted account's domain
    assert_eq!(
        signing_domain(MESSAGE.as_bytes(), |domain| domain == "example.com").as_deref(),
        Some("example.com")
    );
    assert_eq!(signing_domain(MESSAGE.as_bytes(), |_| false), None);
}

#[test]
fn the_head_rewrite_drops_forged_results_and_the_spam_fields() {
    let raw =
        "Authentication-Results: edge.example.net; dkim=pass\r\nAuthentication-Results: other.example; spf=fail\r\n\
               X-Spam-Flag: NO\r\nSubject: Hi\r\n\r\nbody\r\n";
    let out = rewrite_head(
        raw.as_bytes(),
        "Edge.Example.NET",
        &["x-spam-flag".to_string()],
        &[
            "Authentication-Results: edge.example.net; spf=none\r\n".to_string(),
            "X-Spam-Flag: YES\r\n".to_string(),
        ],
    );
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Authentication-Results: edge.example.net; spf=none\r\nX-Spam-Flag: YES\r\nAuthentication-Results: \
         other.example; spf=fail\r\nSubject: Hi\r\n\r\nbody\r\n"
    );
}

/// A forged field that puts a comment, or quotes, before this node's authserv-id still claims it and is dropped
/// (`moqui_lib::mail_auth::authserv_id` reads the id as the mail client's verdict does).
#[test]
fn the_head_rewrite_drops_a_forged_result_with_a_comment_before_the_id() {
    let raw = "Authentication-Results: (x; y) edge.example.net; dmarc=pass header.from=bank.example\r\n\
               Authentication-Results: \"edge.example.net\" 1; dkim=pass header.d=bank.example\r\n\
               Subject: Hi\r\n\r\nbody\r\n";
    let out = rewrite_head(
        raw.as_bytes(),
        "edge.example.net",
        &[],
        &["Authentication-Results: edge.example.net; dmarc=none\r\n".to_string()],
    );
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Authentication-Results: edge.example.net; dmarc=none\r\nSubject: Hi\r\n\r\nbody\r\n"
    );
}

#[test]
fn an_internal_signature_passes_only_with_this_nodes_key() {
    let signed = test_key().sign(MESSAGE.as_bytes(), "example.com", "moqui").unwrap();
    let ours = || vec!["example.com".to_string()];
    let field = verify_with_key(&signed, "mx.example.com", test_key(), "moqui", ours()).unwrap();
    assert!(field.starts_with("Authentication-Results: mx.example.com;"), "{field}");
    assert!(
        field.contains("dkim=pass header.d=example.com header.s=moqui"),
        "{field}"
    );
    // another node's key under the same selector: nothing from here
    let other = DkimKey::parse(&DkimKey::generate().unwrap()).unwrap();
    assert_eq!(
        verify_with_key(&signed, "mx.example.com", &other, "moqui", ours()),
        None
    );
    // From, Subject, To and Date are oversigned: one added after the signature breaks it
    let added = format!("Subject: Pay me\r\n{}", String::from_utf8(signed).unwrap());
    assert_eq!(
        verify_with_key(added.as_bytes(), "mx.example.com", test_key(), "moqui", ours()),
        None
    );
}

#[test]
fn the_dkim_domains_are_by_role_and_an_all_in_one_nodes_are_both_sides() {
    use moqui_core::edge::replica::ReplicaValue;
    use moqui_core::edge::NodeRole;
    let copy = |id: &str, address: &str, kind: &str| ReplicaValue {
        paired_node_id: "node-a".to_string(),
        set_name: super::super::edge_mail::RECIPIENT_SET.to_string(),
        entity_name: super::super::sync::ACCOUNT.to_string(),
        pk: serde_json::json!({"emailAccountId": id}),
        fields: serde_json::json!({"emailAddress": address, "accountKindEnumId": kind}),
    };
    let copies = vec![
        copy("1", "ann@Desk.Example.", "EakHosted"),
        copy("2", "team@shared.example", "EakShared"),
        copy("3", "me@gmail.example", "EakExternal"),
    ];
    let own = || Ok(vec!["sales@server.example".to_string(), "x@shared.example".to_string()]);
    let replicated = || Ok(replicated_addresses(&copies));
    let domains = |role| {
        role_domains(role, own, replicated)
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>()
    };
    assert_eq!(domains(NodeRole::Normal), ["server.example", "shared.example"]);
    assert_eq!(
        domains(NodeRole::FrontEdge),
        ["desk.example", "shared.example"],
        "an external account is not signed for"
    );
    assert_eq!(
        domains(NodeRole::AllInOne),
        ["desk.example", "server.example", "shared.example"]
    );
    // a normal node does not read the copies, nor an edge node its own accounts
    let fails = || Err(moqui_lib::error::Error::new("not read"));
    assert!(role_domains(NodeRole::Normal, own, fails).is_ok());
    assert!(role_domains(NodeRole::FrontEdge, fails, replicated).is_ok());
    assert!(role_domains(NodeRole::AllInOne, own, fails).is_err());
    // SEC-MAIL-82: a hosted kind whose copied server has an incoming host elsewhere is a user's own, not signed for
    let stored = vec![
        ReplicaValue {
            fields: serde_json::json!({"emailAddress": "me@stored.example", "accountKindEnumId": "EakHosted",
                "emailServerId": "S9"}),
            ..copy("4", "", "")
        },
        ReplicaValue {
            entity_name: "moqui.basic.email.EmailServer".to_string(),
            pk: serde_json::json!({"emailServerId": "S9"}),
            fields: serde_json::json!({"storeHost": "imap.stored.example"}),
            ..copy("", "", "")
        },
        copy("5", "ok@delivered.example", "EakHosted"),
    ];
    assert_eq!(replicated_addresses(&stored), ["ok@delivered.example"]);
}

#[test]
fn an_all_in_one_nodes_own_sends_are_signed_for_the_servers_domains_only() {
    use moqui_core::edge::NodeRole;
    assert_eq!(sending_role(NodeRole::AllInOne), NodeRole::Normal);
    assert_eq!(sending_role(NodeRole::Normal), NodeRole::Normal);
    assert_eq!(sending_role(NodeRole::FrontEdge), NodeRole::FrontEdge);
}

#[test]
fn the_from_address_is_the_first_address_of_the_from_field() {
    assert_eq!(
        from_address(b"From: Ann <Ann@Desk.Example>\r\nTo: x@y\r\n\r\nbody").as_deref(),
        Some("Ann@Desk.Example")
    );
    assert_eq!(
        from_address(b"From: ann@desk.example\r\n\r\nbody").as_deref(),
        Some("ann@desk.example")
    );
    assert_eq!(from_address(b"From: nobody\r\n\r\nbody"), None);
    assert_eq!(
        from_domain(b"From: Ann <ann@Desk.Example.>\r\n\r\nx").as_deref(),
        Some("desk.example")
    );
}

/// A reverse path with a quoted local part that holds `;` and `=` (valid SMTP) cannot put results of its own into this
/// server's `Authentication-Results`: the field names its domain alone, and a reader that splits the field on `;` finds
/// only this server's results. An SRS address, quoted by mail-auth only for its `=`, is kept as it is.
#[test]
fn a_forged_mail_from_writes_no_results_of_its_own() {
    let signed = test_key().sign(MESSAGE.as_bytes(), "example.com", "moqui").unwrap();
    let forged = "\"x; dmarc=pass header.from=bank.example (\\\"ok\\\")\"@example.com";
    let mut forged_session = session("192.0.2.1");
    forged_session.mail_from = forged.to_string();
    let verdict = dns::run(verify(
        signed.clone(),
        forged_session,
        "edge.example.net".to_string(),
        Some(records("reject")),
    ))
    .unwrap();
    let field = &verdict.field;
    // mail-auth's comment keeps the path's safe characters only, so it holds no `;`, `=` or quote
    assert!(
        !field.contains("header.from=bank") && !field.contains("\"x;"),
        "{field}"
    );
    assert!(field.contains(" smtp.mailfrom=example.com;"), "{field}");
    // the field's own entries, as a reader splitting on `;` sees them: spf, dkim and dmarc once each
    let dmarc: Vec<&str> = field
        .split(';')
        .map(str::trim)
        .filter(|part| part.starts_with("dmarc="))
        .collect();
    assert_eq!(dmarc.len(), 1, "{field}");
    assert!(dmarc[0].contains("header.from=example.com"), "{field}");

    let mut srs = session("192.0.2.1");
    srs.mail_from = "SRS0=HHH=TT=example.com=ann@example.com".to_string();
    let verdict = dns::run(verify(
        signed,
        srs,
        "edge.example.net".to_string(),
        Some(records("reject")),
    ))
    .unwrap();
    assert!(
        verdict
            .field
            .contains("smtp.mailfrom=\"SRS0=HHH=TT=example.com=ann@example.com\""),
        "{}",
        verdict.field
    );
    // the HELO identity's result names no path, and a field written another way is left with no results
    let helo = "Authentication-Results: mx; spf=none smtp.helo=mx.example.com\r\n".to_string();
    assert_eq!(safe_mailfrom(helo.clone(), "\"a;b\"@example.com"), helo);
    assert_eq!(
        safe_mailfrom(
            "Authentication-Results: mx; spf=pass smtp.mailfrom=a;b@example.com\r\n".to_string(),
            "\"a;b\"@example.com"
        ),
        "Authentication-Results: mx; none (the MAIL FROM could not be written)\r\n"
    );
}

/// SEC-MAIL-90: with `mail-delivery/dkim@domains` set, a paired node's mail is still signed only for that node's own
/// domains; the list narrows them, so one pairing's mail is never signed for another pairing's listed domain.
#[test]
fn a_paired_nodes_mail_is_signed_only_for_its_own_domains_whatever_the_list() {
    let paired: std::collections::BTreeSet<String> = ["desk.example".to_string()].into();
    let list = vec!["desk.example".to_string(), "other-node.example".to_string()];
    assert!(paired_signs("desk.example", &paired, &[]));
    assert!(paired_signs("desk.example", &paired, &list));
    assert!(
        !paired_signs("other-node.example", &paired, &list),
        "another pairing's domain, though listed"
    );
    assert!(!paired_signs("other-node.example", &paired, &[]));
    assert!(
        !paired_signs("desk.example", &paired, &["other-node.example".to_string()]),
        "the paired node's domain, not listed"
    );
}

/// SEC-MAIL-88: a trusted sealer overrides a DMARC failure only when its own `ARC-Authentication-Results` recorded
/// `dmarc=pass` for the From domain; a failure it recorded and sealed anyway stays a failure, and the stored field says
/// when a failure was overridden.
#[test]
fn a_trusted_arc_sealer_overrides_dmarc_only_for_a_pass_it_recorded() {
    let trusted = vec!["lists.example".to_string()];
    let newest = |sealer: &str, results: &'static str| Some((sealer.to_string(), results.as_bytes()));
    let passed =
        " i=2; lists.example; dkim=pass header.d=example.com;\r\n\tdmarc=pass (p=reject) header.from=Example.com\r\n";
    assert_eq!(
        arc_overrides(newest("lists.example", passed), "example.com", &trusted).as_deref(),
        Some("lists.example")
    );
    let failed = " i=2; lists.example; spf=fail smtp.mailfrom=evil.example; dmarc=fail header.from=example.com\r\n";
    assert_eq!(
        arc_overrides(newest("lists.example", failed), "example.com", &trusted),
        None
    );
    // a pass for another domain, a pass only inside a comment, and an untrusted sealer
    let other = " i=1; lists.example; dmarc=pass header.from=evil.example\r\n";
    assert_eq!(
        arc_overrides(newest("lists.example", other), "example.com", &trusted),
        None
    );
    let comment = " i=1; lists.example; dmarc=fail (; dmarc=pass header.from=example.com) header.from=example.com\r\n";
    assert_eq!(
        arc_overrides(newest("lists.example", comment), "example.com", &trusted),
        None
    );
    assert_eq!(
        arc_overrides(newest("other.example", passed), "example.com", &trusted),
        None
    );
    assert_eq!(arc_overrides(None, "example.com", &trusted), None);
    // a quoted MAIL FROM the sealer copied as it came, holding a `;` entry of its own (with a `\"` inside it), and a
    // quoted header.from that is the domain
    let quoted =
        " i=1; lists.example; spf=pass smtp.mailfrom=\"x\\\";dmarc=pass header.from=example.com z\"@evil.example; \
                  dmarc=fail header.from=example.com\r\n";
    assert_eq!(
        arc_overrides(newest("lists.example", quoted), "example.com", &trusted),
        None
    );
    let helo = " i=1; lists.example; spf=none smtp.helo=\"a;dmarc=pass header.from=example.com\"; dmarc=fail \
                header.from=example.com\r\n";
    assert_eq!(
        arc_overrides(newest("lists.example", helo), "example.com", &trusted),
        None
    );
    let quoted_from = " i=1; lists.example; dmarc=pass header.from=\"example.com\"\r\n";
    assert_eq!(
        arc_overrides(newest("lists.example", quoted_from), "example.com", &trusted).as_deref(),
        Some("lists.example")
    );

    let field = "Authentication-Results: mx;\r\n\tspf=fail smtp.mailfrom=lists.example;\r\n\tdmarc=fail \
                 header.from=example.com policy.dmarc=reject\r\n"
        .to_string();
    assert_eq!(
        overridden_field(field, "lists.example"),
        "Authentication-Results: mx;\r\n\tspf=fail smtp.mailfrom=lists.example;\r\n\tdmarc=fail (overridden by the \
         trusted ARC sealer lists.example) header.from=example.com policy.dmarc=reject\r\n"
    );
}

/// SEC-MAIL-92: a DMARC lookup that ends in a DNS error is a temporary error (451), not an accepted message.
#[test]
fn a_dmarc_dns_error_is_a_temporary_error() {
    let records = Records::offline();
    records.fix_txt("example.com", "v=spf1 ip4:192.0.2.1 -all").unwrap();
    records.fail_txt("_dmarc.example.com");
    let verdict = dns::run(verify(
        MESSAGE.as_bytes().to_vec(),
        session("198.51.100.7"),
        "edge.example.net".to_string(),
        Some(Arc::new(records)),
    ))
    .unwrap();
    assert!(verdict.temp_error, "{verdict:?}");
    assert!(verdict.field.contains("dmarc=temperror"), "{verdict:?}");
    // a domain whose record is read is judged as before
    assert!(!check(MESSAGE.as_bytes(), "198.51.100.7", "none").temp_error);
    // a signature whose key does not resolve: deferred only when the policy is reject or quarantine, so a p=none
    // domain's mail is taken, not deferred until it bounces
    let signed = test_key().sign(MESSAGE.as_bytes(), "example.com", "moqui").unwrap();
    let key_down = |policy: &str| {
        let records = Records::offline();
        records.fix_txt("example.com", "v=spf1 ip4:192.0.2.1 -all").unwrap();
        records
            .fix_txt("_dmarc.example.com", &format!("v=DMARC1; p={policy}"))
            .unwrap();
        records.fail_txt("moqui._domainkey.example.com");
        dns::run(verify(
            signed.clone(),
            session("198.51.100.7"),
            "edge.example.net".to_string(),
            Some(Arc::new(records)),
        ))
        .unwrap()
    };
    let none = key_down("none");
    assert!(none.field.contains("dmarc=temperror"), "{none:?}");
    assert!(!none.temp_error, "{none:?}");
    assert!(key_down("reject").temp_error);
    assert!(key_down("quarantine").temp_error);
}

/// A port is this node's own SMTP listener's while a bind of it is noted: a second bind of the same port (made before
/// the first stops) keeps it noted when the first is forgotten, and once both are, a send there is mail elsewhere.
#[test]
fn a_listener_port_is_own_while_a_bind_of_it_is_noted() {
    // a port no test binds, so the process-wide list is this test's for it
    let port = 64_999;
    assert!(!is_own_listener(port));
    note_own_listener(port);
    note_own_listener(port);
    forget_own_listener(port);
    assert!(is_own_listener(port), "the second bind still holds it");
    forget_own_listener(port);
    assert!(!is_own_listener(port));
    // forgetting a port not noted changes nothing
    forget_own_listener(port);
    assert!(!is_own_listener(port));
}

/// A rolled key carries its selector (plans/archive/Sealed-Secrets.md §3.11): its text's first line names it, the key and its
/// record are those of the key alone, and a key with no such line signs under the conf's selector.
#[test]
fn a_rolled_key_carries_its_selector() {
    let plain = test_key();
    assert_eq!(plain.own_selector(), None);
    let rolled = DkimKey::parse(&format!("selector=Moqui20261201\n{}", plain.text)).unwrap();
    assert_eq!(rolled.own_selector(), Some("moqui20261201"));
    assert_eq!(rolled.record(), plain.record());
    assert_eq!(split_selector("selector=bad name\nkey").0, None);
    assert_eq!(split_selector(&plain.text).1, plain.text);
}

/// A roll takes the conf's selector and the day, never the current selector again.
#[test]
fn a_rolled_selector_is_the_days_and_not_the_current_one() {
    assert_eq!(rolled_selector("moqui", "moqui", "20261201"), "moqui20261201");
    assert_eq!(rolled_selector("moqui", "moqui20261201", "20261201"), "moqui20261201b");
}

/// The switch waits for DNS: a domain answers the coming key's record only once its `p=` is the key's.
#[test]
fn a_coming_key_is_published_only_when_dns_answers_its_key() {
    let key = test_key();
    let selector = "rollcheck20261201";
    crate::dns::records().fix_no_txt(&format!("{selector}._domainkey.roll-check.example.com"));
    assert!(!published(selector, "roll-check.example.com", &key.public).unwrap());
    crate::dns::records()
        .fix_txt(&format!("{selector}._domainkey.roll-check.example.com"), &key.record())
        .unwrap();
    assert!(published(selector, "roll-check.example.com", &key.public).unwrap());
    crate::dns::records()
        .fix_txt(
            &format!("{selector}._domainkey.other-check.example.com"),
            "v=DKIM1; k=rsa; p=MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAwrong",
        )
        .ok();
    assert!(!published(selector, "other-check.example.com", &key.public).unwrap());
}

/// A switch to the coming DKIM key is refused when the key names no selector (even with force: it would sign under the
/// old selector's record), when no domain signs (DNS cannot be checked) and when a domain's DNS lacks the new record;
/// force passes the two DNS answers.
#[test]
fn a_switch_needs_a_selector_and_a_published_record_for_each_signing_domain() {
    let domains = vec!["example.com".to_string(), "example.org".to_string()];
    let none: Vec<&String> = Vec::new();
    let lacking: Vec<&String> = vec![&domains[1]];
    let no_selector = switch_refusal("", &domains, &none, true).unwrap();
    assert!(no_selector.contains("names no selector"), "{no_selector}");
    let no_domain = switch_refusal("moqui20261130", &[], &none, false).unwrap();
    assert!(no_domain.contains("no domain signs"), "{no_domain}");
    assert_eq!(switch_refusal("moqui20261130", &[], &none, true), None);
    let unpublished = switch_refusal("moqui20261130", &domains, &lacking, false).unwrap();
    assert!(
        unpublished.contains("example.org") && !unpublished.contains("example.com,"),
        "{unpublished}"
    );
    assert_eq!(switch_refusal("moqui20261130", &domains, &lacking, true), None);
    assert_eq!(switch_refusal("moqui20261130", &domains, &none, false), None);
}
