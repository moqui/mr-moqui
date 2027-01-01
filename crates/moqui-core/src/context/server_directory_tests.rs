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

use std::path::PathBuf;

use super::{server_directory, server_directory_location, DirectoryProblem};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-server-directory-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

#[test]
fn a_directory_is_named_by_its_full_path_and_what_is_not_one_says_why() {
    let dir = scratch("named");
    std::fs::write(dir.join("a.txt"), "a").unwrap();
    let text = |name: &str| dir.join(name).display().to_string();
    assert_eq!(server_directory(&format!(" {} ", dir.display())), Ok(dir.clone()));
    for relative in ["", "docs", "./docs"] {
        assert_eq!(server_directory(relative), Err(DirectoryProblem::NotFullPath));
    }
    assert_eq!(
        server_directory(&text("a.txt")),
        Err(DirectoryProblem::NotDirectory { path: text("a.txt") })
    );
    let missing = server_directory(&text("none")).unwrap_err();
    assert!(matches!(&missing, DirectoryProblem::Unreadable { path, .. } if *path == text("none")));
    assert!(missing.to_string().starts_with(&format!("{}: ", text("none"))));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn a_link_is_taken_to_its_directory_and_one_with_no_right_to_list_is_refused() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = scratch("unix");
    let (real, link, shut) = (dir.join("real"), dir.join("link"), dir.join("shut"));
    std::fs::create_dir(&real).unwrap();
    std::fs::create_dir(&shut).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_eq!(server_directory(&link.display().to_string()), Ok(real));
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o311)).unwrap();
    // root lists it all the same
    if std::fs::read_dir(&shut).is_err() {
        assert!(matches!(
            server_directory(&shut.display().to_string()),
            Err(DirectoryProblem::Unreadable { .. })
        ));
    }
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_location_is_never_the_servers_own_place_nor_one_around_it() {
    let dir = scratch("location");
    let runtime = dir.join("runtime");
    for name in ["conf", "db/one", ".env.d", "pages", "my.wiki"] {
        std::fs::create_dir_all(runtime.join(name)).unwrap();
    }
    std::fs::create_dir(dir.join("c#")).unwrap();
    let of = |path: PathBuf| server_directory_location(&path.display().to_string(), &runtime);
    for private in ["conf", "db", "db/one", ".env.d"] {
        assert!(
            matches!(of(runtime.join(private)), Err(DirectoryProblem::Private { .. })),
            "{private}"
        );
    }
    for around in [runtime.clone(), dir.clone()] {
        assert!(matches!(of(around), Err(DirectoryProblem::HoldsRuntime { .. })));
    }
    assert!(matches!(of(dir.join("c#")), Err(DirectoryProblem::HasHash { .. })));
    for open in ["pages", "my.wiki"] {
        let (path, location) = of(runtime.join(open)).unwrap();
        assert_eq!(PathBuf::from(path), runtime.join(open));
        assert!(
            location.starts_with("file:") && location.ends_with(&format!("/{open}/")),
            "{location}"
        );
        assert_eq!(
            crate::context::locate(&location).unwrap().canonicalize().unwrap(),
            runtime.join(open)
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
