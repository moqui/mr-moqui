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

//! Vaults and items (§3.1 to §3.4, §3.10 to §3.12).

use serde_json::json;

use moqui_lib::object::Value;

use super::{add_item, all_text, event_kinds, new_id, open_vault, setup, shared_vault, sys, Client};

/// No row of a personal vault holds an item's name, type or value in the clear: the body is sealed in the client,
/// the vault's name is in its sealed header, and a write that gives a clear name or type is refused.
#[test]
fn no_row_of_a_personal_vault_holds_an_items_name_type_or_value_in_the_clear() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let mut alice = Client::new(&facade, "alice");
    let vault_id = shared_vault(&mut alice, &mut []);
    let body = json!({ "v": 1, "type": "login", "name": "Bank of Example", "fields": { "username": "alice-at-bank",
                       "password": "hunter2-very-secret" } });
    let item_id = add_item(&mut alice, &vault_id, 1, &body);
    let sealed = alice
        .op(
            json!({ "op": "item_seal", "revision": 1, "vault_id": vault_id, "item_id": item_id, "key_version": 1,
                    "body": body.to_string().replace("hunter2", "hunter3") }),
        )
        .unwrap();
    alice
        .call(
            "update#VaultItem",
            json!({ "vaultItemId": item_id, "expectedRevision": 1, "keyVersion": 1,
                    "wrappedItemKey": sealed["wrapped_item_key"], "bodyCipher": sealed["sealed_body"] }),
        )
        .unwrap();
    for entity in [
        "moqui.security.vault.Vault",
        "moqui.security.vault.VaultItem",
        "moqui.security.vault.VaultItemHistory",
        "moqui.security.vault.VaultMember",
        "moqui.security.vault.VaultKeyVersion",
    ] {
        for value in all_text(&facade, entity) {
            for clear in ["Bank of Example", "hunter2", "hunter3", "alice-at-bank", "login"] {
                assert!(!value.contains(clear), "{entity} holds {clear} in the clear: {value}");
            }
        }
    }
    // the client opens it, at the history's revision too
    let items = alice.call("list#VaultItems", json!({ "vaultId": vault_id })).unwrap();
    let item = &items["itemList"][0];
    let opened = alice
        .op(
            json!({ "op": "item_open", "vault_id": vault_id, "item_id": item_id, "key_version": 1,
                    "wrapped_item_key": item["wrappedItemKey"], "sealed_body": item["bodyCipher"] }),
        )
        .unwrap();
    assert!(opened["body"].as_str().unwrap().contains("hunter3"));
    // a clear name or type on a personal item, or a clear name on a personal vault, is refused
    let clear = json!({ "vaultId": vault_id, "vaultItemId": new_id("item"), "keyVersion": 1,
                        "wrappedItemKey": sealed["wrapped_item_key"], "bodyCipher": sealed["sealed_body"],
                        "itemName": "Bank of Example" });
    assert!(alice
        .call("create#VaultItem", clear)
        .unwrap_err()
        .contains("never in the clear"));
    let named = json!({ "vaultId": new_id("vault"), "vaultKindEnumId": "VkPersonal", "lockEnumId": "VlSingleSecret",
                        "vaultName": "My bank", "secretKindEnumId": "VsPassword", "secretWrap": { "x": 1 } });
    assert!(alice
        .call("create#Vault", named)
        .unwrap_err()
        .contains("never in the clear"));
    let kinds = event_kinds(&alice, &vault_id);
    assert_eq!(kinds, ["VeVaultCreated", "VeItemCreated", "VeItemUpdated"]);
}

