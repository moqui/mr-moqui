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

//! When a mirror is due, the order and pace of a pass, and what a pause, a full disk and a request do, over `file://`
//! mirrors of one local repository with a clock the test keeps.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use moqui_lib::object::{to_plain_string, Value};

use super::{in_order, minutes_to_next, Candidate, Pace, Set, GB};
use crate::server::tests::{create, fixture_with, Fixture};
use moqui_core::entity::EntityValue;

const MINUTE: i64 = 60_000;

#[test]
fn a_failed_fetch_is_tried_again_sooner_than_the_interval_and_later_each_time() {
    assert_eq!(minutes_to_next(Some(1440), 0), Some(1440));
    assert_eq!(minutes_to_next(None, 0), None);
    assert_eq!(minutes_to_next(Some(0), 0), None);
    let waits: Vec<_> = (1..=9)
        .map(|fails| minutes_to_next(Some(1440), fails).unwrap())
        .collect();
    assert_eq!(waits, [15, 30, 60, 120, 240, 480, 960, 1440, 1440]);
    // never later than the interval, and within a day with none
    assert_eq!(minutes_to_next(Some(10), 1), Some(10));
    assert_eq!(minutes_to_next(None, 500), Some(1440));
}

fn candidate(id: &str, set: Option<&str>, interval: Option<i64>, last_fetch: Option<i64>) -> Candidate {
    Candidate {
        id: id.to_string(),
        set: set.map(str::to_string),
        interval,
        last_fetch,
        fails: 0,
    }
}

#[test]
fn a_mirror_with_no_interval_is_fetched_by_its_set_once() {
    let now = 1_000 * MINUTE;
    // a person's mirror with no interval is fetched when they ask only
    assert!(!candidate("own", None, None, None).is_due(now, None));
    assert!(candidate("own", None, Some(60), None).is_due(now, None));
    assert!(candidate("set", Some("S"), None, None).is_due(now, None));
    assert!(!candidate("set", Some("S"), None, Some(now - 999 * MINUTE)).is_due(now, None));
    // its interval, to the minute
    assert!(!candidate("own", None, Some(60), Some(now - 59 * MINUTE)).is_due(now, None));
    assert!(candidate("own", None, Some(60), Some(now - 60 * MINUTE)).is_due(now, None));
    // asked for after its last fetch
    let fetched = candidate("set", Some("S"), None, Some(now - 5 * MINUTE));
    assert!(fetched.is_due(now, Some(now - MINUTE)));
    assert!(!fetched.is_due(now, Some(now - 6 * MINUTE)));
    // after a failure a set's is tried again; one a person fetches themself is not
    let failed = |set| Candidate {
        fails: 1,
        ..candidate("one", set, None, Some(now - 20 * MINUTE))
    };
    assert!(failed(Some("S")).is_due(now, None));
    assert!(!failed(None).is_due(now, None));
}

#[test]
fn a_pass_takes_the_mirrors_people_made_first_and_the_sets_in_turns() {
    let due = vec![
        candidate("a3", Some("A"), None, Some(30)),
        candidate("a2", Some("A"), None, Some(20)),
        candidate("a1", Some("A"), None, None),
        candidate("b1", Some("B"), None, Some(5)),
        candidate("own2", None, Some(60), Some(9)),
        candidate("own1", None, Some(60), None),
    ];
    let order: Vec<String> = in_order(due).into_iter().map(|one| one.id).collect();
    assert_eq!(order, ["own1", "own2", "a1", "b1", "a2", "a3"]);
}

#[test]
fn a_set_is_held_below_the_disk_it_keeps_free() {
    let set = Set {
        wait: Duration::ZERO,
        paused: false,
        min_free: 20 * GB,
        directory: None,
        requested: None,
        held: None,
    };
    assert_eq!(set.hold(Some(20 * GB)), None);
    // a disk that does not say holds nothing
    assert_eq!(set.hold(None), None);
    let why = set.hold(Some(19 * GB + GB / 2)).unwrap();
    assert!(why.contains("19.5 GB free") && why.contains("keeps 20 GB"), "{why}");
}

