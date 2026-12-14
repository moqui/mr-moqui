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

fn owner(id: &str) -> Reliance {
    Reliance {
        record_entity_name: "moqui.test.Action".into(),
        record_id: id.into(),
        purpose: "review".into(),
        audience: "reviewers".into(),
        retain_until: Some(Timestamp::UNIX_EPOCH),
    }
}

fn allowed(_: Operation, _: &Reliance) -> Result<bool, Error> {
    Ok(true)
}

fn fixture() -> EntityFacade {
    let facade = crate::testing::open_groups("content");
    facade.assume_db_tables();
    facade
}

#[test]
fn shared_bytes_live_until_the_last_permitted_release() {
    let facade = fixture();
    let store = BlobStore::new(facade.clone());
    let raw = b"same bytes";
    let a = protect(&facade, &owner("A"), Evidence::Current(raw), allowed).unwrap();
    let b = protect(&facade, &owner("B"), Evidence::Current(raw), allowed).unwrap();
    assert_eq!(a.sha256, b.sha256);
    assert_ne!(a.use_id, b.use_id);
    let only_a = |_: Operation, use_: &Reliance| Ok(use_.record_id == "A");
    assert!(read_verified(&facade, &b.use_id, only_a).is_err());
    assert!(release(&facade, &b.use_id, only_a).is_err());
    assert_eq!(read_verified(&facade, &a.use_id, only_a).unwrap(), raw);
    release(&facade, &a.use_id, only_a).unwrap();
    assert!(read_verified(&facade, &a.use_id, allowed).is_err());
    let cutoff = Timestamp::now().as_millisecond() + 1000;
    assert_eq!(store.collect(cutoff, false).unwrap().blobs, 0);
    assert_eq!(read_verified(&facade, &b.use_id, allowed).unwrap(), raw);
    release(&facade, &b.use_id, allowed).unwrap();
    assert_eq!(store.collect(cutoff, false).unwrap().blobs, 1);
    let mut held = owner("retained");
    held.retain_until = None;
    let pinned = protect(&facade, &held, Evidence::Current(raw), allowed).unwrap();
    assert!(release(&facade, &pinned.use_id, allowed).is_err());
    assert!(!crate::entity::sensitive::generic_access(&facade, USE).read);
}

#[test]
fn rollback_after_content_commit_leaves_the_previous_use_intact() {
    let facade = fixture();
    let old = protect(&facade, &owner("A"), Evidence::Current(b"issued"), allowed).unwrap();
    let tx = facade.transactions_for(USE).unwrap();
    assert!(tx.begin(None).unwrap());
    let failed = protect(&facade, &owner("A"), Evidence::Current(b"not issued"), allowed).unwrap();
    tx.rollback().unwrap();
    assert!(read_verified(&facade, &failed.use_id, allowed).is_err());
    let store = BlobStore::new(facade.clone());
    assert_eq!(
        store
            .collect(Timestamp::now().as_millisecond() + 1000, false)
            .unwrap()
            .blobs,
        1
    );
    assert_eq!(read_verified(&facade, &old.use_id, allowed).unwrap(), b"issued");
}

#[test]
fn import_distinguishes_missing_unverified_mismatched_and_verified_bytes() {
    let facade = fixture();
    let original = blob_id(b"issued");
    for (raw, prior, verified) in [
        (None, Some(&*original), false),
        (Some(&b"issued"[..]), None, false),
        (Some(&b"changed"[..]), Some(&*original), false),
        (Some(&b"issued"[..]), Some(&*original), true),
    ] {
        let evidence = Evidence::Imported {
            bytes: raw,
            original_sha256: prior,
            observed_at: Timestamp::UNIX_EPOCH,
        };
        let version = protect(&facade, &owner("A"), evidence, allowed).unwrap();
        assert_eq!(version.sha256, raw.map(blob_id));
        assert_eq!(version.verified, verified);
        assert_eq!(read_verified(&facade, &version.use_id, allowed).is_ok(), verified);
        assert_eq!(read_observed(&facade, &version.use_id, allowed).ok().as_deref(), raw);
        let row = resolve(&facade, &version.use_id, Operation::Read, allowed).unwrap();
        assert_eq!(row.get("observedDate"), Some(&Value::Timestamp(Timestamp::UNIX_EPOCH)));
        assert_eq!(required(&row, "originalHash").ok().as_deref(), prior);
    }
}

#[test]
fn protected_inline_delta_and_blob_bytes_survive_working_file_move_and_purge() {
    let facade = fixture();
    let store = BlobStore::new(facade.clone());
    let path = "dbresource://working/source.md";
    let moved = "dbresource://trash/source.md";
    let page = "An unchanged line in the document.\n".repeat(200);
    for raw in [b"inline".to_vec(), page.clone().into_bytes(), vec![7; 96 * 1024]] {
        facade.write_db_resource(path, &raw).unwrap();
        facade
            .write_db_resource(path, format!("{page}replacement\n").as_bytes())
            .unwrap();
        let reviewed = facade.read_db_resource_version(path, "01").unwrap().unwrap();
        assert_eq!(reviewed, raw);
        // The working file changes between inspection and publication.
        facade.write_db_resource(path, b"changed again").unwrap();
        let version = protect(&facade, &owner("A"), Evidence::Current(&reviewed), allowed).unwrap();
        facade.move_db_resource(path, moved).unwrap();
        facade.delete_db_resource(moved).unwrap();
        store.collect(Timestamp::now().as_millisecond() + 1000, false).unwrap();
        assert_eq!(read_verified(&facade, &version.use_id, allowed).unwrap(), raw);
    }
}

#[test]
fn a_full_backup_restores_the_version_and_all_its_chunks() {
    use crate::entity::load_feed::{load_entity_xml_text, LoadOptions};
    use crate::entity::EntityDataWriter;

    let source = fixture();
    let raw = vec![0, 255, 0, 1, 2, 250];
    let version = protect(&source, &owner("A"), Evidence::Current(&raw), allowed).unwrap();
    let mut writer = EntityDataWriter::new(&source);
    writer
        .full(true)
        .entity_name("moqui.resource.ContentBlob")
        .entity_name("moqui.resource.ContentBlobChunk")
        .entity_name(USE);
    let (xml, count) = writer.text().unwrap();
    assert_eq!(count, 3);
    let target = fixture();
    let options = LoadOptions {
        only_create: true,
        ..LoadOptions::default()
    };
    let restored = load_entity_xml_text(&target, "protected", &xml, &options).unwrap();
    assert_eq!(restored.records, 3);
    assert_eq!(read_verified(&target, &version.use_id, allowed).unwrap(), raw);
}