/// A non-member gets no wrap and no body: the vault, its items and an item's history are "not found" to them, and a
/// write is refused; a reader reads and does not write.
#[test]
fn a_non_member_gets_no_wrap_and_no_body() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let mut alice = Client::new(&facade, "alice");
    let mut bob = Client::new(&facade, "bob");
    let carol = Client::new(&facade, "carol");
    let vault_id = shared_vault(&mut alice, &mut [(&mut bob, "read")]);
    let item_id = add_item(
        &mut alice,
        &vault_id,
        1,
        &json!({ "v": 1, "type": "note", "name": "n", "fields": {} }),
    );

    for (name, parameters) in [
        ("get#Vault", json!({ "vaultId": vault_id })),
        ("list#VaultItems", json!({ "vaultId": vault_id })),
        ("list#VaultItemHistory", json!({ "vaultItemId": item_id })),
        ("list#VaultEvents", json!({ "vaultId": vault_id })),
        ("delete#VaultItem", json!({ "vaultItemId": item_id })),
    ] {
        let refused = carol.call(name, parameters).unwrap_err();
        assert!(
            refused.contains("No vault") || refused.contains("No item"),
            "{name}: {refused}"
        );
    }
    let listed = carol.call("list#Vaults", json!({})).unwrap();
    assert_eq!(listed["vaultList"], json!([]));

    // the reader opens the vault through the chain and reads the item, and may not write
    open_vault(&mut bob, &vault_id).unwrap();
    let items = bob.call("list#VaultItems", json!({ "vaultId": vault_id })).unwrap();
    let item = &items["itemList"][0];
    let opened = bob
        .op(
            json!({ "op": "item_open", "vault_id": vault_id, "item_id": item_id, "key_version": 1,
                    "wrapped_item_key": item["wrappedItemKey"], "sealed_body": item["bodyCipher"] }),
        )
        .unwrap();
    assert!(opened["body"].as_str().unwrap().contains("note"));
    let write = json!({ "vaultItemId": item_id, "expectedRevision": 1, "keyVersion": 1,
                        "wrappedItemKey": item["wrappedItemKey"], "bodyCipher": item["bodyCipher"] });
    assert!(bob.call("update#VaultItem", write).unwrap_err().contains("role"));
    let vault = bob.call("get#Vault", json!({ "vaultId": vault_id })).unwrap();
    let wraps = vault["wraps"].as_array().unwrap();
    assert_eq!(wraps.len(), 1);
    assert_eq!(wraps[0]["member_user_id"], json!("bob"));
}

