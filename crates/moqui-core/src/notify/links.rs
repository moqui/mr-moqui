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

//! The links of a notification, and which of them each recipient gets: the one place that decides it, for the toast, the
//! email, the push, the digest and the lists alike.
//!
//! The links the message gives are its only ones. Otherwise the topic's `linkTemplate` is the first and its
//! `NotificationTopicLink` rows follow, which a component adds for its own page of the record without replacing
//! another's. With one link nothing is asked. With more, each recipient gets the first they may open, asked as them in a
//! context of its own, for the recipients in the same user groups once; one who may open none gets the first. The pushes that are
//! no notification's (a call's ring, a chat message) address theirs by it too ([`for_recipients`]).

use std::collections::{BTreeSet, HashMap};

use moqui_lib::object::{Value, ValueMap};

use super::message::{expand_template, field_str, followable_link, member_active, GROUP_MEMBER};
use crate::context::{Error, ExecutionContext, ExecutionContextFactory};
use crate::entity::{Condition, EntityFacade, EntityValue};

const TOPIC_LINK: &str = "moqui.security.user.NotificationTopicLink";

/// A link and the recipients who get it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Addressed {
    pub(crate) link: String,
    pub(crate) users: Vec<String>,
}

/// The links a message gives, in their order, each once: those that may be followed.
pub(super) fn given<S: AsRef<str>>(topic_name: &str, links: &[S]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::with_capacity(links.len());
    for link in links {
        if let Some(link) = followed(topic_name, link.as_ref()).filter(|link| !kept.contains(link)) {
            kept.push(link);
        }
    }
    kept
}

/// The topic's links with the message's values, in their order, each once: `linkTemplate`, then its
/// `NotificationTopicLink` rows. One that comes out empty, or may not be followed, is left out, so a template may leave a
/// kind of record to the others.
///
/// # Errors
///
/// Returns an error when the rows cannot be read or `linkTemplate` does not expand; an added link that does not is
/// logged and left out.
pub(super) fn of_topic(
    facade: &EntityFacade,
    topic_name: &str,
    topic: Option<&EntityValue>,
    message: &ValueMap,
) -> Result<Vec<String>, Error> {
    let template = topic.and_then(|row| field_str(row, "linkTemplate")).unwrap_or_default();
    let mut links = given(topic_name, &[expand_template(&template, message)?]);
    let added = facade
        .find(TOPIC_LINK)?
        .eq("topic", Value::string(topic_name))
        .order_by("sequenceNum", false)
        .order_by("topicLinkId", false)
        .use_cache(true)
        .list()?;
    for row in added.values() {
        let template = field_str(row, "linkTemplate").unwrap_or_default();
        match expand_template(&template, message) {
            Ok(link) => links.extend(followed(topic_name, &link).filter(|link| !links.contains(link))),
            Err(err) => tracing::error!(
                topic = %topic_name,
                link = %field_str(row, "topicLinkId").unwrap_or_default(),
                error = %err,
                "A link of a notification topic did not expand, so the message goes without it"
            ),
        }
    }
    Ok(links)
}

fn followed(topic_name: &str, link: &str) -> Option<String> {
    let followable = followable_link(link);
    if followable.is_none() && !link.trim().is_empty() {
        tracing::warn!(
            "a notification of topic {topic_name} goes without its link: it is no path, http, https, mailto or tel address"
        );
    }
    followable
}

/// `users` by the link each gets, in the order of `links`. With one link, or none, they are all in one group and nothing
/// is asked. A decision that cannot be made is logged, and everyone gets the first link.
pub(crate) fn for_recipients(facade: &EntityFacade, links: Vec<String>, users: &[String]) -> Vec<Addressed> {
    if links.len() < 2 || users.is_empty() {
        return vec![Addressed {
            link: links.into_iter().next().unwrap_or_default(),
            users: users.to_vec(),
        }];
    }
    let chosen = choose(facade, &links, users).unwrap_or_else(|err| {
        tracing::error!(error = %err, "Which link each recipient of a notification may open was not decided");
        vec![0; users.len()]
    });
    let mut addressed: Vec<Addressed> = links
        .into_iter()
        .map(|link| Addressed {
            link,
            users: Vec::new(),
        })
        .collect();
    for (user_id, index) in users.iter().zip(chosen) {
        addressed[index].users.push(user_id.clone());
    }
    addressed.retain(|group| !group.users.is_empty());
    addressed
}

/// For each of `users`, the index of the link they get.
fn choose(facade: &EntityFacade, links: &[String], users: &[String]) -> Result<Vec<usize>, Error> {
    // the groups are read for the server; what a user may open is asked as them, below
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let factory = ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory()))
        .ok_or_else(|| Error::new("no execution context is entered"))?;
    let groups = user_groups(facade, users)?;
    let mut by_groups: HashMap<&BTreeSet<String>, usize> = HashMap::new();
    let mut chosen = Vec::with_capacity(users.len());
    for user_id in users {
        let of_user = groups.get(user_id);
        if let Some(index) = of_user.and_then(|of_user| by_groups.get(of_user)) {
            chosen.push(*index);
            continue;
        }
        let (index, shared) = first_open(&factory, user_id, links)?;
        if let (Some(of_user), true) = (of_user, shared) {
            by_groups.insert(of_user, index);
        }
        chosen.push(index);
    }
    Ok(chosen)
}

/// The groups each of `users` is in now, in one read.
fn user_groups(facade: &EntityFacade, users: &[String]) -> Result<HashMap<String, BTreeSet<String>>, Error> {
    let now = jiff::Timestamp::now();
    let mut groups: HashMap<String, BTreeSet<String>> =
        users.iter().map(|user_id| (user_id.clone(), BTreeSet::new())).collect();
    let ids: Vec<Value> = users.iter().map(Value::string).collect();
    let members = facade
        .find(GROUP_MEMBER)?
        .condition(Condition::is_in("userId", ids))
        .use_cache(false)
        .list()?;
    for member in members.values().iter().filter(|member| member_active(member, now)) {
        let (Some(user_id), Some(group)) = (field_str(member, "userId"), field_str(member, "userGroupId")) else {
            continue;
        };
        if let Some(of_user) = groups.get_mut(&user_id) {
            of_user.insert(group);
        }
    }
    Ok(groups)
}

/// The index of the first of `links` the user may open (the first of all when none), and whether every user in the same
/// groups gets the same answer. It is asked as the user in a context of its own ([`crate::user::as_user_whole`]): no login,
/// visit or history is made and no refusal recorded, and nothing of the sender's rights or narrowing counts.
fn first_open(factory: &ExecutionContextFactory, user_id: &str, links: &[String]) -> Result<(usize, bool), Error> {
    crate::user::as_user_whole(user_id, || {
        let index = links.iter().position(|link| opens_link(factory, link)).unwrap_or(0);
        Ok((index, !crate::user::authz_service_decides_screens()?))
    })
    // no account, or a closed one, which opens none
    .unwrap_or(Ok((0, false)))
}

/// Whether the current user may open `link`: another site's address always, a path of this one when its screens let them.
pub(crate) fn opens_link(factory: &ExecutionContextFactory, link: &str) -> bool {
    // a scheme, or `//host/path`
    let elsewhere = link.starts_with("//")
        || link
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|start| start.contains(':'));
    if elsewhere {
        return true;
    }
    crate::screen::page_permitted(factory, link).unwrap_or_else(|err| {
        if err.kind() != crate::context::ErrorKind::NotFound {
            tracing::error!(link = %link, error = %err, "Whether a recipient may open a notification's link was not decided");
        }
        false
    })
}