/// A fixture with one source, and the mirrors and sets of it a test names.
struct Mirrors {
    fixture: Fixture,
    source: PathBuf,
}

impl Mirrors {
    fn new(name: &str) -> Self {
        let fixture = fixture_with(
            name,
            PathBuf::from("."),
            r#"<git-server webhook-private-network="true"/>"#,
        );
        let source = fixture.dir.join("source.git");
        let mirrors = Self { fixture, source };
        mirrors.within(|| {
            create(
                &mirrors.fixture.entity,
                crate::GIT_REPOSITORY,
                &[
                    ("repositoryId", "source"),
                    ("repositoryKind", "local"),
                    ("localPath", &mirrors.source.to_string_lossy()),
                ],
            );
            let resources = mirrors.fixture.context.factory().resource();
            resources.write_bytes("git://source/doc.md", b"v1\n").unwrap();
        });
        mirrors
    }

    fn within<T>(&self, run: impl FnOnce() -> T) -> T {
        let _entered = self.fixture.context.enter();
        let _authz = self.fixture.context.disable_authz();
        run()
    }

    fn mirror(&self, id: &str, more: &[(&str, &str)], source: &Path) {
        let (path, url) = (
            self.fixture.dir.join(format!("{id}.git")),
            format!("file://{}", source.display()),
        );
        let path = path.to_string_lossy();
        let mut fields = vec![
            ("repositoryId", id),
            ("repositoryKind", "remote"),
            ("localPath", &path),
            ("remoteUrl", &url),
            // as the entity rule keeps it of an administrator's write
            ("trustedRemoteUrl", &url),
        ];
        fields.extend(more);
        self.within(|| create(&self.fixture.entity, crate::GIT_REPOSITORY, &fields));
    }

    fn set(&self, id: &str, wait: i64) {
        self.within(|| {
            let mut row = EntityValue::make(&self.fixture.entity, crate::GIT_MIRROR_SET).unwrap();
            row.set("mirrorSetId", Value::string(id));
            row.set("componentName", Value::string("test"));
            row.set("setName", Value::string(id));
            row.set("waitSeconds", Value::I64(wait));
            row.create(&self.fixture.entity).unwrap();
        });
    }

    fn change_set(&self, id: &str, field: &str, value: Value) {
        self.within(|| {
            let mut row = self.row(crate::GIT_MIRROR_SET, "mirrorSetId", id);
            row.set(field, value);
            row.update(&self.fixture.entity).unwrap();
        });
    }

    fn row(&self, entity: &str, key: &str, id: &str) -> EntityValue {
        self.fixture
            .entity
            .find(entity)
            .unwrap()
            .eq(key, Value::string(id))
            .one()
            .unwrap()
            .unwrap()
    }

    fn text(&self, entity: &str, key: &str, id: &str, field: &str) -> String {
        self.within(|| {
            self.row(entity, key, id)
                .get(field)
                .map(to_plain_string)
                .unwrap_or_default()
        })
    }

    /// A pass that starts fetches for `time`: what it fetched, what failed, and the seconds it waited each time, `wait`
    /// saying whether the server goes on.
    fn pass(&self, time: Option<Duration>, goes_on: bool) -> (Vec<String>, Vec<String>, Vec<u64>) {
        let waits = RefCell::new(Vec::new());
        let mut wait = |time: Duration| {
            // what the fetch before took is off it
            waits.borrow_mut().push(time.as_secs_f64().ceil() as u64);
            goes_on
        };
        let (fetched, failed) = self.within(|| {
            let provider = crate::provider(self.fixture.context.factory()).unwrap();
            provider
                .fetch_due_at(&mut Pace {
                    until: time.map(|time| Instant::now() + time),
                    wait: &mut wait,
                })
                .unwrap()
        });
        (fetched, failed, waits.into_inner())
    }
}