/// A single-secret vault is personal, with no members and no recovery; an operational vault needs VAULT_ADMIN and keeps
/// recovery on or two members.
#[test]
fn a_single_secret_vault_refuses_members_and_recovery_and_an_operational_vault_needs_its_rules() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let mut alice = Client::new(&facade, "alice");
    let secret = json!({ "vaultId": new_id("vault"), "vaultKindEnumId": "VkPersonal", "lockEnumId": "VlSingleSecret",
                         "secretKindEnumId": "VsGenerated", "secretWrap": { "sealed": "00" } });
    let mut with_members = secret.clone();
    with_members["memberWraps"] = json!([{ "vault_id": "x" }]);
    assert!(alice
        .call("create#Vault", with_members)
        .unwrap_err()
        .contains("no members"));
    let mut with_recovery = secret.clone();
    with_recovery["recoveryOn"] = json!("Y");
    assert!(alice
        .call("create#Vault", with_recovery)
        .unwrap_err()
        .contains("no recovery"));
    let mut operational = secret.clone();
    operational["vaultKindEnumId"] = json!("VkOperational");
    operational["vaultName"] = json!("prod");
    assert!(alice
        .call("create#Vault", operational)
        .unwrap_err()
        .contains("VAULT_ADMIN"));
    // a password's wrap under the Argon2id floor is refused
    let mut weak = secret.clone();
    weak["secretKindEnumId"] = json!("VsPassword");
    weak["secretWrap"] = json!({ "m_kib": 1024, "t": 3, "p": 1, "salt": "00".repeat(16), "sealed": "ab".repeat(60) });
    assert!(alice.call("create#Vault", weak).unwrap_err().contains("parameters"));
    alice.call("create#Vault", secret.clone()).unwrap();
    // its owner alone reads it
    let vault = alice
        .call("get#Vault", json!({ "vaultId": secret["vaultId"] }))
        .unwrap();
    assert_eq!(vault["secretWrap"], json!({ "sealed": "00" }));
    let bob = Client::new(&facade, "bob");
    assert!(bob.call("get#Vault", json!({ "vaultId": secret["vaultId"] })).is_err());

    // an operational vault with one member and recovery off is refused (with VAULT_ADMIN granted)
    super::sys(|| {
        for (entity, fields) in [
            ("moqui.security.UserGroup", json!({ "userGroupId": "VAULT_TEST_ADMIN" })),
            (
                "moqui.security.UserGroupMember",
                json!({ "userGroupId": "VAULT_TEST_ADMIN", "userId": "alice", "fromDate": 0 }),
            ),
            (
                "moqui.security.UserGroupPermission",
                json!({ "userGroupId": "VAULT_TEST_ADMIN", "userPermissionId": "VAULT_ADMIN", "fromDate": 0 }),
            ),
        ] {
            let mut row = facade.make_value(entity).unwrap();
            for (name, given) in fields.as_object().unwrap() {
                row.set(name.as_str(), moqui_lib::json::from_json(given));
            }
            row.create(&facade).unwrap();
        }
    });
    let vault_id = new_id("vault");
    let members = json!([alice.member("manage")]);
    let entry = alice
        .op(json!({ "op": "key_version_first", "vault_id": vault_id, "members": members }))
        .unwrap();
    alice
        .op(json!({ "op": "vault_key_new", "vault_id": vault_id, "key_version": 1 }))
        .unwrap();
    let wrap = alice
        .op(
            json!({ "op": "vault_key_wrap_member", "vault_id": vault_id, "key_version": 1, "member_user_id": "alice",
                    "member_key_id": alice.key_id, "member_public": alice.public }),
        )
        .unwrap();
    let create = json!({ "vaultId": vault_id, "vaultKindEnumId": "VkOperational", "lockEnumId": "VlSharedKey",
                         "vaultName": "prod", "recoveryOn": "N", "entry": entry, "memberWraps": [wrap] });
    let refused = alice.call("create#Vault", create.clone()).unwrap_err();
    assert!(refused.contains("recovery on or at least two members"), "{refused}");
    // recovery is on only with the recovery key in the member list (tests/recovery.rs), never by the flag alone
    let mut with_recovery = create;
    with_recovery["recoveryOn"] = json!("Y");
    let refused = alice.call("create#Vault", with_recovery).unwrap_err();
    assert!(refused.contains("lists the organization's recovery key"), "{refused}");
    alice.check("bob");
    let checks = alice.checks();
    let members = json!([alice.member("manage"), bob.member("approve")]);
    let entry = alice
        .op(json!({ "op": "key_version_first", "vault_id": vault_id, "members": members, "key_checks": checks }))
        .unwrap();
    let bob_wrap = alice
        .op(
            json!({ "op": "vault_key_wrap_member", "vault_id": vault_id, "key_version": 1, "member_user_id": "bob",
                    "member_key_id": bob.key_id, "member_public": bob.public, "key_checks": checks }),
        )
        .unwrap();
    let two = json!({ "vaultId": vault_id, "vaultKindEnumId": "VkOperational", "lockEnumId": "VlSharedKey",
                      "vaultName": "prod", "entry": entry, "memberWraps": [wrap, bob_wrap] });
    alice.call("create#Vault", two).unwrap();

    // an operational item's binding is unique in its vault, on update too, and its clear columns change all together
    super::sys(|| {
        let mut row = facade.make_value("moqui.security.vault.VaultItemType").unwrap();
        row.set("vaultItemTypeId", moqui_lib::object::Value::string("login"));
        row.create(&facade).unwrap();
    });
    let mut item = |binding: &str| {
        let item_id = new_id("item");
        let label = json!({ "item_type": "login", "binding": binding, "name": binding });
        let sealed = alice
            .op(json!({ "op": "item_seal", "revision": 1, "vault_id": vault_id, "item_id": item_id, "key_version": 1, "label": label,
                        "body": "{}" }))
            .unwrap();
        let create = json!({ "vaultId": vault_id, "vaultItemId": item_id, "keyVersion": 1,
                             "wrappedItemKey": sealed["wrapped_item_key"], "bodyCipher": sealed["sealed_body"],
                             "vaultItemTypeId": "login", "bindingKey": binding, "itemName": binding });
        alice.call("create#VaultItem", create.clone()).unwrap();
        (item_id, create)
    };
    let (_, first) = item("b1");
    let (second_id, second) = item("b2");
    let mut moved = second.clone();
    moved["vaultItemId"] = json!(second_id);
    moved["expectedRevision"] = json!(1);
    moved["bindingKey"] = json!("b1");
    assert!(alice
        .call("update#VaultItem", moved.clone())
        .unwrap_err()
        .contains("taken"));
    let mut renamed = moved;
    renamed.as_object_mut().unwrap().remove("bindingKey");
    renamed.as_object_mut().unwrap().remove("vaultItemTypeId");
    renamed["itemName"] = json!("other");
    assert!(alice
        .call("update#VaultItem", renamed)
        .unwrap_err()
        .contains("type, binding and name"));
    let mut again = first;
    again["vaultItemId"] = json!(new_id("item"));
    assert!(alice.call("create#VaultItem", again).unwrap_err().contains("taken"));
}

