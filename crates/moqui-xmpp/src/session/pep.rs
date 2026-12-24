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

//! PEP (XEP-0163): each user's nodes, kept with their items (`XmppPepNode`, `XmppPepItem`, `XmppServices`).
//!
//! What clients publish here: avatars (XEP-0084), bookmarks (XEP-0402) and OMEMO device lists and bundles, in both the
//! legacy `eu.siacs.conversations.axolotl` namespace and `urn:xmpp:omemo:2`. Nodes are made on first publish, with
//! the publish-options the client gives (`pubsub#access_model`, `pubsub#max_items`, `pubsub#persist_items`); a later
//! publish whose options differ from the node's is refused `precondition-not-met`, and the owner can configure the
//! node (`pubsub#owner`) or delete it. Access: `open` is any user of this server, `presence` the people the owner
//! shares a room with, `whitelist` the owner alone. A publish notifies the sessions of the users who may read the node
//! and asked for it (`<node>+notify` in their capabilities, XEP-0115), the owner's own included. A node of
//! `REFUSED_NODES` is refused whatever is asked of it. User location is the one such node with a way in: its publish is
//! mapped onto the user's location share (`geoloc.rs`, plans/archive/Location-Sharing.md §3.6), and an interest in it is kept
//! for that mapping's notifications alone.

use minidom::Element;
use serde_json::{json, Value as Json};

use super::xml::{attr, form, form_fields, iq_result, E};
use super::Session;
use crate::backend::{self, services};
use crate::ns;

/// The nodes this service does not keep as PEP nodes (a PEP service may restrict its nodes, XEP-0163 §4). User location
/// (XEP-0080) would otherwise be stored and pushed to everyone the user shares a room with (a new node's access is
/// `presence`): a location share the user can neither see nor revoke in Moqui. So no generic publish, items fetch,
/// retract, configure, delete or subscription reaches it, and its one way in is the mapping onto the user's location
/// share made in Moqui (`geoloc.rs`, plans/archive/Location-Sharing.md §3.6, LL5): a publish there is a report of that share,
/// and its positions go out to the share's XMPP contacts only. The services refuse the same list
/// (`get#PepNodeRefused` in XmppServices.xml), whose generic PEP services never take it.
const REFUSED_NODES: &[&str] = &[ns::GEOLOC];

/// Whether `node` is one this service refuses: no publish, fetch, configure or delete, and no `+notify` interest. It is
/// compared with ASCII whitespace trimmed (space, tab, LF, FF, CR: what the services trim too, so both sides agree on a
/// node such as one led by U+FEFF) and in any ASCII case, so a variant spelling cannot reach a stored row on a
/// case-insensitive collation.
pub(super) fn refused_node(node: &str) -> bool {
    REFUSED_NODES.iter().any(|refused| same_node(refused, node))
}

/// Whether `node` is user location (XEP-0080), compared as [`refused_node`] compares.
pub(super) fn geoloc_node(node: &str) -> bool {
    same_node(ns::GEOLOC, node)
}

fn same_node(known: &str, node: &str) -> bool {
    known.eq_ignore_ascii_case(node.trim_matches(|ch: char| ch.is_ascii_whitespace()))
}

impl Session {
    pub(super) async fn pep(&mut self, iq: &Element, pubsub: &Element, owner: Option<String>) {
        let kind = attr(iq, "type");
        let Some(operation) = pubsub.children().next().cloned() else {
            return self.refuse(iq, "modify", "bad-request", None);
        };
        let node = attr(&operation, "node");
        if node.is_empty() && operation.name() != "publish-options" {
            return self.pubsub_error(iq, "modify", "bad-request", "nodeid-required");
        }
        let owner_ns = pubsub.ns() == ns::PUBSUB_OWNER;
        // `forbidden` (type auth), as XEP-0060 answers a publish without sufficient privileges (§7.1.3.1) and an items
        // fetch the owner's node does not allow (§6.5.9.10); checked before any service, so an item kept there earlier
        // is not served either. A user location publish alone goes on, to the user's location share
        // (plans/archive/Location-Sharing.md §3.6): it is never a PEP item
        if refused_node(&node) {
            if geoloc_node(&node) && kind == "set" && operation.name() == "publish" && !owner_ns {
                return self.geoloc_publish(iq, &operation).await;
            }
            return self.refuse(iq, "auth", "forbidden", None);
        }
        match (kind.as_str(), operation.name(), owner_ns) {
            ("get", "items", false) => self.pep_items(iq, &operation, &node, owner).await,
            ("set", "publish", false) => self.pep_publish(iq, pubsub, &operation, &node).await,
            ("set", "retract", false) => self.pep_retract(iq, &operation, &node).await,
            ("get", "configure", true) => self.pep_get_config(iq, &node).await,
            ("set", "configure", true) => {
                let options = publish_options(operation.get_child("x", ns::DATA));
                match self
                    .call(services::PEP_CONFIGURE, json!({"node": node, "options": options}))
                    .await
                {
                    Ok(_) => self.send(iq_result(iq).build()),
                    Err(_) => self.refuse(iq, "cancel", "item-not-found", None),
                }
            }
            ("set", "delete", true) => match self.call(services::PEP_DELETE, json!({"node": node})).await {
                Ok(_) => self.send(iq_result(iq).build()),
                Err(_) => self.refuse(iq, "cancel", "item-not-found", None),
            },
            _ => self.pubsub_error(iq, "cancel", "feature-not-implemented", "unsupported"),
        }
    }

