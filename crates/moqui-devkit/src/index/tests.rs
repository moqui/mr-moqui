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

fn artifact(id: &str, kind: &str, name: &str) -> ArtifactRow {
    ArtifactRow {
        id: id.into(),
        kind: kind.into(),
        name: name.into(),
        short_name: extract::short_of(kind, name),
        component: "c".into(),
        path: String::new(),
        line: 1,
        column: 1,
        summary: String::new(),
        parent: None,
        origin: String::new(),
        marks: String::new(),
    }
}

#[test]
fn ranking_puts_exact_and_short_matches_first() {
    let candidates = vec![
        artifact("entity:mantle.order.OrderItem", "entity", "mantle.order.OrderItem"),
        artifact("entity:mantle.order.OrderHeader", "entity", "mantle.order.OrderHeader"),
        artifact(
            "field:mantle.order.OrderHeader.orderId",
            "field",
            "mantle.order.OrderHeader.orderId",
        ),
        artifact(
            "service:mantle.order.OrderServices.place#Order",
            "service",
            "mantle.order.OrderServices.place#Order",
        ),
    ];
    let found = rank(candidates.clone(), "OrdHdr", 10);
    assert_eq!(found[0].id, "entity:mantle.order.OrderHeader");
    assert!(found
        .iter()
        .all(|artifact| artifact.id != "entity:mantle.order.OrderItem"));
    let found = rank(candidates.clone(), "place#Order", 10);
    assert_eq!(found[0].id, "service:mantle.order.OrderServices.place#Order");
    let found = rank(candidates, "entity:mantle.order.OrderItem", 1);
    assert_eq!(found[0].id, "entity:mantle.order.OrderItem");
}

/// The stamp is of the files' locations and hashes, in any order: the same files give the same hash, and a changed,
/// added or removed file another.
#[test]
fn the_stamp_is_the_files_and_their_hashes_in_any_order() {
    let files = |list: &[(&str, &str)]| {
        list.iter()
            .map(|(location, hash)| ((*location).to_string(), (*hash).to_string()))
            .collect::<Vec<_>>()
    };
    let one = IndexStamp::of(
        files(&[("component://a/x.xml", "h1"), ("component://b/y.xml", "h2")]),
        5,
    );
    let reordered = IndexStamp::of(
        files(&[("component://b/y.xml", "h2"), ("component://a/x.xml", "h1")]),
        5,
    );
    assert_eq!(one, reordered);
    assert_eq!((one.files, one.built_at, one.hash.len()), (2, 5, 24));
    let changed = IndexStamp::of(
        files(&[("component://a/x.xml", "h3"), ("component://b/y.xml", "h2")]),
        5,
    );
    let fewer = IndexStamp::of(files(&[("component://a/x.xml", "h1")]), 5);
    assert_ne!(one.hash, changed.hash);
    assert_ne!(one.hash, fewer.hash);
    assert_ne!(IndexStamp::of(Vec::new(), 0).hash, one.hash);
}

/// A file that does not parse is in a memory index's stamp, as a server's rows keep it (stale): the same files give the
/// same stamp on both, and fixing the file changes it.
#[test]
fn a_file_that_does_not_parse_is_in_the_stamp() {
    let dir = std::env::temp_dir().join(format!("moqui-stamp-problem-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let located = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        Located {
            path,
            component: "c".to_string(),
            location: format!("component://c/entity/{name}"),
            kind: ArtifactKind::Entity,
        }
    };
    let good = located(
        "Good.xml",
        r#"<entities><entity entity-name="Good" package="p"><field name="goodId" type="id" is-pk="true"/></entity></entities>"#,
    );
    let broken = located("Broken.xml", "<entities><entity");
    let ctx = moqui_core::context::ExecutionContextFactory::test_context();
    let mut index = MemoryIndex::of_files(ctx.factory(), &[good.clone(), broken.clone()]);
    assert_eq!(index.problems.len(), 1, "{:?}", index.problems);
    let stamp = index.stamp();
    let expected = IndexStamp::of(
        vec![
            (
                good.location.clone(),
                hash_of(&std::fs::read_to_string(&good.path).unwrap()),
            ),
            (broken.location.clone(), hash_of("<entities><entity")),
        ],
        stamp.built_at,
    );
    assert_eq!(stamp, expected);

    let fixed = located("Broken.xml", "<entities/>");
    index.replace_files(ctx.factory(), &[fixed.path.display().to_string()], &[fixed]);
    assert!(index.problems.is_empty(), "{:?}", index.problems);
    assert_eq!(index.stamp().files, 2);
    assert_ne!(index.stamp().hash, stamp.hash);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The reference table answers every artifact's lists as the memory index does, in the same order: over the example
/// component's files, both ways.
#[test]
fn the_ref_table_answers_as_the_memory_index() {
    let dir = std::fs::canonicalize(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/dev/example"
    ))
    .unwrap();
    let ctx = moqui_core::context::ExecutionContextFactory::test_context();
    let index = MemoryIndex::of_files(ctx.factory(), &directory_files("example", &dir));
    assert!(index.artifacts.len() > 100, "{}", index.artifacts.len());
    let table = index.ref_table();
    let key = |entries: Vec<RefEntry>| {
        entries
            .into_iter()
            .map(|entry| {
                (
                    entry.path,
                    entry.line,
                    entry.from,
                    entry.to_id,
                    entry.other.map(|other| other.id),
                )
            })
            .collect::<Vec<_>>()
    };
    let mut compared = 0;
    for artifact in &index.artifacts {
        for direction in [Direction::In, Direction::Out] {
            let expected = key(index.refs(&artifact.id, direction));
            compared += expected.len();
            assert_eq!(
                key(table.refs(&artifact.id, direction)),
                expected,
                "{} {direction:?}",
                artifact.id
            );
        }
        assert_eq!(
            table
                .children(&artifact.id)
                .iter()
                .map(|row| &row.id)
                .collect::<Vec<_>>(),
            index
                .children(&artifact.id)
                .iter()
                .map(|row| &row.id)
                .collect::<Vec<_>>()
        );
    }
    assert!(compared > 100, "{compared}");
}