/// Deleting a vault needs a recent sign-in, and its id is never given again: its events stay, and a vault made with
/// the same id would show them to its members. A taken id is refused in the same words.
#[test]
fn a_deletion_needs_a_recent_sign_in_and_a_deleted_vaults_id_is_not_given_again() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let alice = Client::new(&facade, "alice");
    let bob = Client::new(&facade, "bob");
    let vault_id = new_id("vault");
    let secret = json!({ "vaultId": vault_id, "vaultKindEnumId": "VkPersonal", "lockEnumId": "VlSingleSecret",
                         "secretKindEnumId": "VsGenerated", "secretWrap": { "sealed": "00" } });
    alice.call("create#Vault", secret.clone()).unwrap();
    let taken = bob.call("create#Vault", secret.clone()).unwrap_err();
    assert!(taken.contains("is not available"), "{taken}");
    let refused = alice.call("delete#Vault", json!({ "vaultId": vault_id })).unwrap_err();
    assert!(refused.contains("reauthRequired"), "{refused}");
    super::strong_login("alice", 0);
    super::call("delete#Vault", json!({ "vaultId": vault_id })).unwrap();
    let reused = super::call("create#Vault", secret).unwrap_err();
    assert!(reused.contains("is not available"), "{reused}");
    assert_eq!(reused.replace("alice", ""), taken.replace("bob", ""));
}