    pub(super) fn pubsub_error(&mut self, iq: &Element, kind: &str, condition: &str, specific: &str) {
        let mut error = super::xml::stanza_error(iq, kind, condition, None);
        if let Some(inner) = error.get_child_mut("error", ns::CLIENT) {
            inner.append_child(E::new(specific, ns::PUBSUB_ERRORS).build());
        }
        self.send(error);
    }

    async fn pep_items(&mut self, iq: &Element, operation: &Element, node: &str, owner: Option<String>) {
        let item_ids: Vec<String> = operation
            .children()
            .filter(|item| item.is("item", ns::PUBSUB))
            .map(|item| attr(item, "id"))
            .filter(|id| !id.is_empty())
            .collect();
        let max: Option<i64> = operation.attr("max_items").and_then(|max| max.parse().ok());
        let found = self
            .call(
                services::PEP_ITEMS,
                json!({"ownerUserId": owner, "node": node, "itemIdList": item_ids, "maxItems": max}),
            )
            .await;
        let found = match found {
            Ok(found) => found,
            Err(_) => return self.refuse(iq, "cancel", "item-not-found", None),
        };
        // a node the services refuse (get#PepNodeRefused), as the check above answers one
        if backend::flag(&found, "refused") {
            return self.refuse(iq, "auth", "forbidden", None);
        }
        if backend::flag(&found, "denied") {
            return self.pubsub_error(iq, "auth", "forbidden", "presence-subscription-required");
        }
        if !backend::flag(&found, "exists") {
            return self.refuse(iq, "cancel", "item-not-found", None);
        }
        let mut items = E::new("items", ns::PUBSUB).a("node", node);
        for item in backend::list(&found, "itemList") {
            items = items.c(item_element(item, ns::PUBSUB));
        }
        self.send(iq_result(iq).c(E::new("pubsub", ns::PUBSUB).c(items)).build());
    }

    async fn pep_publish(&mut self, iq: &Element, pubsub: &Element, publish: &Element, node: &str) {
        let Some(item) = publish.get_child("item", ns::PUBSUB) else {
            return self.pubsub_error(iq, "modify", "bad-request", "item-required");
        };
        let Some(payload) = item.children().next() else {
            return self.pubsub_error(iq, "modify", "bad-request", "payload-required");
        };
        let item_id = Some(attr(item, "id"))
            .filter(|id| !id.is_empty())
            .unwrap_or_else(super::xml::random_id);
        let options = publish_options(
            pubsub
                .get_child("publish-options", ns::PUBSUB)
                .and_then(|options| options.get_child("x", ns::DATA)),
        );
        let found = self
            .call(
                services::PEP_PUBLISH,
                json!({"node": node, "itemId": item_id, "payloadXml": crate::framing::write(payload),
                    "options": options}),
            )
            .await;
        let found = match found {
            Ok(found) => found,
            Err(_) => return self.refuse(iq, "wait", "internal-server-error", None),
        };
        // a node the services refuse (get#PepNodeRefused): forbidden, as the check before the call answers one
        if backend::flag(&found, "refused") {
            return self.refuse(iq, "auth", "forbidden", None);
        }
        if backend::flag(&found, "preconditionFailed") {
            return self.pubsub_error(iq, "cancel", "conflict", "precondition-not-met");
        }
        // an avatar's image the malware scan refuses; while the scanner does not answer the client may try again
        let refusal = backend::text(&found, "fileRefusal");
        if !refusal.is_empty() {
            return if backend::flag(&found, "tryAgain") {
                self.refuse(iq, "wait", "resource-constraint", Some(&refusal))
            } else {
                self.refuse(iq, "modify", "not-acceptable", Some(&refusal))
            };
        }
        // the user's items are at their bytes in all (xmpp-server@pep-max-bytes, SEC-COM-20): the item was not kept
        if backend::flag(&found, "resourceConstraint") {
            return self.refuse(iq, "wait", "resource-constraint", None);
        }
        let result = iq_result(iq)
            .c(
                E::new("pubsub", ns::PUBSUB).c(E::new("publish", ns::PUBSUB).a("node", node).c(E::new(
                    "item",
                    ns::PUBSUB,
                )
                .a("id", item_id.clone()))),
            )
            .build();
        self.send(result);
        let event_item = E::new("item", ns::PUBSUB_EVENT)
            .a("id", item_id)
            .c(payload.clone())
            .build();
        let items = E::new("items", ns::PUBSUB_EVENT).a("node", node).c(event_item).build();
        self.notify_pep(node, items, &found);
    }