/// A project's index (a directory read on its own) walks its components' conf mounts: `/apps/Shop/Detail` goes through
/// the mount of `Shop` under `apps` in the component's `MoquiConf.xml`, as a server's index walks the merged conf's.
#[test]
fn a_project_index_walks_its_components_conf_mounts() {
    let dir = std::env::temp_dir().join(format!("moqui-project-mounts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let write = |path: &str, text: &str| {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("webroot/screen/webroot.xml", "<screen/>");
    write("webroot/screen/webroot/apps.xml", "<screen/>");
    write(
        "shop/MoquiConf.xml",
        r#"<moqui-conf><screen-facade><screen location="component://webroot/screen/webroot/apps.xml">
            <subscreens-item name="Shop" location="component://shop/screen/Shop.xml"/>
        </screen></screen-facade></moqui-conf>"#,
    );
    write("shop/screen/Shop.xml", "<screen/>");
    write("shop/screen/Shop/Detail.xml", "<screen/>");
    write(
        "shop/screen/Links.xml",
        r#"<screen><widgets><link url="/apps/Shop/Detail" text="Detail"/></widgets></screen>"#,
    );
    let mut files = directory_files("webroot", &dir.join("webroot"));
    files.extend(directory_files("shop", &dir.join("shop")));
    let ctx = moqui_core::context::ExecutionContextFactory::test_context();
    let index = MemoryIndex::of_files(ctx.factory(), &files);
    assert!(
        index
            .describe("subscreen:component://webroot/screen/webroot/apps.xml#Shop@conf")
            .is_some(),
        "{:?}",
        index.artifacts.iter().map(|artifact| &artifact.id).collect::<Vec<_>>()
    );
    let link = index
        .refs
        .iter()
        .map(|(_, row)| row)
        .find(|row| row.to_name == "/apps/Shop/Detail")
        .expect("the link");
    assert_eq!(
        link.to_id.as_deref(),
        Some("screen:component://shop/screen/Shop/Detail.xml")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A component `rows` in a scratch directory on an in-memory database, for the index's rows: its factory, the
/// component's directory, and a context entered with authorization off.
struct RowsBed {
    ctx: moqui_core::context::ExecutionContext,
    dir: PathBuf,
}

impl Drop for RowsBed {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl RowsBed {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-index-rows-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("framework")).unwrap();
        std::fs::create_dir_all(dir.join("rows")).unwrap();
        // the index reads a directory's files by their canonical paths: macOS's temp dir is under a symlink
        // (/var to /private/var), so the paths the tests compare are the canonical ones too
        let dir = std::fs::canonicalize(&dir).unwrap();
        let component = moqui_core::context::ComponentInfo {
            name: "rows".to_string(),
            version: String::new(),
            location: dir.join("rows"),
            depends_on: Vec::new(),
            purposes: Vec::new(),
        };
        let ctx = ExecutionContextFactory::test_context_with_components(
            "",
            moqui_core::service::ServicePools::idle(),
            dir.join("framework"),
            vec![component],
        );
        ctx.factory().set_entity(moqui_core::testing::open());
        Self { ctx, dir }
    }

    fn factory(&self) -> &Arc<ExecutionContextFactory> {
        self.ctx.factory()
    }

    fn write(&self, relative: &str, text: &str) -> PathBuf {
        let path = self.dir.join("rows").join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    fn files(&self) -> Vec<Located> {
        directory_files("rows", &self.dir.join("rows"))
    }

    /// The ids of the rows of `entity` whose `field` is `value`, the ids from `id_field`, sorted.
    fn ids(&self, entity: &str, field: &str, value: &str, id_field: &str) -> Vec<String> {
        let facade = self.factory().entity().unwrap();
        let _lifted = fence::lift();
        let mut ids: Vec<String> = facade
            .find(entity)
            .unwrap()
            .disable_authz()
            .eq(field, Value::string(value))
            .list()
            .unwrap()
            .values()
            .iter()
            .map(|row| text(row, id_field))
            .collect();
        ids.sort();
        ids
    }

    fn has_artifact(&self, id: &str) -> bool {
        !self.ids(ARTIFACT, "devArtifactId", id, "devArtifactId").is_empty()
    }
}

const ROWS_ENTITIES: &str = r#"<entities><entity entity-name="Thing" package="rows">
    <field name="thingId" type="id" is-pk="true"/><field name="name" type="text-medium"/>
</entity></entities>"#;

const ROWS_SERVICES: &str = r#"<services><service verb="save" noun="Thing">
    <in-parameters><auto-parameters entity-name="rows.Thing"/></in-parameters>
</service></services>"#;

/// The index's fault hook (plans/archive/design-dev-aide.md 19): an expansion of a file not read now whose write fails is
/// written again at the next update, though nothing it reads changed again.
#[test]
fn an_expansions_write_that_fails_is_written_again_at_the_next_update() {
    let bed = RowsBed::new("retry");
    let entities = bed.write("entity/ThingEntities.xml", ROWS_ENTITIES);
    bed.write("service/rows/ThingServices.xml", ROWS_SERVICES);
    let other = bed.write("service/rows/OtherServices.xml", "<services/>");
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    build_files(bed.factory(), bed.files(), false).unwrap();
    let service = "service:rows.ThingServices.save#Thing";
    let color = "parameter:service:rows.ThingServices.save#Thing@in.color";
    assert!(bed.has_artifact("parameter:service:rows.ThingServices.save#Thing@in.name"));

    // a field added to the entity: the service in its own file is expanded again, and its write fails
    lock(&FAIL_EXPANSION_WRITE).push((factory_key(bed.factory()), service.to_string()));
    std::fs::write(
        &entities,
        ROWS_ENTITIES.replace(
            r#"<field name="name""#,
            r#"<field name="color" type="id"/><field name="name""#,
        ),
    )
    .unwrap();
    update_files(bed.factory(), std::slice::from_ref(&entities)).unwrap();
    let key = (factory_key(bed.factory()), service.to_string());
    assert!(
        !lock(&FAIL_EXPANSION_WRITE).contains(&key),
        "the failure point was reached"
    );
    assert!(!bed.has_artifact(color), "the failed write left no row");

    // an update of another file: the expansion that failed is written then
    std::fs::write(&other, r#"<services><service verb="run" noun="Other"/></services>"#).unwrap();
    update_files(bed.factory(), std::slice::from_ref(&other)).unwrap();
    assert!(bed.has_artifact(color), "the expansion was written again");
    assert!(bed.has_artifact("service:rows.OtherServices.run#Other"));
}

/// An artifact group's members are references from the group to what each names, one whose name is a pattern to each
/// artifact it matches whole; and an artifact an update adds that a pattern matches is a member at once.
#[test]
fn an_artifact_groups_patterns_resolve_to_the_artifacts_they_match() {
    let bed = RowsBed::new("groups");
    bed.write("entity/ThingEntities.xml", ROWS_ENTITIES);
    bed.write("service/rows/ThingServices.xml", ROWS_SERVICES);
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    let facade = bed.factory().entity().unwrap();
    {
        let _lifted = fence::lift();
        for (name, kind, pattern) in [
            ("rows\\.ThingServices\\..*", "AT_SERVICE", "Y"),
            ("rows.Thing", "AT_ENTITY", "N"),
            ("rows.Missing", "AT_ENTITY", "N"),
            // matched whole as Java matches it: no group of its own to close, so it does not compile and matches none
            ("x)|(.*", "AT_SERVICE", "Y"),
        ] {
            let mut member = facade.make_value(rows::ARTIFACT_GROUP_MEMBER).unwrap();
            member.set("artifactGroupId", Value::string("THINGS"));
            member.set("artifactName", Value::string(name));
            member.set("artifactTypeEnumId", Value::string(kind));
            member.set("nameIsPattern", Value::string(pattern));
            member.set(
                "inheritAuthz",
                Value::string(if name == "rows.Thing" { "Y" } else { "N" }),
            );
            member.create(&facade).unwrap();
        }
    }
    build_files(bed.factory(), bed.files(), true).unwrap();
    let group = "artifact-group:THINGS";
    assert!(bed.has_artifact(group));
    let members = || bed.ids(REF, "fromArtifactId", group, "toArtifactId");
    // the pattern's service, the entity by its name; the missing entity and the bad pattern unresolved
    assert_eq!(
        members(),
        ["", "", "entity:rows.Thing", "service:rows.ThingServices.save#Thing"]
    );

    // a service the pattern matches, added by an update: a member of the group at once
    let added = bed.write(
        "service/rows/ThingServices.xml",
        &ROWS_SERVICES.replace("</services>", r#"<service verb="ship" noun="Thing"/></services>"#),
    );
    update_files(bed.factory(), std::slice::from_ref(&added)).unwrap();
    assert_eq!(
        members(),
        [
            "",
            "",
            "entity:rows.Thing",
            "service:rows.ThingServices.save#Thing",
            "service:rows.ThingServices.ship#Thing"
        ]
    );

    // and gone again: no member left naming it
    bed.write("service/rows/ThingServices.xml", ROWS_SERVICES);
    update_files(bed.factory(), std::slice::from_ref(&added)).unwrap();
    assert_eq!(
        members(),
        ["", "", "entity:rows.Thing", "service:rows.ThingServices.save#Thing"]
    );
    // a member that inherits its authorization says so
    let inherited = bed.ids(REF, "operation", "authz-inherit", "toArtifactId");
    assert_eq!(inherited, ["entity:rows.Thing"]);
}

/// An entity two files define, written in one batch: one row, the later file's, as when each file is written on its
/// own; an update of the earlier file then takes it.
#[test]
fn an_id_two_files_of_a_batch_define_is_the_later_files() {
    let bed = RowsBed::new("shared");
    let first = bed.write("entity/AEntities.xml", ROWS_ENTITIES);
    let second = bed.write("entity/BEntities.xml", ROWS_ENTITIES);
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    let files = bed.files();
    let later = files
        .iter()
        .rposition(|file| file.path == first || file.path == second)
        .map(|at| files[at].path.display().to_string())
        .unwrap();
    let earlier = if later == first.display().to_string() {
        &second
    } else {
        &first
    };
    build_files(bed.factory(), files, false).unwrap();
    let entity = "entity:rows.Thing";
    let paths = || bed.ids(ARTIFACT, "devArtifactId", entity, "filePath");
    assert_eq!(paths(), [later]);
    assert_eq!(
        bed.ids(ARTIFACT, "devArtifactId", "field:rows.Thing.name", "filePath")
            .len(),
        1
    );
    update_files(bed.factory(), std::slice::from_ref(earlier)).unwrap();
    assert_eq!(paths(), [earlier.display().to_string()]);
}

/// A build that finds the rows as the last one read them reads no ids again; one after a write, or a file row another
/// server changed, does.
#[test]
fn a_build_reads_the_ids_again_only_after_the_rows_changed() {
    let bed = RowsBed::new("loads");
    let entities = bed.write("entity/ThingEntities.xml", ROWS_ENTITIES);
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    let loads = || state(bed.factory()).loads.load(Ordering::SeqCst);
    build_files(bed.factory(), bed.files(), false).unwrap();
    // the first build wrote rows: the next reads the ids, and the one after it not
    build_files(bed.factory(), bed.files(), false).unwrap();
    let after = loads();
    build_files(bed.factory(), bed.files(), false).unwrap();
    assert_eq!(loads(), after, "nothing changed");
    assert!(bed.has_artifact("entity:rows.Thing"));

    // a file row changed outside this build: read again
    {
        let facade = bed.factory().entity().unwrap();
        let _lifted = fence::lift();
        let mut row = facade
            .find(FILE)
            .unwrap()
            .disable_authz()
            .eq("filePath", Value::string(entities.display().to_string()))
            .one()
            .unwrap()
            .unwrap();
        row.set("fileHash", Value::string("another server's"));
        row.update(&facade).unwrap();
    }
    let report = build_files(bed.factory(), bed.files(), false).unwrap();
    assert_eq!(loads(), after + 1);
    assert_eq!(report.read, 1, "the file read again");
    build_files(bed.factory(), bed.files(), false).unwrap();
    assert_eq!(loads(), after + 2, "the build before wrote its rows");
}

/// A batch with a file whose rows fail (a duplicate key) is written again file by file: the other files' rows are
/// written, the failing file is logged alone and has no rows, and the next build reads it again.
#[test]
fn a_batch_that_fails_is_written_again_file_by_file() {
    let bed = RowsBed::new("retry-files");
    let entity = |name: &str| {
        format!(
            r#"<entities><entity entity-name="{name}" package="rows"><field name="id" type="id" is-pk="true"/></entity></entities>"#
        )
    };
    bed.write("entity/AEntities.xml", &entity("Apple"));
    let bad = bed.write("entity/BEntities.xml", &entity("Banana"));
    bed.write("entity/CEntities.xml", &entity("Cherry"));
    let bad_path = bad.display().to_string();
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    lock(&FAIL_FILE_WRITE).push(bad_path.clone());
    let report = build_files(bed.factory(), bed.files(), false).unwrap();
    lock(&FAIL_FILE_WRITE).retain(|path| *path != bad_path);
    let logged: Vec<String> = lock(&UNWRITTEN)
        .iter()
        .filter(|path| path.starts_with(&bed.dir.display().to_string()))
        .cloned()
        .collect();
    assert_eq!(
        logged,
        std::slice::from_ref(&bad_path),
        "the failing file is logged alone"
    );
    assert_eq!(report.read, 2, "{report:?}");
    assert!(bed.has_artifact("entity:rows.Apple"));
    assert!(bed.has_artifact("entity:rows.Cherry"));
    assert!(
        !bed.has_artifact("entity:rows.Banana"),
        "its batch's rows were rolled back"
    );
    assert!(bed.ids(FILE, "filePath", &bad_path, "filePath").is_empty());

    let report = build_files(bed.factory(), bed.files(), false).unwrap();
    assert_eq!((report.read, report.unchanged), (1, 2), "{report:?}");
    assert!(bed.has_artifact("entity:rows.Banana"));
}

/// Batches of `size` files written on three connections at once (the test pool has no spare ones), for a test of
/// batches written at once; the size and writers as they were when dropped.
struct SmallBatches(usize, Option<usize>);

impl SmallBatches {
    fn of(size: usize) -> Self {
        Self(
            TEST_BATCH_FILES.with(|batch| batch.replace(size)),
            TEST_WRITERS.with(|writers| writers.replace(Some(3))),
        )
    }
}

impl Drop for SmallBatches {
    fn drop(&mut self) {
        TEST_BATCH_FILES.with(|batch| batch.set(self.0));
        TEST_WRITERS.with(|writers| writers.set(self.1));
    }
}

/// The paths logged as not written under `bed`'s directory.
fn unwritten(bed: &RowsBed) -> Vec<String> {
    let dir = bed.dir.display().to_string();
    lock(&UNWRITTEN)
        .iter()
        .filter(|path| path.starts_with(&dir))
        .cloned()
        .collect()
}

/// Entity files, `count` of them, each with an entity of its own.
fn entity_files(bed: &RowsBed, count: usize) {
    for at in 0..count {
        bed.write(
            &format!("entity/F{at:02}Entities.xml"),
            &format!(
                r#"<entities><entity entity-name="F{at:02}" package="rows"><field name="id" type="id" is-pk="true"/></entity></entities>"#
            ),
        );
    }
}

/// An entity two files define, in batches written at once on several connections: one row, the later file's, whichever
/// batch is written first; an update of the earlier file then takes it.
#[test]
fn an_id_two_files_of_batches_written_at_once_define_is_the_later_files() {
    let bed = RowsBed::new("shared-parallel");
    entity_files(&bed, 12);
    let first = bed.write("entity/AEntities.xml", ROWS_ENTITIES);
    let second = bed.write("entity/ZEntities.xml", ROWS_ENTITIES);
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    let _small = SmallBatches::of(1);
    let files = bed.files();
    let later = files
        .iter()
        .rposition(|file| file.path == first || file.path == second)
        .map(|at| files[at].path.display().to_string())
        .unwrap();
    let earlier = if later == first.display().to_string() {
        &second
    } else {
        &first
    };
    let report = build_files(bed.factory(), files, false).unwrap();
    assert_eq!(report.read, 14, "{report:?}");
    for at in 0..12 {
        assert!(bed.has_artifact(&format!("entity:rows.F{at:02}")), "F{at:02}");
    }
    let paths = || bed.ids(ARTIFACT, "devArtifactId", "entity:rows.Thing", "filePath");
    assert_eq!(paths(), [later]);
    assert_eq!(
        bed.ids(ARTIFACT, "devArtifactId", "field:rows.Thing.name", "filePath")
            .len(),
        1
    );
    update_files(bed.factory(), std::slice::from_ref(earlier)).unwrap();
    assert_eq!(paths(), [earlier.display().to_string()]);
}

/// A failing file among batches written at once: its batch is written again file by file, the file is logged alone and
/// has no rows, and every other batch's files are written.
#[test]
fn a_file_that_fails_among_batches_written_at_once_fails_alone() {
    let bed = RowsBed::new("retry-parallel");
    entity_files(&bed, 9);
    let bad_path = bed.dir.join("rows/entity/F04Entities.xml").display().to_string();
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    let _small = SmallBatches::of(2);
    lock(&FAIL_FILE_WRITE).push(bad_path.clone());
    let report = build_files(bed.factory(), bed.files(), false).unwrap();
    lock(&FAIL_FILE_WRITE).retain(|path| *path != bad_path);
    let logged: Vec<String> = lock(&UNWRITTEN)
        .iter()
        .filter(|path| path.starts_with(&bed.dir.display().to_string()))
        .cloned()
        .collect();
    assert_eq!(
        logged,
        std::slice::from_ref(&bad_path),
        "the failing file is logged alone"
    );
    assert_eq!(report.read, 8, "{report:?}");
    for at in (0..9).filter(|at| *at != 4) {
        assert!(bed.has_artifact(&format!("entity:rows.F{at:02}")), "F{at:02}");
    }
    assert!(!bed.has_artifact("entity:rows.F04"));
    let report = build_files(bed.factory(), bed.files(), false).unwrap();
    assert_eq!((report.read, report.unchanged), (1, 8), "{report:?}");
    assert!(bed.has_artifact("entity:rows.F04"));
}

/// An entity two files define whose later file (its row's owner) fails: the earlier file, which passed the id over,
/// writes its row once the batches are in, so the table has the definition the resolver knows.
#[test]
fn an_id_whose_owner_fails_is_written_from_the_other_file() {
    let bed = RowsBed::new("shared-owner-fails");
    entity_files(&bed, 6);
    let first = bed.write("entity/AEntities.xml", ROWS_ENTITIES);
    let second = bed.write("entity/ZEntities.xml", ROWS_ENTITIES);
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    let _small = SmallBatches::of(1);
    let files = bed.files();
    let later = files
        .iter()
        .rposition(|file| file.path == first || file.path == second)
        .map(|at| files[at].path.display().to_string())
        .unwrap();
    let earlier = [first, second]
        .iter()
        .map(|path| path.display().to_string())
        .find(|path| *path != later)
        .unwrap();
    lock(&FAIL_FILE_WRITE).push(later.clone());
    let report = build_files(bed.factory(), files, false).unwrap();
    lock(&FAIL_FILE_WRITE).retain(|path| *path != later);
    assert_eq!(
        unwritten(&bed),
        std::slice::from_ref(&later),
        "the owner is logged alone"
    );
    assert_eq!(report.read, 7, "{report:?}");
    for id in ["entity:rows.Thing", "field:rows.Thing.thingId", "field:rows.Thing.name"] {
        assert_eq!(
            bed.ids(ARTIFACT, "devArtifactId", id, "filePath"),
            std::slice::from_ref(&earlier),
            "{id}"
        );
    }
}

/// An entity moved from a file to another, both updated in batches written at once, the new file's batch first: its
/// row is the new file's, and no file fails on the old row.
#[test]
fn an_id_moved_to_another_file_is_written_after_its_old_file() {
    let bed = RowsBed::new("moved-parallel");
    entity_files(&bed, 6);
    let entity = |name: &str| {
        format!(
            r#"<entities><entity entity-name="{name}" package="rows"><field name="id" type="id" is-pk="true"/></entity></entities>"#
        )
    };
    let a = bed.write("entity/AEntities.xml", &entity("Apple"));
    let z = bed.write("entity/ZEntities.xml", ROWS_ENTITIES);
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    let _small = SmallBatches::of(1);
    build_files(bed.factory(), bed.files(), false).unwrap();
    let paths = || bed.ids(ARTIFACT, "devArtifactId", "entity:rows.Thing", "filePath");
    assert_eq!(paths(), [z.display().to_string()]);

    bed.write("entity/AEntities.xml", ROWS_ENTITIES);
    bed.write("entity/ZEntities.xml", &entity("Zebra"));
    let report = update_files(bed.factory(), &[a.clone(), z]).unwrap();
    assert_eq!(report.read, 2, "{report:?}");
    assert!(unwritten(&bed).is_empty(), "{:?}", unwritten(&bed));
    assert_eq!(paths(), [a.display().to_string()]);
    assert!(bed.has_artifact("entity:rows.Zebra"));
    assert!(!bed.has_artifact("entity:rows.Apple"));
}

const HEMP_STORY: &str = r#"<process-story title="F">
    <activity id="a1aa" actors="Packer"><action>packs</action></activity>
    <activity id="a3cc" was="story/Old#a9zz"><action>moved here</action></activity>
    <activity id="a4dd" removed="true"/>
</process-story>"#;

const HEMP_OUTLINE: &str = r#"<screen-outline title="Pack">
    <link type="implements" artifact="screen:component://rows/screen/Rows/Pack.xml"/>
    <section id="s1aa"><element id="e1aa">
        <link type="designs" ref="story/F#a1aa"/>
        <link type="designs" ref="story/G#a2bb"/>
        <link type="designs" ref="story/Old#a9zz" pin="1a2b3c4d"/>
        <link type="designs" ref="story/F#a4dd"/>
        <link type="designs" ref="story/Gone#a5ee"/>
    </element></section>
</screen-outline>"#;

/// HEMP links resolve exactly through the rows (plans/archive/Dev-HEMP.md §3.5): to the item of the reference, to a
/// tombstone (removed), through an alias; and a link waiting for an item, an alias or an artifact resolves when its
/// file is added, with no rebuild.
#[test]
fn hemp_links_resolve_through_the_rows_and_a_waiting_link_when_its_target_is_added() {
    let bed = RowsBed::new("hemp");
    bed.write("hemp/story/F.xml", HEMP_STORY);
    bed.write("hemp/outline/Pack.xml", HEMP_OUTLINE);
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    build_files(bed.factory(), bed.files(), false).unwrap();
    let element = "outline-element:rows:outline/Pack#e1aa";
    let targets = |from: &str| bed.ids(REF, "fromArtifactId", from, "toArtifactId");
    assert_eq!(
        targets(element),
        [
            "",
            "",
            "activity:rows:story/F#a1aa",
            // an alias: the item that was at story/Old#a9zz
            "activity:rows:story/F#a3cc",
            // a tombstone: the link resolves to the item marked removed
            "activity:rows:story/F#a4dd",
        ]
    );
    assert_eq!(targets("outline:rows:outline/Pack"), [""]);
    assert_eq!(
        bed.ids(ARTIFACT, "devArtifactId", "activity:rows:story/F#a4dd", "marks"),
        ["removed"]
    );
    assert_eq!(
        bed.ids(ARTIFACT, "devArtifactId", "activity:rows:story/F#a3cc", "marks"),
        [format!(
            "was rows:story/Old#a9zz; says {}",
            crate::hemp::pin::Said::new("", "", "moved here").pin()
        )]
    );
    // each link's pin as written is on its row
    assert_eq!(
        bed.ids(REF, "fromArtifactId", element, "pin")
            .into_iter()
            .filter(|pin| !pin.is_empty())
            .collect::<Vec<_>>(),
        ["1a2b3c4d"]
    );
    // the actor's file is not there: the link waits
    assert_eq!(targets("activity:rows:story/F#a1aa"), [""]);

    // the story and the screen the outline names, and the actors, added: their links resolve with no rebuild
    let story = bed.write(
        "hemp/story/G.xml",
        r#"<process-story title="G"><activity id="a2bb"><action>waits</action></activity>
            <activity id="a6ff" was="story/Gone#a5ee"><action>moved</action></activity></process-story>"#,
    );
    let screen = bed.write("screen/Rows/Pack.xml", "<screen/>");
    let actors = bed.write("hemp/actors.xml", r#"<actors><actor name="Packer"/></actors>"#);
    update_files(bed.factory(), &[story, screen, actors]).unwrap();
    assert_eq!(
        targets(element),
        [
            "activity:rows:story/F#a1aa",
            "activity:rows:story/F#a3cc",
            "activity:rows:story/F#a4dd",
            "activity:rows:story/G#a2bb",
            // a link waiting for a reference an item added was at before
            "activity:rows:story/G#a6ff",
        ]
    );
    assert_eq!(
        targets("outline:rows:outline/Pack"),
        ["screen:component://rows/screen/Rows/Pack.xml"]
    );
    assert_eq!(targets("activity:rows:story/F#a1aa"), ["actor:rows:actors#Packer"]);
    assert_eq!(
        bed.ids(FILE, "location", "component://rows/hemp/story/G.xml", "fileKind"),
        ["hemp"]
    );
}

/// A file with a duplicate HEMP id is refused (plans/archive/Dev-HEMP.md §3.2): it has no rows, its file row says why,
/// and the other files are read.
#[test]
fn a_hemp_file_with_a_duplicate_id_has_no_rows_and_the_others_are_read() {
    let bed = RowsBed::new("hemp-duplicate");
    let bad = bed.write(
        "hemp/story/Bad.xml",
        r#"<process-story title="Bad"><activity id="a1aa"/><activity id="a1aa"/></process-story>"#,
    );
    let board = bed.write("hemp/board/Bad.excalidraw", "{");
    let wrong = bed.write("hemp/story/Wrong.xml", "<actors/>");
    bed.write("hemp/story/F.xml", HEMP_STORY);
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    build_files(bed.factory(), bed.files(), false).unwrap();
    assert!(bed.has_artifact("story:rows:story/F"));
    assert!(!bed.has_artifact("story:rows:story/Bad"));
    let problem = |path: &PathBuf| bed.ids(FILE, "filePath", &path.display().to_string(), "problem");
    let problems = problem(&bad);
    assert!(problems.len() == 1 && problems[0].contains("a1aa"), "{problems:?}");
    // a board that does not read and a file of the wrong root are refused the same way
    let problems = problem(&board);
    assert!(
        problems.len() == 1 && problems[0].contains("board does not read"),
        "{problems:?}"
    );
    assert!(!bed.has_artifact("board:rows:board/Bad"));
    let problems = problem(&wrong);
    assert!(
        problems.len() == 1 && problems[0].contains("is actors, not process-story"),
        "{problems:?}"
    );
    assert!(!bed.has_artifact("actors:rows:actors"));
}

/// A HEMP link to a file of the component (`file=`) follows the file's tags in the rows: resolved to none while the file
/// has no tag, to its `file:` artifact once it has one, to none again when the tag goes, and unresolved when the file
/// goes.
#[test]
fn a_hemp_file_link_follows_the_files_tags() {
    let bed = RowsBed::new("hemp-file");
    bed.write(
        "hemp/outline/Pack.xml",
        r#"<screen-outline title="Pack"><link type="code" file="src/pack.rs"/></screen-outline>"#,
    );
    let code = bed.write("src/pack.rs", "pub fn pack() {}\n");
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    build_files(bed.factory(), bed.files(), false).unwrap();
    let from = "outline:rows:outline/Pack";
    let link = || {
        (
            bed.ids(REF, "fromArtifactId", from, "toArtifactId"),
            bed.ids(REF, "fromArtifactId", from, "resolved"),
        )
    };
    assert_eq!(
        link(),
        (vec![String::new()], vec!["Y".to_string()]),
        "there, with no tag"
    );

    std::fs::write(&code, "// hemp: rows:outline/Pack\npub fn pack() {}\n").unwrap();
    update_files(bed.factory(), std::slice::from_ref(&code)).unwrap();
    assert_eq!(
        link(),
        (
            vec!["file:component://rows/src/pack.rs".to_string()],
            vec!["Y".to_string()]
        ),
        "the file's artifact once it has a tag"
    );
    assert_eq!(
        bed.ids(
            REF,
            "fromArtifactId",
            "file:component://rows/src/pack.rs",
            "toArtifactId"
        ),
        [from]
    );

    std::fs::write(&code, "pub fn pack() {}\n").unwrap();
    update_files(bed.factory(), std::slice::from_ref(&code)).unwrap();
    assert_eq!(
        link(),
        (vec![String::new()], vec!["Y".to_string()]),
        "the tag gone, the file there"
    );

    std::fs::remove_file(&code).unwrap();
    update_files(bed.factory(), std::slice::from_ref(&code)).unwrap();
    assert_eq!(link(), (vec![String::new()], vec!["N".to_string()]), "the file gone");
}

/// A change that removes or renames what a HEMP link names says so (plans/archive/Dev-HEMP.md §3.5, H32): the update
/// answers the links elsewhere it left with no target, with the file whose change did it and where the target may have
/// moved (an artifact of its kind and short name the change added), for the save or pull to take once. A link that
/// still resolves, through the alias of an item moved, is not broken.
#[test]
fn removing_an_artifact_a_hemp_link_names_reports_the_link() {
    let bed = RowsBed::new("hemp-broken");
    let outline = bed.write(
        "hemp/outline/Pack.xml",
        r#"<screen-outline title="Pack">
    <section id="s1aa"><element id="e1aa">
        <link type="implements" artifact="form:component://rows/screen/Pack.xml#PackForm"/>
        <link type="designs" ref="story/F#a1aa"/>
    </element></section>
</screen-outline>"#,
    );
    let screen = bed.write(
        "screen/Pack.xml",
        "<screen><widgets>\n<!-- hemp: rows:outline/Pack#e1aa -->\n<form-single name=\"PackForm\"/></widgets></screen>",
    );
    let story = bed.write(
        "hemp/story/F.xml",
        r#"<process-story title="F"><activity id="a1aa"><action>packs</action></activity></process-story>"#,
    );
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    build_files(bed.factory(), bed.files(), false).unwrap();
    assert_eq!(
        bed.ids(
            REF,
            "fromArtifactId",
            "outline-element:rows:outline/Pack#e1aa",
            "resolved"
        ),
        ["Y", "Y"]
    );

    // the form goes to another screen, the activity to another story with its alias
    std::fs::write(&screen, "<screen/>").unwrap();
    let ship = bed.write(
        "screen/Ship.xml",
        "<screen><widgets><form-single name=\"PackForm\"/></widgets></screen>",
    );
    std::fs::remove_file(&story).unwrap();
    let other = bed.write(
        "hemp/story/G.xml",
        r#"<process-story title="G"><activity id="a1aa" was="story/F#a1aa"><action>packs</action></activity></process-story>"#,
    );
    let report = update_files(bed.factory(), &[screen.clone(), ship, story.clone(), other]).unwrap();
    assert_eq!(report.broken.len(), 1, "{:?}", report.broken);
    let broken = &report.broken[0];
    assert_eq!(broken.path, outline.display().to_string());
    assert_eq!((broken.line, broken.ref_type.as_str()), (3, "hemp-implements"));
    assert_eq!(broken.target, "form:component://rows/screen/Pack.xml#PackForm");
    assert_eq!(broken.cause, screen.display().to_string());
    assert_eq!(broken.moved_to, ["form:component://rows/screen/Ship.xml#PackForm"]);
    // taken once, by the file whose change broke it
    assert!(take_broken_links(bed.factory(), std::slice::from_ref(&story)).is_empty());
    assert_eq!(
        take_broken_links(bed.factory(), std::slice::from_ref(&screen)),
        report.broken
    );
    assert!(take_broken_links(bed.factory(), std::slice::from_ref(&screen)).is_empty());
}

/// An item made a tombstone breaks the HEMP links elsewhere that name it (H32), though they still resolve (to the item
/// removed); what an update broke stays for its save to take through a later update of the same file that breaks
/// nothing new.
#[test]
fn a_tombstone_breaks_the_links_to_it_and_a_later_update_keeps_them_pending() {
    let bed = RowsBed::new("hemp-tombstone");
    let outline = bed.write(
        "hemp/outline/Pack.xml",
        r#"<screen-outline title="Pack">
    <section id="s1aa"><element id="e1aa">
        <link type="designs" ref="story/F#a1aa"/>
    </element></section>
</screen-outline>"#,
    );
    let story = bed.write(
        "hemp/story/F.xml",
        r#"<process-story title="F"><activity id="a1aa"><action>packs</action></activity></process-story>"#,
    );
    let _enter = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    build_files(bed.factory(), bed.files(), false).unwrap();

    std::fs::write(
        &story,
        r#"<process-story title="F"><activity id="a1aa" removed="true"/></process-story>"#,
    )
    .unwrap();
    let report = update_files(bed.factory(), std::slice::from_ref(&story)).unwrap();
    assert_eq!(report.broken.len(), 1, "{:?}", report.broken);
    let broken = &report.broken[0];
    assert_eq!(
        (
            broken.path.as_str(),
            broken.line,
            broken.target.as_str(),
            broken.cause.as_str()
        ),
        (
            outline.display().to_string().as_str(),
            3,
            "activity:rows:story/F#a1aa",
            story.display().to_string().as_str()
        )
    );
    // the same file again, breaking nothing new (its tombstone was one already): the link waits for its save
    std::fs::write(
        &story,
        r#"<process-story title="F"><activity id="a1aa" removed="true"/><activity id="a2bb"><action>labels</action></activity></process-story>"#,
    )
    .unwrap();
    assert!(update_files(bed.factory(), std::slice::from_ref(&story))
        .unwrap()
        .broken
        .is_empty());
    assert_eq!(
        take_broken_links(bed.factory(), std::slice::from_ref(&story)),
        report.broken
    );
}