/// A removal's rotation takes the vault's sealed header to the new key version; an item key made before that version
/// is replaced at the item's first write after it (decision (c)); a single-secret vault's owner stores a new wrap only
/// after a strong, recent sign-in, with the KDF floor checked.
#[test]
fn a_rotation_keeps_the_header_an_old_item_key_is_replaced_and_a_secret_wrap_is_stored() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let mut alice = Client::new(&facade, "alice");
    let bob = Client::new(&facade, "bob");
    let vault_id = new_id("vault");
    alice.check("bob");
    let checks = alice.checks();
    let members = json!([alice.member("manage"), bob.member("read")]);
    let entry = alice
        .op(json!({ "op": "key_version_first", "vault_id": vault_id, "members": members, "key_checks": checks }))
        .unwrap();
    alice
        .op(json!({ "op": "vault_key_new", "vault_id": vault_id, "key_version": 1 }))
        .unwrap();
    let wraps: Vec<serde_json::Value> = members
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            alice
                .op(
                    json!({ "op": "vault_key_wrap_member", "vault_id": vault_id, "key_version": 1,
                            "member_user_id": m["user_id"], "member_key_id": m["key_id"], "member_public": m["public"],
                            "key_checks": checks }),
                )
                .unwrap()
        })
        .collect();
    let header = alice
        .op(json!({ "op": "header_seal", "vault_id": vault_id, "key_version": 1, "header": "{\"name\":\"Family\"}" }))
        .unwrap();
    alice
        .call(
            "create#Vault",
            json!({ "vaultId": vault_id, "vaultKindEnumId": "VkPersonal", "lockEnumId": "VlSharedKey", "entry": entry,
                    "memberWraps": wraps, "headerCipher": header["header_cipher"] }),
        )
        .unwrap();
    let item_id = add_item(
        &mut alice,
        &vault_id,
        1,
        &json!({ "v": 1, "type": "note", "name": "n" }),
    );
    let vault = alice.call("get#Vault", json!({ "vaultId": vault_id })).unwrap();
    let items = alice.call("list#VaultItems", json!({ "vaultId": vault_id })).unwrap()["itemList"].clone();
    let rotate = |alice: &mut Client, with_header: bool| {
        let mut request = json!({ "op": "vault_rotate", "entries": vault["entries"], "members": [alice.member("manage")],
                                  "items": [{ "item_id": item_id, "wrapped_item_key": items[0]["wrappedItemKey"] }],
                                  "key_checks": checks });
        if with_header {
            request["header_cipher"] = vault["vault"]["headerCipher"].clone();
        }
        alice.op(request).unwrap()
    };
    let remove = |rotated: &serde_json::Value| {
        json!({ "vaultId": vault_id, "userId": "bob", "expectedRevision": vault["vault"]["revision"],
                "entry": rotated["entry"], "itemKeys": rotated["item_keys"], "memberWraps": rotated["member_wraps"],
                "headerCipher": rotated["header_cipher"] })
    };
    // a rotation that leaves the header behind is refused
    let without = rotate(&mut alice, false);
    let refused = alice.call("remove#VaultMember", remove(&without)).unwrap_err();
    assert!(refused.contains("header again"), "{refused}");
    alice
        .op(json!({ "op": "vault_key_forget", "vault_id": vault_id, "key_version": 2 }))
        .unwrap();
    let rotated = rotate(&mut alice, true);
    alice.call("remove#VaultMember", remove(&rotated)).unwrap();
    let after = alice.call("get#Vault", json!({ "vaultId": vault_id })).unwrap();
    let opened = alice
        .op(json!({ "op": "header_open", "vault_id": vault_id, "key_version": 2,
                    "header_cipher": after["vault"]["headerCipher"] }))
        .unwrap();
    assert_eq!(opened["header"], json!("{\"name\":\"Family\"}"));

    // the item's key was made at version 1: a write at version 2 that keeps it is refused, a new item key is taken
    let row = alice.call("list#VaultItems", json!({ "vaultId": vault_id })).unwrap()["itemList"][0].clone();
    assert_eq!(
        (row["keyVersion"].as_i64(), row["itemKeyVersion"].as_i64()),
        (Some(2), Some(1))
    );
    let refused = alice
        .call(
            "update#VaultItem",
            json!({ "vaultItemId": item_id, "expectedRevision": 1, "keyVersion": 2,
                    "wrappedItemKey": row["wrappedItemKey"], "bodyCipher": row["bodyCipher"] }),
        )
        .unwrap_err();
    assert!(refused.contains("new item key"), "{refused}");
    let fresh = alice
        .op(
            json!({ "op": "item_seal", "revision": 2, "opened_revision": 1, "vault_id": vault_id, "item_id": item_id, "key_version": 2,
                    "body": "{}", "wrapped_item_key": row["wrappedItemKey"], "wrapped_key_version": 2 }),
        )
        .unwrap();
    assert_eq!(fresh["new_item_key"], json!(true));
    alice
        .call(
            "update#VaultItem",
            json!({ "vaultItemId": item_id, "expectedRevision": 1, "keyVersion": 2, "newItemKey": true,
                    "wrappedItemKey": fresh["wrapped_item_key"], "bodyCipher": fresh["sealed_body"] }),
        )
        .unwrap();

    // a single-secret vault's new wrap: a strong, recent sign-in, the Argon2id floor checked
    let secret_id = new_id("vault");
    alice
        .call(
            "create#Vault",
            json!({ "vaultId": secret_id, "vaultKindEnumId": "VkPersonal", "lockEnumId": "VlSingleSecret",
                    "secretKindEnumId": "VsGenerated", "secretWrap": { "sealed": "00" } }),
        )
        .unwrap();
    let update = json!({ "vaultId": secret_id, "expectedRevision": 1, "secretWrap": { "sealed": "abcd" } });
    let weak = alice.call("update#VaultSecretWrap", update.clone()).unwrap_err();
    assert!(weak.contains("strongAuth"), "{weak}");
    super::strong_login("alice", 0);
    let floor = super::call(
        "update#VaultSecretWrap",
        json!({ "vaultId": secret_id, "expectedRevision": 1, "secretKindEnumId": "VsPassword",
                "secretWrap": { "m_kib": 1024, "t": 3, "p": 1, "salt": "00".repeat(16), "sealed": "ab".repeat(60) } }),
    )
    .unwrap_err();
    assert!(floor.contains("parameters"), "{floor}");
    super::call("update#VaultSecretWrap", update).unwrap();
    let stored = super::call("get#Vault", json!({ "vaultId": secret_id })).unwrap();
    assert_eq!(stored["secretWrap"], json!({ "sealed": "abcd" }));
    assert!(event_kinds(&alice, &secret_id).iter().any(|k| k == "VeSecretRewrapped"));
}