    async fn pep_retract(&mut self, iq: &Element, retract: &Element, node: &str) {
        let Some(item_id) = retract.get_child("item", ns::PUBSUB).map(|item| attr(item, "id")) else {
            return self.pubsub_error(iq, "modify", "bad-request", "item-required");
        };
        let found = match self
            .call(services::PEP_RETRACT, json!({"node": node, "itemId": item_id}))
            .await
        {
            Ok(found) => found,
            Err(_) => return self.refuse(iq, "cancel", "item-not-found", None),
        };
        self.send(iq_result(iq).build());
        if matches!(attr(retract, "notify").as_str(), "true" | "1") {
            let items = E::new("items", ns::PUBSUB_EVENT)
                .a("node", node)
                .c(E::new("retract", ns::PUBSUB_EVENT).a("id", item_id))
                .build();
            self.notify_pep(node, items, &found);
        }
    }

    async fn pep_get_config(&mut self, iq: &Element, node: &str) {
        let found = match self
            .call(
                services::PEP_ITEMS,
                json!({"node": node, "itemIdList": [], "maxItems": 0}),
            )
            .await
        {
            Ok(found) => found,
            Err(_) => return self.refuse(iq, "cancel", "item-not-found", None),
        };
        // a node the services refuse, then one the user may not read, before one that is not there (as pep_items)
        if backend::flag(&found, "refused") {
            return self.refuse(iq, "auth", "forbidden", None);
        }
        if backend::flag(&found, "denied") {
            return self.pubsub_error(iq, "auth", "forbidden", "presence-subscription-required");
        }
        if !backend::flag(&found, "exists") {
            return self.refuse(iq, "cancel", "item-not-found", None);
        }
        let access = backend::text(&found, "accessModel");
        let max = backend::text(&found, "nodeMaxItems");
        let config = form(
            "form",
            "http://jabber.org/protocol/pubsub#node_config",
            &[
                ("pubsub#access_model", access.as_str()),
                ("pubsub#max_items", max.as_str()),
                ("pubsub#persist_items", "true"),
            ],
        );
        let configure = E::new("configure", ns::PUBSUB_OWNER).a("node", node).c(config);
        self.send(iq_result(iq).c(E::new("pubsub", ns::PUBSUB_OWNER).c(configure)).build());
    }

    /// The event of a publish or retract to every session that may read the node and asked for it.
    fn notify_pep(&mut self, node: &str, items: Element, found: &Json) {
        let owner = self.my_bare();
        let mut users: Vec<String> = backend::list(found, "notifyUserIdList")
            .iter()
            .filter_map(Json::as_str)
            .map(str::to_string)
            .collect();
        let me = self.user_id();
        let (me_id, me_bare) = (me.clone(), owner.clone());
        if !users.contains(&me) {
            users.push(me);
        }
        for user_id in users {
            for entry in self.server.registry.sessions_of(&user_id) {
                if !moqui_lib::sync::lock(&entry.notify).contains(node) {
                    continue;
                }
                let to = format!(
                    "{}@{}/{}",
                    crate::jids::escape_node(&entry.username),
                    self.domain(),
                    entry.resource
                );
                let message = E::new("message", ns::CLIENT)
                    .a("type", "headline")
                    .a("from", owner.clone())
                    .a("to", to.clone())
                    .a("id", super::xml::random_id())
                    .c(E::new("event", ns::PUBSUB_EVENT).c(items.clone()))
                    .build();
                if entry.id == self.entry_id {
                    self.send(message);
                } else {
                    // a notification is held to the routed rules as any stanza between users (SEC-COM-19); one
                    // past them is dropped, as a notification is not answered
                    let _ = self.server.registry.route(&me_id, &me_bare, &entry, message);
                }
            }
        }
    }
}

/// The node options of a publish-options or configure form: `pubsub#` fields by their short name.
fn publish_options(form: Option<&Element>) -> Json {
    let mut options = serde_json::Map::new();
    for (var, values) in form.map(form_fields).unwrap_or_default() {
        if let Some(name) = var.strip_prefix("pubsub#") {
            options.insert(name.to_string(), json!(values.first().cloned().unwrap_or_default()));
        }
    }
    Json::Object(options)
}

/// A stored item as an element in `namespace`.
fn item_element(item: &Json, namespace: &str) -> Element {
    let mut built = E::new("item", namespace).a("id", backend::text(item, "itemId"));
    if let Ok(payload) = crate::framing::parse_element(&backend::text(item, "payloadXml")) {
        built = built.c(payload);
    }
    built.build()
}
