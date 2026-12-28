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

//! A `type="vector"` field where the database has no `pgvector` (docs/data/Vector-Search.md): the entity reads and
//! writes as any other, the field says it is not available and why, and everything that would use it is refused with
//! that reason. The path with the extension is the host integration test `vector_field`.

use super::{NearestInput, NearestQuery, VectorInput};
use crate::entity::vector::{Embedder, EmbeddingProfile, HashEmbedder};
use crate::testing;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

struct DirGuard(std::path::PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn without_pgvector_the_entity_works_and_the_vector_field_is_absent() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("moqui-vector-{}-{nanos}", std::process::id()));
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("VectorEntities.xml"),
        r#"<entities>
            <entity entity-name="VecNote" package="moqui.test">
                <field name="noteId" type="id" is-pk="true"/>
                <field name="title" type="text-medium"/>
                <field name="embedding" type="vector" embed-from="title"/>
                <field name="custom" type="vector"/>
            </entity>
        </entities>"#,
    )
    .unwrap();
    let facade = testing::open_groups_with_components("content", std::slice::from_ref(&dir));
    assert!(
        facade
            .vector_fields()
            .contains(&("moqui.test.VecNote".to_string(), "embedding".to_string())),
        "{:?}",
        facade.vector_fields()
    );

    // The entity itself is whole: its vector fields are not among its fields, and rows are written and read.
    let mut note = facade.make_value("moqui.test.VecNote").unwrap();
    note.set("noteId", Value::string("N1"));
    note.set("title", Value::string("Walnut table"));
    note.create(&facade).unwrap();
    let found = facade
        .find("moqui.test.VecNote")
        .unwrap()
        .eq("noteId", Value::string("N1"))
        .one()
        .unwrap()
        .expect("the row");
    assert_eq!(found.get("title"), Some(&Value::string("Walnut table")));
    assert!(found.get("embedding").is_none());

    // The field is not available, with a reason a screen can show or hide by.
    let status = facade.vector_status("moqui.test.VecNote", "embedding");
    assert!(!status.available, "{status:?}");
    assert!(!status.reason.is_empty(), "{status:?}");
    assert!(status.framework_filled, "{status:?}");
    assert_eq!(status.profile, "default");
    assert_eq!(status.dimensions, 1024);
    let custom = facade.vector_status("moqui.test.VecNote", "custom");
    assert!(!custom.available && !custom.framework_filled, "{custom:?}");
    let unknown = facade.vector_status("moqui.test.VecNote", "title");
    assert!(!unknown.available, "{unknown:?}");
    assert!(unknown.reason.contains("no vector field"), "{unknown:?}");

    // A nearest find, the fill job, the backlog and a set by hand are each refused with the reason and the page.
    let nearest = facade
        .find("moqui.test.VecNote")
        .unwrap()
        .nearest(NearestQuery {
            field: "embedding".to_string(),
            input: NearestInput::Text("walnut".to_string()),
            limit: None,
            min_score: None,
        })
        .nearest_list();
    let message = nearest.expect_err("no pgvector here").to_string();
    assert!(message.contains("is not available"), "{message}");
    assert!(message.contains("docs/data/Vector-Search.md"), "{message}");
    assert!(facade
        .embed_pending_vectors("moqui.test.VecNote", "embedding", 10)
        .is_err());
    assert!(facade.vector_backlog("moqui.test.VecNote", "embedding").is_err());
    let set = facade.set_vector(
        "moqui.test.VecNote",
        &[("noteId".to_string(), Value::string("N1"))],
        "custom",
        &VectorInput::Vector(vec![0.0; 1024]),
    );
    assert!(set.is_err(), "no column to set");

    // The row is still there and still written as before.
    let mut again = facade.make_value("moqui.test.VecNote").unwrap();
    again.set("noteId", Value::string("N1"));
    again.set("title", Value::string("Oak bench"));
    again.update(&facade).unwrap();
}

/// An embedder that says it is not local, as one behind a gateway endpoint outside the site does.
struct Remote(usize);

impl Embedder for Remote {
    fn model(&self) -> &str {
        "remote-model"
    }

    fn dimensions(&self) -> usize {
        self.0
    }

    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        Ok(texts.iter().map(|_| vec![0.0; self.0]).collect())
    }
}

/// Decision 7: the text of entity rows goes to an embedder that is not local only for a profile that allows it, and
/// never to an embedder of another length than the profile's.
#[test]
fn a_profile_takes_a_remote_embedder_only_when_it_allows_one() {
    let facade = testing::open();
    let mut hosted = EmbeddingProfile::named("hosted");
    hosted.dimensions = 16;
    hosted.allow_remote = true;
    let mut plain = EmbeddingProfile::named("default");
    plain.dimensions = 16;
    facade.set_embedding_profiles(vec![plain, hosted]);

    let refused = facade.install_vector_embedder("default", std::sync::Arc::new(Remote(16)));
    let message = refused.expect_err("a remote embedder needs allow-remote").to_string();
    assert!(message.contains("allow-remote"), "{message}");
    facade
        .install_vector_embedder("hosted", std::sync::Arc::new(Remote(16)))
        .expect("the profile allows a remote embedder");
    facade
        .install_vector_embedder("default", std::sync::Arc::new(HashEmbedder::new(16)))
        .expect("a local embedder of the profile's length");

    let wrong = facade.install_vector_embedder("default", std::sync::Arc::new(HashEmbedder::new(8)));
    let message = wrong.expect_err("another length").to_string();
    assert!(message.contains("16 dimensions"), "{message}");
    let unknown = facade.install_vector_embedder("no-such-profile", std::sync::Arc::new(HashEmbedder::new(16)));
    assert!(unknown.is_err());
}

#[test]
fn source_order_and_revision_invalidate_derived_vectors() {
    struct Revision(&'static str);
    impl Embedder for Revision {
        fn model(&self) -> &str {
            "same-model"
        }
        fn signature(&self) -> String {
            format!("{}#{}", self.model(), self.0)
        }
        fn dimensions(&self) -> usize {
            1024
        }
        fn embed(&self, _: &[String]) -> Result<Vec<Vec<f32>>, Error> {
            unreachable!()
        }
    }
    let mut target = super::VectorTarget {
        field: super::VectorField {
            name: "embedding".into(),
            column_name: "EMBEDDING".into(),
            profile: "default".into(),
            embed_from: vec!["title".into(), "body".into()],
            index: true,
        },
        profile: EmbeddingProfile::named("default"),
        embedder: Some(std::sync::Arc::new(Revision("one"))),
        outside_refused: false,
        version: (1, 0, 0),
    };
    let original = target.stamp().unwrap();
    assert_ne!(original, target.source_stamp(&Revision("two")));
    target.field.embed_from.reverse();
    assert_ne!(original, target.stamp().unwrap());
    // with its embedder held back, a text is refused for that reason and not for a missing one
    target.embedder = None;
    let why = |target: &super::VectorTarget| target.embedder().err().unwrap().to_string();
    assert!(why(&target).contains("no embedder"), "{}", why(&target));
    target.outside_refused = true;
    assert!(why(&target).contains("outside this server"), "{}", why(&target));
}