/// A rename seals a personal vault's header again: a manager (a single-secret vault's owner) from the revision they
/// read, ciphertext only, with its event; a writer, an older revision and a header that is not ciphertext are refused.
#[test]
fn a_rename_seals_the_header_again_for_a_manager_from_the_revision_read() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let mut alice = Client::new(&facade, "alice");
    let mut bob = Client::new(&facade, "bob");
    let vault_id = shared_vault(&mut alice, &mut [(&mut bob, "write")]);
    let header = alice
        .op(json!({ "op": "header_seal", "vault_id": vault_id, "key_version": 1, "header": "{\"name\":\"Family\"}" }))
        .unwrap();
    let rename = |revision: i64| json!({ "vaultId": vault_id, "expectedRevision": revision, "headerCipher": header["header_cipher"] });
    let refused = bob.call("update#VaultHeader", rename(1)).unwrap_err();
    assert!(refused.contains("role"), "{refused}");
    let refused = alice.call("update#VaultHeader", rename(0)).unwrap_err();
    assert!(refused.contains("changed since"), "{refused}");
    let clear = json!({ "vaultId": vault_id, "expectedRevision": 1, "headerCipher": "Family" });
    assert!(alice.call("update#VaultHeader", clear).is_err());
    let mut stale = rename(1);
    stale["keyVersion"] = json!(2);
    let refused = alice.call("update#VaultHeader", stale).unwrap_err();
    assert!(refused.contains("another key version"), "{refused}");
    let mut current = rename(1);
    current["keyVersion"] = json!(1);
    let renamed = alice.call("update#VaultHeader", current).unwrap();
    assert_eq!(renamed["revision"], json!(2));
    // the members open the new name with the vault key; no row holds it in the clear
    open_vault(&mut bob, &vault_id).unwrap();
    let stored = bob.call("get#Vault", json!({ "vaultId": vault_id })).unwrap();
    let opened = bob
        .op(json!({ "op": "header_open", "vault_id": vault_id, "key_version": 1,
                    "header_cipher": stored["vault"]["headerCipher"] }))
        .unwrap();
    assert_eq!(opened["header"], json!("{\"name\":\"Family\"}"));
    for value in all_text(&facade, "moqui.security.vault.Vault") {
        assert!(!value.contains("Family"), "{value}");
    }
    assert!(event_kinds(&alice, &vault_id).iter().any(|k| k == "VeHeaderChanged"));

    // a single-secret vault's owner renames it; no one else finds it
    let secret_id = new_id("vault");
    alice
        .call(
            "create#Vault",
            json!({ "vaultId": secret_id, "vaultKindEnumId": "VkPersonal", "lockEnumId": "VlSingleSecret",
                    "secretKindEnumId": "VsGenerated", "secretWrap": { "sealed": "00" } }),
        )
        .unwrap();
    let rename = json!({ "vaultId": secret_id, "expectedRevision": 1, "headerCipher": "abcd" });
    assert!(bob
        .call("update#VaultHeader", rename.clone())
        .unwrap_err()
        .contains("No vault"));
    assert_eq!(alice.call("update#VaultHeader", rename).unwrap()["revision"], json!(2));
}