#[test]
fn a_pass_waits_between_the_fetches_of_sets_and_leaves_the_rest_to_the_next() {
    let mirrors = Mirrors::new("fetch-due");
    mirrors.set("A", 600);
    mirrors.set("B", 300);
    let source = mirrors.source.clone();
    mirrors.mirror("own", &[("fetchIntervalMinutes", "60")], &source);
    for id in ["a1", "a2", "a3"] {
        mirrors.mirror(id, &[("mirrorSetId", "A")], &source);
    }
    mirrors.mirror("b1", &[("mirrorSetId", "B")], &source);
    // archived: left out of its set
    mirrors.mirror(
        "a0",
        &[("mirrorSetId", "A"), ("archivedDate", "2026-12-25 10:00:00")],
        &source,
    );
    let none = || (Vec::new(), Vec::new(), Vec::new());

    // no time left: nothing starts
    assert_eq!(mirrors.pass(Some(Duration::ZERO), true), none());
    // a minute: a person's own and the first of a set, whose next would start after it
    let (fetched, failed, waits) = mirrors.pass(Some(Duration::from_secs(60)), true);
    assert_eq!(
        (fetched, failed, waits),
        (vec!["own".into(), "a1".into()], vec![], vec![])
    );
    // a set's fetch raises no gitECA events: strangers' commits are no work of the users here
    let update = |id: &str| mirrors.text("moqui.resource.GitUpdate", "repositoryId", id, "ecaStatus");
    assert_eq!(update("a1"), "none");
    assert_ne!(update("own"), "none");
    // the server stops while it waits
    assert_eq!(mirrors.pass(None, false), (vec![], vec![], vec![600]));
    // the rest, in turns, each its own set's wait after the one before
    let (fetched, failed, waits) = mirrors.pass(None, true);
    assert_eq!(fetched, ["a2", "b1", "a3"]);
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(waits, [600, 300, 600]);
    // each once, as the sets have no interval
    assert_eq!(mirrors.pass(None, true), none());
}

#[test]
fn a_set_is_paused_held_by_a_full_disk_asked_for_again_and_tried_again_after_a_failure() {
    let mirrors = Mirrors::new("fetch-hold");
    mirrors.set("A", 0);
    mirrors.set("B", 0);
    let source = mirrors.source.clone();
    mirrors.mirror("a1", &[("mirrorSetId", "A")], &source);
    mirrors.mirror("a2", &[("mirrorSetId", "A")], &mirrors.fixture.dir.join("gone"));
    mirrors.mirror("b1", &[("mirrorSetId", "B")], &source);
    let held = || mirrors.text(crate::GIT_MIRROR_SET, "mirrorSetId", "A", "heldReason");

    mirrors.change_set("A", "minFreeGb", Value::I64(1_000_000_000));
    mirrors.change_set("B", "paused", Value::string("Y"));
    let (fetched, failed, _) = mirrors.pass(None, true);
    assert_eq!((fetched, failed), (vec![], vec![]));
    assert!(held().contains("keeps 1000000000 GB"), "{}", held());

    // room again: the reason goes, a repository that fails is no other's failure
    mirrors.change_set("A", "minFreeGb", Value::Null);
    let (fetched, failed, _) = mirrors.pass(None, true);
    assert_eq!((fetched, failed), (vec!["a1".to_string()], vec!["a2".to_string()]));
    assert_eq!(held(), "");
    let fails = || mirrors.text(crate::GIT_REPOSITORY_STATE, "repositoryId", "a2", "fetchFailCount");
    assert_eq!(fails(), "1");

    // not again at once, until someone asks for all of the set
    let (fetched, failed, _) = mirrors.pass(None, true);
    assert_eq!((fetched, failed), (vec![], vec![]));
    std::thread::sleep(Duration::from_millis(5));
    mirrors.change_set("A", "fetchRequestedDate", moqui_core::user::now_effective_value());
    std::thread::sleep(Duration::from_millis(5));
    let (fetched, failed, _) = mirrors.pass(None, true);
    assert_eq!((fetched, failed), (vec!["a1".to_string()], vec!["a2".to_string()]));
    assert_eq!(fails(), "2");
    let (fetched, failed, _) = mirrors.pass(None, true);
    assert_eq!((fetched, failed), (vec![], vec![]));
}
