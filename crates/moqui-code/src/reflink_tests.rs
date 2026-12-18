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

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::reflink::{clone_tree, estimate, free_bytes, Booking, CloneError, Geometry};

const MIB: u64 = 1024 * 1024;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-reflink-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn wide() -> Booking {
    Booking {
        bytes: u64::MAX,
        inodes: u64::MAX,
    }
}

/// A small seed: nested directories, a read-only directory, an executable, a symlink.
fn seed(root: &Path) -> PathBuf {
    let src = root.join("seed");
    fs::create_dir_all(src.join("a/b")).unwrap();
    fs::write(src.join("a/b/data.bin"), vec![7u8; 100_000]).unwrap();
    fs::write(src.join("run.sh"), b"#!/bin/sh\necho hi\n").unwrap();
    fs::set_permissions(src.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("a/b/data.bin", src.join("link")).unwrap();
    fs::create_dir(src.join("ro")).unwrap();
    fs::write(src.join("ro/keep"), b"k").unwrap();
    fs::set_permissions(src.join("ro"), fs::Permissions::from_mode(0o555)).unwrap();
    src
}

fn reflink_works(root: &Path) -> bool {
    let src = root.join("probe-src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("f"), b"x").unwrap();
    let ok = clone_tree(root, &src, &root.join("probe-dst"), &wide()).is_ok();
    let _ = fs::remove_dir_all(root.join("probe-dst"));
    ok
}

fn cleanup(root: &Path) {
    for dir in ["seed/ro", "dst/ro"] {
        let _ = fs::set_permissions(root.join(dir), fs::Permissions::from_mode(0o755));
    }
    let _ = fs::remove_dir_all(root);
}

#[test]
fn clone_keeps_tree_modes_and_links() {
    let root = scratch("tree");
    if !reflink_works(&root) {
        eprintln!("reflink: {} has no FICLONE; skipped", root.display());
        return cleanup(&root);
    }
    let src = seed(&root);
    let made = clone_tree(&root, &src, &root.join("dst"), &wide()).unwrap();
    assert_eq!((made.files, made.dirs, made.symlinks), (3, 4, 1));
    let dst = root.join("dst");
    assert_eq!(fs::read(dst.join("a/b/data.bin")).unwrap(), vec![7u8; 100_000]);
    let mode = |path: &str| fs::metadata(dst.join(path)).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode("run.sh"), 0o755);
    assert_eq!(mode("ro"), 0o555);
    assert_eq!(fs::read_link(dst.join("link")).unwrap(), Path::new("a/b/data.bin"));
    let mtime = |path: &Path| fs::metadata(path).unwrap().modified().unwrap();
    assert_eq!(mtime(&src.join("run.sh")), mtime(&dst.join("run.sh")));
    // The clone is a copy on write: changing it leaves the seed alone.
    fs::write(dst.join("a/b/data.bin"), b"changed").unwrap();
    assert_eq!(fs::read(src.join("a/b/data.bin")).unwrap().len(), 100_000);
    cleanup(&root);
}

#[test]
fn clone_refuses_bad_paths_and_kinds() {
    let root = scratch("refuse");
    let src = seed(&root);
    let other = scratch("refuse-other");
    assert!(matches!(
        clone_tree(&root, &src, &other.join("dst"), &wide()),
        Err(CloneError::Outside)
    ));
    assert!(matches!(
        clone_tree(&root.join("seed"), &src, &root.join("dst"), &wide()),
        Err(CloneError::Outside)
    ));
    assert!(matches!(
        clone_tree(&root, &src, &src.join("a/inside"), &wide()),
        Err(CloneError::Outside)
    ));
    assert!(matches!(
        clone_tree(&root, &src, &root.join("seed/a/.."), &wide()),
        Err(CloneError::Outside)
    ));
    assert!(matches!(
        clone_tree(&root, &src, &root.join("seed"), &wide()),
        Err(CloneError::Exists)
    ));
    // A FIFO in the seed fails the clone and leaves no partial copy.
    if reflink_works(&root) {
        let fifo = std::ffi::CString::new(src.join("a/pipe").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        assert!(matches!(
            clone_tree(&root, &src, &root.join("dst"), &wide()),
            Err(CloneError::Unsupported(_))
        ));
        assert!(root.join("dst").symlink_metadata().is_err());
    }
    // tmpfs has no FICLONE: the clone fails with NoReflink, removes the partial copy and does not copy.
    let shm = Path::new("/dev/shm");
    if shm.is_dir() && fs::metadata(shm).unwrap().permissions().mode() & 0o002 != 0 {
        let tmp = shm.join(format!("moqui-reflink-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("s")).unwrap();
        fs::write(tmp.join("s/f"), b"x").unwrap();
        let result = clone_tree(&tmp, &tmp.join("s"), &tmp.join("d"), &wide());
        assert!(matches!(result, Err(CloneError::NoReflink(..))), "{result:?}");
        assert!(tmp.join("d").symlink_metadata().is_err());
        let _ = fs::remove_dir_all(&tmp);
    }
    cleanup(&other);
    cleanup(&root);
}

#[test]
fn clone_stops_at_the_booking() {
    let root = scratch("booking");
    if !reflink_works(&root) {
        return cleanup(&root);
    }
    let src = seed(&root);
    let few = Booking {
        bytes: u64::MAX,
        inodes: 3,
    };
    assert!(matches!(
        clone_tree(&root, &src, &root.join("dst"), &few),
        Err(CloneError::OverBooking)
    ));
    assert!(root.join("dst").symlink_metadata().is_err());
    let small = Booking {
        bytes: 8192,
        inodes: 100,
    };
    assert!(matches!(
        clone_tree(&root, &src, &root.join("dst"), &small),
        Err(CloneError::OverBooking)
    ));
    assert!(root.join("dst").symlink_metadata().is_err());
    let fit = estimate(&src, &Geometry::XFS, None).unwrap();
    assert!(clone_tree(&root, &src, &root.join("dst"), &fit.into()).is_ok());
    cleanup(&root);
}

#[test]
fn estimate_follows_the_formula() {
    let root = scratch("estimate");
    let src = root.join("s");
    fs::create_dir_all(src.join("d")).unwrap();
    fs::write(src.join("d/one"), vec![0u8; 5000]).unwrap(); // 8192 rounded
    fs::write(src.join("two"), vec![0u8; 10]).unwrap(); // 4096
    let long = "x".repeat(200);
    std::os::unix::fs::symlink(&long, src.join("far")).unwrap(); // 4096: above the inline limit
    std::os::unix::fs::symlink("near", src.join("near")).unwrap(); // inline
    let got = estimate(&src, &Geometry::XFS, None).unwrap();
    // Files 12288 + symlinks 4096; directories: root and d each round to 4096, doubled = 16384.
    let raw = 12288 + 4096 + 16384;
    assert_eq!(got.bytes, raw + 64 * MIB);
    assert_eq!(got.entries, 6);
    assert_eq!(got.inodes, 6 + 1024);
    // The measured project use wins when it is larger.
    let measured = estimate(&src, &Geometry::XFS, Some(100 * MIB)).unwrap();
    assert_eq!(measured.bytes, 110 * MIB);
    cleanup(&root);
}

/// K3: the p95 reflink start for a 5 GiB seed. Run on a reflink filesystem:
/// `MOQUI_REFLINK_DIR=<dir on btrfs or XFS reflink=1> cargo test -p moqui-code --lib reflink_start -- --ignored --nocapture`
/// `MOQUI_REFLINK_GIB` sets the size (5) and `MOQUI_REFLINK_RUNS` the clone count (20). The fixture stays for reruns.
#[test]
#[ignore]
fn reflink_start_p95() {
    let base = PathBuf::from(std::env::var("MOQUI_REFLINK_DIR").expect("MOQUI_REFLINK_DIR"));
    let gib: u64 = std::env::var("MOQUI_REFLINK_GIB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let runs: usize = std::env::var("MOQUI_REFLINK_RUNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20);
    let src = base.join(format!("seed-{gib}g"));
    let (files, dirs) = build_fixture(&src, gib);
    let booking: Booking = estimate(&src, &Geometry::XFS, None).unwrap().into();
    let mut times = Vec::new();
    let mut worst_use = 0u64;
    let mut drops = Vec::new();
    for run in 0..runs {
        let dst = base.join(format!("wr-{run}"));
        let _ = fs::remove_dir_all(&dst);
        sync(&base);
        let before = free_bytes(&base).unwrap();
        let made = clone_tree(&base, &src, &dst, &booking).unwrap();
        sync(&base);
        let after = free_bytes(&base).unwrap();
        drops.push(before.saturating_sub(after) / MIB);
        worst_use = worst_use.max(before.saturating_sub(after));
        assert_eq!((made.files, made.dirs), (files, dirs));
        times.push(made.elapsed);
        fs::remove_dir_all(&dst).unwrap();
    }
    times.sort();
    let at = |q: f64| times[((times.len() as f64 * q).ceil() as usize).clamp(1, times.len()) - 1];
    println!(
        "reflink: {gib} GiB, {files} files, {dirs} dirs, {runs} runs: p50 {:?} p95 {:?} max {:?}; worst free-space drop {} MiB (per run {drops:?})",
        at(0.5),
        at(0.95),
        times[times.len() - 1],
        worst_use / MIB
    );
    assert!(at(0.95) < Duration::from_secs(10));
    assert!(worst_use < 100 * MIB);
}

/// Write back the filesystem, so the free-space reading includes the clone's metadata.
fn sync(path: &Path) {
    use std::os::fd::AsRawFd;
    let dir = fs::File::open(path).unwrap();
    assert_eq!(unsafe { libc::syncfs(dir.as_raw_fd()) }, 0);
}

/// A repository-shaped tree: 200 directories of 200 small and middle files, plus large packs, `gib` GiB in all.
fn build_fixture(src: &Path, gib: u64) -> (u64, u64) {
    let marker = src.join(".complete");
    let total = gib * 1024 * MIB;
    let small_dirs = 200u64;
    let per_dir = 200u64;
    let small = 64 * 1024u64; // 200 * 200 * 64 KiB = 2.44 GiB at 5 GiB scale
    let small_total = (small_dirs * per_dir * small).min(total / 2);
    let pack = 256 * MIB;
    let packs = (total - small_total).div_ceil(pack);
    let files = small_total / small + packs;
    let dirs = 1 + small_total.div_ceil(per_dir * small) + 1;
    if marker.exists() {
        return (files + 1, dirs);
    }
    let _ = fs::remove_dir_all(src);
    fs::create_dir_all(src.join("packs")).unwrap();
    let mut chunk = vec![0u8; MIB as usize];
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut fill = |buf: &mut [u8]| {
        for word in buf.chunks_mut(8) {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            word.copy_from_slice(&state.to_le_bytes()[..word.len()]);
        }
    };
    for n in 0..small_total / small {
        let dir = src.join(format!("d{:03}", n / per_dir));
        if n % per_dir == 0 {
            fs::create_dir(&dir).unwrap();
        }
        fill(&mut chunk[..small as usize]);
        fs::write(dir.join(format!("f{:03}", n % per_dir)), &chunk[..small as usize]).unwrap();
    }
    for n in 0..packs {
        let mut out = fs::File::create(src.join(format!("packs/p{n:03}"))).unwrap();
        for _ in 0..pack / MIB {
            fill(&mut chunk);
            out.write_all(&chunk).unwrap();
        }
    }
    fs::write(&marker, b"").unwrap();
    (files + 1, dirs)
}