/// plans/archive/Autofill-Tools.md §3.4 and D8: a fill or a copy from a vault others share is an event with the item and its
/// own URI; one from a vault the user holds alone is not sent; a non-member's ask names no item; only the two uses.
#[test]
fn a_use_is_recorded_for_a_vault_others_share_and_never_for_ones_own() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let mut ann = Client::new(&facade, "use-ann");
    let mut ben = Client::new(&facade, "use-ben");
    let carl = Client::new(&facade, "use-carl");
    let shared = shared_vault(&mut ann, &mut [(&mut ben, "write")]);
    let item = add_item(&mut ann, &shared, 1, &json!({ "type": "login", "name": "Router" }));
    ben.call(
        "record#VaultItemUse",
        json!({ "vaultItemId": item, "useEnumId": "VeItemFill",
                                            "uri": "https://example.com/login\u{7}" }),
    )
    .unwrap();
    ann.call(
        "record#VaultItemUse",
        json!({ "vaultItemId": item, "useEnumId": "VeItemCopy" }),
    )
    .unwrap();
    let kinds = event_kinds(&ann, &shared);
    assert!(
        kinds.ends_with(&["VeItemFill".to_string(), "VeItemCopy".to_string()]),
        "{kinds:?}"
    );
    let events = ann.call("list#VaultEvents", json!({ "vaultId": shared })).unwrap();
    let fill = events["eventList"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["eventTypeEnumId"] == json!("VeItemFill"))
        .unwrap();
    assert_eq!(fill["userId"], json!("use-ben"));
    assert_eq!(fill["detail"], json!("Item filled for https://example.com/login"));

    // a vault only Ann holds: its use is not sent
    let own = shared_vault(&mut ann, &mut []);
    let mine = add_item(&mut ann, &own, 1, &json!({ "type": "login", "name": "Mine" }));
    let refused = ann
        .call(
            "record#VaultItemUse",
            json!({ "vaultItemId": mine, "useEnumId": "VeItemFill" }),
        )
        .unwrap_err();
    assert!(refused.contains("only you hold"), "{refused}");
    assert!(!event_kinds(&ann, &own).iter().any(|kind| kind == "VeItemFill"));

    // a non-member learns nothing of the item; a use is only a fill or a copy
    let unknown = carl
        .call(
            "record#VaultItemUse",
            json!({ "vaultItemId": item, "useEnumId": "VeItemFill" }),
        )
        .unwrap_err();
    assert!(unknown.contains("No item"), "{unknown}");
    let wrong = ben
        .call(
            "record#VaultItemUse",
            json!({ "vaultItemId": item, "useEnumId": "VeItemDeleted" }),
        )
        .unwrap_err();
    assert!(wrong.contains("VeItemFill or VeItemCopy"), "{wrong}");
}

/// How much a person keeps is limited by the conf: a write past a limit is refused, what is stored stays readable and
/// removable, the oldest revisions of an item go first, and a delivery filed makes room for another.
#[test]
fn how_much_a_person_keeps_is_limited_by_the_conf() {
    let (ctx, facade) = super::setup_with(
        r#"<moqui-conf><vault max-vaults="2" max-items="2" max-revisions="2" keep-revision-days="0" max-megabytes="1" max-unfiled-deliveries="1"/></moqui-conf>"#,
    );
    let _guard = ctx.enter();
    let alice = Client::new(&facade, "alice");
    let vault = |id: &str| {
        json!({ "vaultId": id, "vaultKindEnumId": "VkPersonal", "lockEnumId": "VlSingleSecret",
                "secretKindEnumId": "VsGenerated", "secretWrap": { "sealed": "00" } })
    };
    let vaults = [new_id("vault"), new_id("vault")];
    for id in &vaults {
        alice.call("create#Vault", vault(id)).unwrap();
    }
    let over = alice.call("create#Vault", vault(&new_id("vault"))).unwrap_err();
    assert!(over.contains("You have 2 vaults"), "{over}");

    // the items count over all of the person's vaults
    let item = |vault_id: &str, id: &str| {
        alice.call(
            "create#VaultItem",
            json!({ "vaultId": vault_id, "vaultItemId": id, "keyVersion": 1, "wrappedItemKey": "aa", "bodyCipher": "bb" }),
        )
    };
    let items = [new_id("item"), new_id("item")];
    item(&vaults[0], &items[0]).unwrap();
    item(&vaults[1], &items[1]).unwrap();
    let over = item(&vaults[0], &new_id("item")).unwrap_err();
    assert!(over.contains("Your vaults hold 2 items"), "{over}");
    // asked for by id, a vault's own items only, with their bodies
    let ids = json!({ "vaultId": vaults[0], "itemIds": items.join(",") });
    let listed = alice.call("list#VaultItems", ids).unwrap()["itemList"].clone();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["vaultItemId"], json!(items[0]));
    assert_eq!(listed[0]["bodyCipher"], json!("bb"));

    // an item keeps its newest revisions, and they count in the megabytes with it
    let update = |revision: i64, kilobytes: usize| {
        alice.call(
            "update#VaultItem",
            json!({ "vaultItemId": items[0], "expectedRevision": revision, "keyVersion": 1, "wrappedItemKey": "aa",
                    "bodyCipher": "bb".repeat(kilobytes * 1024) }),
        )
    };
    for revision in 1..=4 {
        update(revision, 1).unwrap();
    }
    let kept = alice
        .call("list#VaultItemHistory", json!({ "vaultItemId": items[0] }))
        .unwrap();
    let revisions: Vec<i64> = kept["historyList"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["revision"].as_i64().unwrap())
        .collect();
    assert_eq!(revisions, [4, 3]);
    sys(|| {
        let mut row = facade
            .find("moqui.security.vault.VaultItem")
            .unwrap()
            .eq("vaultItemId", Value::string(&items[1]))
            .one()
            .unwrap()
            .unwrap();
        // loaded with no size of its own: it counts by its length
        row.set("bodyCipher", Value::string("bb".repeat(1024 * 1024 - 4 * 1024)));
        row.set("bodyBytes", Value::Null);
        row.update(&facade).unwrap();
    });
    update(5, 1).unwrap();
    // a new revision that does not fit lets the item's own oldest ones go first; the count of items does not matter to it
    update(6, 3).unwrap();
    let kept = || {
        alice
            .call("list#VaultItemHistory", json!({ "vaultItemId": items[0] }))
            .unwrap()["historyList"]
            .as_array()
            .map_or(0, Vec::len)
    };
    assert_eq!(kept(), 1);
    let over = update(7, 5).unwrap_err();
    assert!(over.contains("Your vaults hold 1 MB"), "{over}");
    super::strong_login("alice", 0);
    super::call("delete#VaultItem", json!({ "vaultItemId": items[1] })).unwrap();
    assert_eq!(
        super::call("list#Vaults", json!({})).unwrap()["vaultList"]
            .as_array()
            .map_or(0, Vec::len),
        2
    );
}

