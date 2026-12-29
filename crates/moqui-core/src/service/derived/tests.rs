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

//! The store of derived pictures, on pictures made here.

use std::fs::{File, FileTimes};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageEncoder, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};

use super::pictures::{obtain, Found};
use super::store::{Entry, Store};
use super::turns::{Busy, Turns, Who, MOST_WAITING};
use super::{name, Asked, Why, SIZES};
use crate::context::{Error, ErrorKind, ExecutionContext, ExecutionContextFactory};
use crate::service::images::{self, scaled};

/// A folder of its own for a test, taken away after.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-derived-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn store(&self) -> Store {
        self.store_of(256 << 20)
    }

    fn store_of(&self, max_bytes: u64) -> Store {
        let folder = self.0.join("store");
        let location = format!("file:{}", folder.display());
        Store::at(folder, location, b"a secret", max_bytes)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Asked {
        std::fs::write(self.0.join(name), bytes).unwrap();
        self.asked(name)
    }

    fn asked(&self, name: &str) -> Asked {
        Asked {
            location: format!("file:{}", self.0.join(name).display()),
            until: Instant::now() + Duration::from_secs(60),
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Red at the left and blue at the right, `shade` apart from another.
fn photo(width: u32, height: u32, shade: u8) -> RgbImage {
    RgbImage::from_fn(width, height, |x, _| match x < width / 2 {
        true => Rgb([200, shade, 0]),
        false => Rgb([0, shade, 200]),
    })
}

/// A jpeg that is to be turned clockwise and says where it was made.
fn turned_jpeg(image: &RgbImage) -> Vec<u8> {
    let mut exif = b"MM\0*\0\0\0\x08\0\x02".to_vec();
    exif.extend_from_slice(b"\x01\x0f\0\x02\0\0\0\x0c\0\0\0\x26");
    exif.extend_from_slice(b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0");
    exif.extend_from_slice(b"\0\0\0\0Garden Lane\0");
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, 90);
    encoder.set_exif_metadata(exif).unwrap();
    image.write_with_encoder(encoder).unwrap();
    out
}

fn png(image: DynamicImage) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn small(shade: u8) -> Vec<u8> {
    png(photo(40, 30, shade).into())
}

fn context() -> ExecutionContext {
    ExecutionContextFactory::test_context()
}

fn one(ctx: &ExecutionContext, turns: &Turns, store: &Store, asked: &Asked, side: u32) -> Result<Found, Why> {
    obtain(
        turns,
        store,
        ctx.factory().resource(),
        asked,
        Who::Person,
        &[side],
        &[side],
    )
}

fn bytes_at(location: &str) -> Vec<u8> {
    std::fs::read(location.strip_prefix("file:").unwrap()).unwrap()
}

#[test]
fn a_photo_is_made_upright_in_each_size_with_nothing_said_of_it() {
    let photo = turned_jpeg(&photo(1200, 900, 40));
    assert!(photo.windows(11).any(|part| part == b"Garden Lane"));
    let made = [
        scaled::scaled(&photo, &SIZES).unwrap(),
        crate::apart::tests::apart(|| scaled::scaled(&photo, &SIZES).unwrap()),
    ];
    for made in made {
        assert_eq!((made.source, made.suffix), ((900, 1200), "jpg"));
        // red is at the top once it is turned
        assert_eq!(made.placeholder, "3x4-c20c20c20a21a21a2112a12a12a02c02c02c");
        let sizes: Vec<_> = made
            .pictures
            .iter()
            .map(|(side, bytes)| {
                assert!(!bytes.windows(4).any(|part| part == b"Exif" || part == b"Gard"));
                let image = image::load_from_memory(bytes).unwrap().into_rgb8();
                let (top, below) = (image.get_pixel(20, 20), image.get_pixel(20, image.height() - 20));
                assert!(top[0] > 180 && top[2] < 30 && below[0] < 30 && below[2] > 180);
                (*side, image.width(), image.height())
            })
            .collect();
        // never larger than the photo
        assert_eq!(sizes, [(2048, 900, 1200), (960, 720, 960), (320, 240, 320)]);
    }
}

#[test]
fn what_is_transparent_stays_so_and_an_alpha_channel_that_says_nothing_goes() {
    // what cannot be seen is black, and does not darken the edge
    let round = RgbaImage::from_fn(700, 700, |x, _| match x < 350 {
        true => Rgba([250, 0, 0, 255]),
        false => Rgba([0, 0, 0, 0]),
    });
    let made = scaled::scaled(&png(round.into()), &[320]).unwrap();
    assert_eq!((made.suffix, scaled::content_type(made.suffix)), ("webp", "image/webp"));
    let image = image::load_from_memory(&made.pictures[0].1).unwrap().into_rgba8();
    assert_eq!((image.get_pixel(5, 5)[3], image.get_pixel(315, 5)[3]), (255, 0));
    assert!(image.pixels().all(|pixel| pixel[3] == 0 || pixel[0] > 240));

    let opaque = RgbaImage::from_pixel(700, 500, Rgba([0, 90, 0, 255]));
    assert_eq!(scaled::scaled(&png(opaque.into()), &[320]).unwrap().suffix, "jpg");
}

#[test]
fn a_picture_is_made_once_and_stays_with_its_content() {
    let scratch = Scratch::new("once");
    let (ctx, turns, store) = (context(), Turns::new(), scratch.store());
    let _entered = ctx.enter();
    let first = scratch.write("a.png", &small(10));
    let made = one(&ctx, &turns, &store, &first, 320).unwrap();
    assert!(made.made);
    let kept = one(&ctx, &turns, &store, &first, 320).unwrap();
    assert_eq!((kept.made, &kept.locations), (false, &made.locations));
    // the larger sizes of a small picture are the same file
    let larger = one(&ctx, &turns, &store, &first, 2048).unwrap();
    assert_eq!((larger.made, &larger.locations), (false, &made.locations));
    // moved, and again in another place
    std::fs::rename(scratch.0.join("a.png"), scratch.0.join("b.png")).unwrap();
    let equal = scratch.write("c.png", &small(10));
    for asked in [&scratch.asked("b.png"), &equal] {
        let found = one(&ctx, &turns, &store, asked, 320).unwrap();
        assert_eq!((found.made, &found.locations), (false, &made.locations));
    }
    // a file that was written over has its own
    let changed = scratch.write("b.png", &small(200));
    let changed = one(&ctx, &turns, &store, &changed, 320).unwrap();
    assert!(changed.made);
    assert_ne!(bytes_at(&changed.locations[0]), bytes_at(&made.locations[0]));
}

/// The storage names both by their size and time, which are the same.
#[test]
fn two_files_of_a_disk_with_one_size_and_time_have_each_its_own_picture() {
    let scratch = Scratch::new("disk");
    let ctx = context();
    let root = scratch.0.display();
    ctx.factory().replace_conf(format!(
        r#"<moqui-conf><resource-facade><disk-root name="box" path="{root}"/></resource-facade></moqui-conf>"#
    ));
    crate::resource::disk::install(ctx.factory()).unwrap();
    let (turns, store) = (Turns::new(), scratch.store());
    let _entered = ctx.enter();
    let at = SystemTime::now() - Duration::from_secs(3600);
    let put = |name: &str, shade: u8| {
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::from(photo(40, 30, shade))
            .write_to(&mut bytes, ImageFormat::Bmp)
            .unwrap();
        std::fs::write(scratch.0.join(name), bytes.into_inner()).unwrap();
        age(&scratch.0.join(name), at);
    };
    let asked = |name: &str| Asked {
        location: format!("disk://box/{name}"),
        ..scratch.asked(name)
    };
    put("bob.bmp", 10);
    put("carol.bmp", 200);
    let tag = |name: &str| {
        ctx.factory()
            .resource()
            .content_address(&asked(name).location)
            .unwrap()
            .unwrap()
            .tag
    };
    assert_eq!(tag("bob.bmp"), tag("carol.bmp"));
    let bob = one(&ctx, &turns, &store, &asked("bob.bmp"), 320).unwrap();
    let carol = one(&ctx, &turns, &store, &asked("carol.bmp"), 320).unwrap();
    assert!(bob.made && carol.made);
    assert_ne!(bytes_at(&bob.locations[0]), bytes_at(&carol.locations[0]));
    // one in the place of the other
    std::fs::rename(scratch.0.join("carol.bmp"), scratch.0.join("moved.bmp")).unwrap();
    let moved = one(&ctx, &turns, &store, &asked("moved.bmp"), 320).unwrap();
    assert_eq!((moved.made, &moved.locations), (false, &carol.locations));
}

#[test]
fn a_storage_that_is_away_is_told_without_its_name() {
    let err = Error::of_kind(
        ErrorKind::Unavailable,
        "disk://family/2026/a.jpg: that disk does not answer",
    );
    let why = name::unread(&err);
    assert_eq!(why.code, "notAvailable");
    assert!(
        !why.message.contains("family") && !why.message.contains("disk:"),
        "{}",
        why.message
    );
}

#[test]
fn a_file_that_gives_no_picture_says_why_and_is_not_tried_again_for_a_while() {
    let scratch = Scratch::new("why");
    let (ctx, turns, store) = (context(), Turns::new(), scratch.store());
    let _entered = ctx.enter();
    let why = |name: &str, bytes: &[u8]| {
        let asked = scratch.write(name, bytes);
        one(&ctx, &turns, &store, &asked, 320).err().unwrap().code
    };
    assert_eq!(why("notes.txt", b"no picture"), "unsupported");
    assert_eq!(why("cut.png", &small(10)[..60]), "badInput");
    let missing = one(&ctx, &turns, &store, &scratch.asked("none.png"), 320);
    assert_eq!(missing.err().unwrap().code, "notFound");
    // no media helper here: another try may go well
    let video = scratch.write("a.mp4", b"\0\0\0\x18ftypisom");
    let code = one(&ctx, &turns, &store, &video, 320).err().unwrap().code;
    assert!(["failed", "notAvailable"].contains(&code.as_str()), "{code}");

    let key = store.key("a failure");
    let failure = Entry::Failed {
        code: "badInput".to_string(),
        message: "The picture is damaged".to_string(),
    };
    store.put_entry(&key, &failure).unwrap();
    assert_eq!(store.entry(&key), Some(failure));
    let file = scratch.0.join("store").join(&key[..2]).join(format!("{key}.json"));
    let at = SystemTime::now() - super::store::FAILED_FOR;
    age(&file, at);
    assert_eq!(store.entry(&key), None);
}

fn age(path: &std::path::Path, at: SystemTime) {
    let file = File::options().write(true).open(path).unwrap();
    file.set_times(FileTimes::new().set_accessed(at).set_modified(at))
        .unwrap();
}

/// Keys that all go to one folder of the store.
fn neighbors(store: &Store, count: usize) -> Vec<String> {
    let first = store.key("0");
    (0..)
        .map(|n: u32| store.key(&n.to_string()))
        .filter(|key| key[..2] == first[..2])
        .take(count)
        .collect()
}

#[test]
fn past_the_limit_what_was_not_used_for_longest_goes_and_a_view_counts_once_a_day() {
    let scratch = Scratch::new("limit");
    // room for 100 KB in each folder
    let store = scratch.store_of(256 * 100 * 1024);
    let keys = neighbors(&store, 5);
    let days = |days: u64| SystemTime::now() - Duration::from_secs(days * 24 * 3600 + 60);
    let path = |key: &str, side: u32| {
        scratch
            .0
            .join("store")
            .join(&key[..2])
            .join(format!("{key}-{side}.jpg"))
    };
    for (key, unused) in keys.iter().zip([9, 5, 3, 1]) {
        for (side, size) in [(960, 16 * 1024), (320, 4 * 1024)] {
            store.put_picture(key, side, "jpg", &vec![0; size]).unwrap();
            age(&path(key, side), days(unused));
        }
    }
    // looked at again: the oldest is now the last used, and keeps the time it was made
    let before = std::fs::metadata(path(&keys[0], 960)).unwrap().modified().unwrap();
    for side in [320, 960] {
        store.picture(&keys[0], side, "jpg").unwrap();
    }
    let viewed = std::fs::metadata(path(&keys[0], 960)).unwrap();
    assert_eq!(viewed.modified().unwrap(), before);
    assert!(viewed.accessed().unwrap().elapsed().unwrap() < Duration::from_secs(60));
    // within the day nothing is written
    let hours = SystemTime::now() - Duration::from_secs(3 * 3600);
    let file = File::options().write(true).open(path(&keys[0], 960)).unwrap();
    file.set_times(FileTimes::new().set_accessed(hours)).unwrap();
    store.picture(&keys[0], 960, "jpg").unwrap();
    assert_eq!(
        std::fs::metadata(path(&keys[0], 960)).unwrap().accessed().unwrap(),
        hours
    );

    // 80 KB there, and 40 more
    store.put_picture(&keys[4], 2048, "jpg", &vec![0; 40 * 1024]).unwrap();
    store.settle(&keys[4]);
    let there = |key: &str| [960, 320].map(|side| path(key, side).exists());
    assert_eq!(there(&keys[1]), [false, false]);
    for key in [&keys[0], &keys[2], &keys[3]] {
        assert_eq!(there(key), [true, true]);
    }
    assert!(path(&keys[4], 2048).exists());

    // a limit that was lowered is held by the daily sweep, the large ones of a day first; a cut write goes in time
    let folder = scratch.0.join("store").join(&keys[0][..2]);
    let cut = folder.join(format!("{}-320.jpg.part-1-1", keys[0]));
    std::fs::write(&cut, b"cut").unwrap();
    age(&cut, days(2));
    scratch.store_of(256 * 65 * 1024).sweep();
    assert_eq!((there(&keys[2]), there(&keys[3])), ([false, false], [false, true]));
    assert!(!cut.exists());
    store.put_picture(&keys[2], 320, "jpg", b"small").unwrap();
    assert!(store.forget(&keys[2]) == 1 && !path(&keys[2], 320).exists());
}

/// As servers that share a folder do: none knows of the others.
#[test]
fn the_limit_holds_with_several_writers() {
    let scratch = Scratch::new("writers");
    let limit = 200 * 1024;
    let keys = neighbors(&scratch.store(), 80);
    std::thread::scope(|scope| {
        for keys in keys.chunks(20) {
            let store = scratch.store_of(256 * limit);
            scope.spawn(move || {
                for key in keys {
                    store.put_picture(key, 960, "jpg", &[0; 20 * 1024]).unwrap();
                    store.settle(key);
                }
            });
        }
    });
    let folder = scratch.0.join("store").join(&keys[0][..2]);
    let sizes = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len());
    let total: u64 = sizes.sum();
    assert!(total <= limit && total > limit / 2, "{total}");
}

#[test]
fn a_page_of_sixty_waits_in_turn_and_leaves_a_place_to_other_work() {
    let scratch = Scratch::new("page");
    let (ctx, turns, store) = (context(), Turns::new(), scratch.store());
    let factory = Arc::clone(ctx.factory());
    // twenty photos, each asked for three times
    let asked: Vec<Asked> = (0..60)
        .map(|n| scratch.write(&format!("{}.png", n % 20), &small(n % 20 * 12)))
        .collect();
    let (made, busy) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let round = |asked: &[Asked]| {
        std::thread::scope(|scope| {
            for asked in asked {
                scope.spawn(|| {
                    let found = obtain(&turns, &store, factory.resource(), asked, Who::Person, &[320], &[320]);
                    match found {
                        Ok(found) => made.fetch_add(usize::from(found.made), Ordering::Relaxed),
                        Err(why) => {
                            assert_eq!(why.code, "busy");
                            busy.fetch_add(1, Ordering::Relaxed)
                        }
                    };
                });
            }
        });
    };
    // while a picture is made, a few wait and the others are told at once
    let place = turns
        .place(Who::Person, images::most_slots() - 1, Instant::now())
        .unwrap();
    std::thread::scope(|scope| {
        let page = scope.spawn(|| round(&asked));
        let until = Instant::now() + Duration::from_secs(30);
        while busy.load(Ordering::Relaxed) < 60 - MOST_WAITING && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            (busy.load(Ordering::Relaxed), turns.waiting()),
            (60 - MOST_WAITING, MOST_WAITING)
        );
        // the image module has a place for other work beside the one that is taken
        let slot = images::image_slot();
        assert!(images::image_slot_within(Duration::from_secs(30)).is_some());
        drop((slot, place));
        page.join().unwrap();
    });
    // the page asks again for those that were busy: each photo is made once
    for _ in 0..60 {
        round(&asked);
    }
    assert_eq!(made.load(Ordering::Relaxed), 20);
    assert_eq!(turns.waiting(), 0);
}

#[test]
fn a_person_goes_before_a_job_and_nobody_waits_past_the_time() {
    let turns = Turns::new();
    let soon = || Instant::now() + Duration::from_millis(20);
    let late = || Instant::now() + Duration::from_secs(30);
    let place = turns.place(Who::Job, 1, soon()).unwrap();
    assert_eq!(turns.place(Who::Person, 1, soon()).err(), Some(Busy));
    assert_eq!(turns.place(Who::Job, 1, soon()).err(), Some(Busy));
    let order = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        let take = |who: Who| {
            let _place = turns.place(who, 1, late()).unwrap();
            order.lock().unwrap().push(who);
        };
        scope.spawn(move || take(Who::Job));
        std::thread::sleep(Duration::from_millis(50));
        scope.spawn(move || take(Who::Person));
        while turns.waiting() == 0 {
            std::thread::yield_now();
        }
        drop(place);
    });
    assert_eq!(*order.lock().unwrap(), [Who::Person, Who::Job]);
}
