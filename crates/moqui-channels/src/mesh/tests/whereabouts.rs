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

//! The server's addresses unasked and its clock against the fake radios (plans/archive/Chat-Mesh.md §4.2, §4.8, CM15):
//! a change of the local addresses reaching a linked app's radio, once in ten minutes and only for an app's radio; a
//! radio's clock not set from an unsure clock unless an administrator sets it anyway.

use std::sync::{Arc, Mutex};

use moqui_core::service::clock_sync::{self, ClockSync};
use moqui_lib::object::Value;

use super::{bed, key_of, text, Bed, RADIO_ID};

const ADDRESS: &str = "moqui.chat.ChatAddress";

/// The session refreshed now, as each minute.
fn refresh(bed: &Bed) {
    let _authz = bed.ctx.disable_authz();
    bed.session
        .borrow_mut()
        .as_mut()
        .expect("an open session")
        .refresh(&bed.facade);
}

fn set_address(bed: &Bed, address: &str, fields: &[(&str, Value)]) {
    let _authz = bed.ctx.disable_authz();
    bed.facade
        .find(ADDRESS)
        .unwrap()
        .eq("chatAddressId", text(address))
        .update_all(
            fields
                .iter()
                .map(|(name, value)| ((*name).to_string(), value.clone()))
                .collect::<Vec<_>>(),
        )
        .unwrap();
}

#[test]
fn a_change_of_the_servers_addresses_reaches_a_linked_apps_radio_once_in_ten_minutes() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    let address = bed.field(ADDRESS, "externalKey", &key_of(&bed.ann).to_hex(), "chatAddressId");
    let published = Arc::new(Mutex::new(vec!["192.168.7.2:8443".to_string()]));
    let read = Arc::clone(&published);
    moqui_core::service::client_lan::publish(
        bed.ctx.factory(),
        "ab".repeat(32),
        Arc::new(move || moqui_lib::sync::lock(&read).clone()),
    );
    let change = |addresses: &[&str]| {
        *moqui_lib::sync::lock(&published) = addresses.iter().map(|address| (*address).to_string()).collect();
    };

    // a handheld (no app linked it): never told
    change(&["192.168.7.9:8443"]);
    refresh(&bed);
    assert!(bed.heard().is_empty());

    // the app linked it while the server was at 192.168.7.9 (create#CommandKey keeps what it learned over IP)
    set_address(
        &bed,
        &address,
        &[
            ("appLinkedDate", Value::I64(super::now())),
            ("whereSentText", text("Here: 192.168.7.9:8443")),
        ],
    );
    refresh(&bed);
    assert!(bed.heard().is_empty(), "nothing changed since it linked");

    // the server's address changes: the app's radio is told unasked
    change(&["10.0.0.4:8443", "192.168.7.9:8443"]);
    refresh(&bed);
    assert_eq!(bed.heard(), vec!["Here: 10.0.0.4:8443, 192.168.7.9:8443".to_string()]);
    assert_eq!(
        bed.field(ADDRESS, "chatAddressId", &address, "whereSentText"),
        "Here: 10.0.0.4:8443, 192.168.7.9:8443"
    );

    // another change within ten minutes waits, and goes once the ten minutes have passed
    change(&["10.0.0.5:8443"]);
    refresh(&bed);
    assert!(bed.heard().is_empty(), "at most once in ten minutes");
    set_address(
        &bed,
        &address,
        &[(
            "whereSentDate",
            Value::I64(super::now() - super::super::whereabouts::GAP_MS - 1_000),
        )],
    );
    refresh(&bed);
    assert_eq!(bed.heard(), vec!["Here: 10.0.0.5:8443".to_string()]);
    refresh(&bed);
    assert!(bed.heard().is_empty(), "only a real change goes");
}

#[test]
fn a_change_held_by_an_untrusted_link_goes_once_it_is_trusted_and_an_older_app_is_told_a_later_change() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    let address = bed.field(ADDRESS, "externalKey", &key_of(&bed.ann).to_hex(), "chatAddressId");
    let published = Arc::new(Mutex::new(vec!["192.168.7.2:8443".to_string()]));
    let read = Arc::clone(&published);
    moqui_core::service::client_lan::publish(
        bed.ctx.factory(),
        "ab".repeat(32),
        Arc::new(move || moqui_lib::sync::lock(&read).clone()),
    );
    let change = |addresses: &[&str]| {
        *moqui_lib::sync::lock(&published) = addresses.iter().map(|address| (*address).to_string()).collect();
    };
    // an app linked before the mark (no text kept): the first read after the start is its start, unsent
    set_address(&bed, &address, &[("appLinkedDate", Value::I64(super::now()))]);
    refresh(&bed);
    assert!(bed.heard().is_empty());
    assert_eq!(
        bed.field(ADDRESS, "chatAddressId", &address, "whereSentText"),
        "Here: 192.168.7.2:8443"
    );
    // its text lost again (as an older app's is): a change this process saw is sent to it
    set_address(&bed, &address, &[("whereSentText", Value::Null)]);
    change(&["10.0.0.4:8443"]);
    refresh(&bed);
    assert_eq!(bed.heard(), vec!["Here: 10.0.0.4:8443".to_string()]);

    // the radio's link not trusted (a TCP radio on another host): the change waits, and goes once it is trusted
    bed.set_radio(&[("tcpHost", text("192.168.1.40"))]);
    set_address(&bed, &address, &[("whereSentDate", Value::Null)]);
    change(&["10.0.0.5:8443"]);
    refresh(&bed);
    assert!(
        bed.heard().is_empty(),
        "not over a link anyone on its network could use"
    );
    bed.set_radio(&[("trustNetwork", text("Y"))]);
    refresh(&bed);
    assert_eq!(bed.heard(), vec!["Here: 10.0.0.5:8443".to_string()]);
}

#[test]
fn a_radios_clock_is_not_set_from_an_unsure_clock_unless_an_administrator_sets_it_anyway() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    use super::super::clock::allowed;
    // the platform cannot say: as before, set
    assert!(allowed(&bed.facade, RADIO_ID));
    clock_sync::set_for_factory(bed.ctx.factory(), Some(ClockSync::Unsynced));
    assert!(!allowed(&bed.facade, RADIO_ID));
    bed.set_radio(&[("clockAnyway", text("Y"))]);
    assert!(allowed(&bed.facade, RADIO_ID));
    bed.set_radio(&[("clockAnyway", text("N"))]);
    clock_sync::set_for_factory(bed.ctx.factory(), Some(ClockSync::Synced));
    assert!(allowed(&bed.facade, RADIO_ID));

    // a session that connected under an unsure clock holds the clock back until it may be set
    clock_sync::set_for_factory(bed.ctx.factory(), Some(ClockSync::Unsynced));
    let old = bed.session.borrow_mut().take().expect("the bed's session");
    old.close(bed.adapter.inner());
    bed.set_radio(&[("statusId", text("MrsNotConnected"))]);
    bed.open();
    assert!(!bed.session.borrow().as_ref().unwrap().clock_set);
    clock_sync::set_for_factory(bed.ctx.factory(), Some(ClockSync::Synced));
    refresh(&bed);
    assert!(bed.session.borrow().as_ref().unwrap().clock_set);
}