/// An earlier revision stays for `vault@keep-revision-days`, past the number of them kept else, so nobody writes an
/// earlier value away; past four times the number a write waits, but for the one a removed member calls for.
#[test]
fn a_recent_earlier_revision_is_not_written_away() {
    let (ctx, facade) =
        super::setup_with(r#"<moqui-conf><vault max-revisions="1" keep-revision-days="30"/></moqui-conf>"#);
    let _guard = ctx.enter();
    let alice = Client::new(&facade, "alice");
    let (vault_id, item_id) = (new_id("vault"), new_id("item"));
    alice
        .call(
            "create#Vault",
            json!({ "vaultId": vault_id, "vaultKindEnumId": "VkPersonal", "lockEnumId": "VlSingleSecret",
                    "secretKindEnumId": "VsGenerated", "secretWrap": { "sealed": "00" } }),
        )
        .unwrap();
    alice
        .call(
            "create#VaultItem",
            json!({ "vaultId": vault_id, "vaultItemId": item_id, "keyVersion": 1, "wrappedItemKey": "aa", "bodyCipher": "bb" }),
        )
        .unwrap();
    let update = |revision: i64, new_item_key: bool| {
        alice.call(
            "update#VaultItem",
            json!({ "vaultItemId": item_id, "expectedRevision": revision, "keyVersion": 1, "wrappedItemKey": "aa",
                    "bodyCipher": "bb", "newItemKey": new_item_key }),
        )
    };
    for revision in 1..=4 {
        update(revision, false).unwrap();
    }
    let refused = update(5, false).unwrap_err();
    assert!(refused.contains("changed 4 times in the last 30 days"), "{refused}");
    // the item's key is of a version before the vault's, as after a removal
    let set = |entity: &str, name: &str, given: Value| {
        sys(|| {
            let rows = facade
                .find(entity)
                .unwrap()
                .eq("vaultItemId", Value::string(&item_id))
                .list()
                .unwrap();
            for row in rows.iter() {
                let mut row = row.clone();
                row.set(name, given.clone());
                row.update(&facade).unwrap();
            }
        });
    };
    set("moqui.security.vault.VaultItem", "itemKeyVersion", Value::I64(0));
    update(5, true).unwrap();
    // once they are old enough the number kept holds again
    let old = moqui_core::user::now_millis() - 31 * 24 * 60 * 60 * 1000;
    set(
        "moqui.security.vault.VaultItemHistory",
        "changedDate",
        moqui_core::user::stamp_value(old),
    );
    update(6, false).unwrap();
    let kept = alice
        .call("list#VaultItemHistory", json!({ "vaultItemId": item_id }))
        .unwrap();
    assert_eq!(kept["historyList"].as_array().map_or(0, Vec::len), 1);
}
