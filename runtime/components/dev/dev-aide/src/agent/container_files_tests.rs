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

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;

use super::{sort, Keep, Sorted, Source, MAX_FILES};
use crate::container_run::session::tests::session;
use crate::container_run::session::Session;
use crate::container_run::tree::tests::{git, git_in, Scratch, ADDON};
use crate::container_run::tree::TreeCopy;
use crate::roots::{Root, RootKind};

fn globs(globs: &[&str]) -> Vec<String> {
    globs.iter().map(|glob| (*glob).to_string()).collect()
}

/// A glob is from where the command starts, or from the top by `/workspace/`, and one that names a folder is for what is in
/// it.
#[test]
fn keep_names_files_by_globs() {
    let has = |glob: &str, folder: &str, path: &str| Keep::of(&globs(&[glob]), folder).unwrap().has(path);
    for (glob, path) in [
        ("a.xml", "a.xml"),
        ("*.xml", "a.xml"),
        ("data/*.xml", "data/a.xml"),
        ("./data/", "data/b/c.xml"),
        ("**/*.js", "a.js"),
        ("**/*.js", "a/b/c.js"),
        ("src/**", "src/a/b.rs"),
        ("src/**/gold?n", "src/golden/x"),
        ("*.{js,css}", "a.css"),
        ("/workspace/a(1).xml", "a(1).xml"),
        ("**", "any/thing"),
    ] {
        assert!(has(glob, "", path), "{glob} {path}");
    }
    for (glob, path) in [
        ("*.xml", "data/a.xml"),
        ("data/*.xml", "data/b/a.xml"),
        ("a.xml", "aaxml"),
        ("a", "ab"),
        ("src/**/*.rs", "lib/a.rs"),
        ("*.{js,css}", "a.cs"),
    ] {
        assert!(!has(glob, "", path), "{glob} {path}");
    }
    let stock = format!("{ADDON}/stock");
    assert!(has("data/*.xml", &stock, &format!("{stock}/data/a.xml")));
    assert!(!has("data/*.xml", &stock, "data/a.xml"));
    assert!(has("/workspace/moq", &stock, "moq"));
    for bad in ["/etc/passwd", "../other/a.xml", "a/../../b", "", ".", "/workspace"] {
        assert_eq!(Keep::of(&globs(&[bad]), &stock).unwrap_err().code, "bad_keep", "{bad}");
    }
}

fn root(id: &str, path: &Path) -> Root {
    Root {
        id: id.into(),
        label: id.into(),
        path: std::fs::canonicalize(path).unwrap(),
        kind: RootKind::Git,
        components: Vec::new(),
        upstream: false,
        read_only: false,
        developed: false,
        developed_set: false,
        publish_branch: None,
        publish_branch_required: false,
        hosted: None,
        worktree_of: None,
        conversation_id: None,
        worktree_user_id: None,
        discovered: false,
        instructions_trusted: None,
        hosted_branch: None,
    }
}

/// Make the tree of `session`, have `run` change it as a command would, and sort what it did by `keep`.
fn after(scratch: &Scratch, session: &Session, roots: &[Root], keep: &[&str], run: impl FnOnce(&Path)) -> Sorted {
    let mut tree = TreeCopy::new(scratch.0.join("run"), 1 << 20, "agent-run-disk-mb").unwrap();
    let made = session.fill(&mut tree, &git(), None).unwrap();
    run(&tree.dir);
    let changes = tree.changes().unwrap();
    let source = Source {
        session,
        made: &made,
        tree: &tree,
        git: &git(),
        roots,
        // as a change set's file is found
        resolve: &|named| {
            let (id, rest) = named.trim().split_once(':').unwrap();
            let root = roots.iter().find(|root| root.id == id).unwrap();
            let found = crate::confine::resolve(&root.path, Path::new("/none"), &[], rest);
            found.map(|found| found.path).map_err(|err| err.to_string())
        },
        max_bytes: 10_000,
        generated_max_bytes: 100_000,
    };
    sort(&source, &changes, &Keep::of(&globs(keep), "").unwrap())
}

/// What comes back, each as `root:path`, `-` before one that is deleted.
fn back(sorted: &Sorted) -> Vec<String> {
    let named = sorted.back.iter().map(|file| {
        assert_eq!(file.delete, file.text.is_none());
        format!("{}{}", if file.delete { "-" } else { "" }, file.file)
    });
    named.collect()
}

fn why<'a>(sorted: &'a Sorted, path: &str) -> &'a str {
    let found = sorted.refused.iter().find(|(refused, _)| refused == path);
    found.map_or("", |(_, why)| why)
}

/// A changed, a new and a deleted text go back to the repository each is from: of two worktrees of one session each to its
/// own. What nobody asked for is named and dropped, and what git ignores is counted.
#[test]
fn a_file_goes_back_to_the_worktree_it_is_from() {
    let scratch = Scratch::new("files-back");
    let session = session(&scratch, &["stock", "app"]);
    let roots = [
        root("stock-wt", &scratch.0.join("wt-stock")),
        root("app-wt", &scratch.0.join("wt-app")),
        root("app", &scratch.0.join("app")),
        root("stock", &scratch.0.join("app").join(ADDON).join("stock")),
        root("shop", &scratch.0.join("app").join(ADDON).join("shop")),
    ];
    let sorted = after(&scratch, &session, &roots, &["**/*.xml", "moq", "runtime/db"], |tree| {
        let write = |path: &str, text: &str| {
            let path = tree.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(&format!("{ADDON}/stock/service/stock.xml"), "formatted");
        write(&format!("{ADDON}/stock/data/new/One.xml"), "new");
        write(&format!("{ADDON}/shop/service/shop.xml"), "formatted");
        write("moq", "#!/bin/sh\necho\n");
        std::fs::remove_file(tree.join("runtime/components/dev/example/component.xml")).unwrap();
        write("notes.txt", "a note");
        write("runtime/db/postgres/base", "data");
        write("target/debug/x.xml", "built");
        write(":(top)x.txt", "a name that is a pattern to git");
    });
    assert_eq!(
        back(&sorted),
        [
            "app-wt:moq",
            "stock-wt:data/new/One.xml",
            "stock-wt:service/stock.xml",
            "-app-wt:runtime/components/dev/example/component.xml",
        ]
    );
    assert_eq!(sorted.back[2].text.as_deref(), Some("formatted"));
    let shop = format!("{ADDON}/shop/service/shop.xml");
    assert!(why(&sorted, &shop).contains("a main tree"), "{:?}", sorted.refused);
    assert_eq!(
        sorted.others,
        [(":(top)x.txt".to_string(), "new"), ("notes.txt".to_string(), "new")]
    );
    assert_eq!(sorted.ignored, 2);
    let told = sorted.told().to_string();
    assert!(told.contains("notes.txt (new)") && told.contains(&shop), "{told}");
}

/// Whatever keep says, no link, no part of `.git`, no permissions, nothing over a link here, nothing that is no text and
/// nothing over a file that is not as the run was given it.
#[test]
fn what_never_comes_back_is_named_with_why() {
    let scratch = Scratch::new("files-never");
    let session = session(&scratch, &["stock"]);
    let stock = scratch.0.join("wt-stock");
    scratch.write("wt-stock/a.txt", "a");
    scratch.write("wt-stock/b.txt", "b");
    scratch.write("wt-stock/c.sh", "c");
    scratch.write("wt-stock/d.sh", "d");
    scratch.write("wt-stock/e.txt", "e");
    symlink("a.txt", stock.join("same.txt")).unwrap();
    let roots = [root("stock-wt", &stock)];
    let sorted = after(&scratch, &session, &roots, &["**"], |tree| {
        let stock_dir = tree.join(ADDON).join("stock");
        let at = |name: &str| stock_dir.join(name);
        let run = |name: &str| std::fs::set_permissions(at(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        symlink("/etc/passwd", at("passwd")).unwrap();
        std::fs::remove_file(at("a.txt")).unwrap();
        symlink("/etc/shadow", at("a.txt")).unwrap();
        std::fs::create_dir_all(at(".git/hooks")).unwrap();
        std::fs::write(at(".git/config"), "[core]").unwrap();
        std::fs::write(at(".git/hooks/pre-commit"), "#!/bin/sh").unwrap();
        run("c.sh");
        std::fs::write(at("d.sh"), "changed").unwrap();
        run("d.sh");
        std::fs::write(at("f.sh"), "new").unwrap();
        run("f.sh");
        std::fs::remove_file(at("same.txt")).unwrap();
        std::fs::write(at("same.txt"), "over a link").unwrap();
        std::fs::write(at("picture.png"), b"\x89PNG\0\0").unwrap();
        std::fs::write(at("long.txt"), "x".repeat(10_001)).unwrap();
        std::fs::write(at("b.txt"), "the run's").unwrap();
        for name in ["d.sh ", "x\\d.sh", "target/built.txt"] {
            std::fs::create_dir_all(at("target")).unwrap();
            std::fs::write(at(name), "another").unwrap();
        }
        std::fs::write(at("meanwhile.txt"), "the run's").unwrap();
        // the user goes on working here
        std::fs::write(stock.join("b.txt"), "the user's").unwrap();
        std::fs::write(stock.join("meanwhile.txt"), "the user's").unwrap();
        std::fs::remove_file(at("e.txt")).unwrap();
    });
    assert_eq!(back(&sorted), ["stock-wt:d.sh", "-stock-wt:e.txt", "stock-wt:f.sh"]);
    let path = |name: &str| format!("{ADDON}/stock/{name}");
    assert_eq!(sorted.text_alone, [path("d.sh"), path("f.sh")]);
    for (name, reason) in [
        ("passwd", "a link never"),
        ("a.txt", "a link never"),
        (".git", "commit with vcs"),
        ("c.sh", "permissions alone"),
        ("same.txt", "a link is in its place"),
        ("picture.png", "not a text"),
        ("long.txt", "more than 10000 bytes"),
        ("b.txt", "not what the run was given"),
        ("meanwhile.txt", "not what the run was given"),
        ("d.sh ", "taken for another file's"),
        ("x\\d.sh", "taken for another file's"),
        ("target/built.txt", "build output"),
    ] {
        assert!(
            why(&sorted, &path(name)).contains(reason),
            "{name}: {:?}",
            sorted.refused
        );
    }
    assert_eq!(sorted.refused.len(), 12, "each once: {:?}", sorted.refused);
    assert!(sorted.others.is_empty());
}

/// More than a change set may hold comes back not at all, and the answer names a part of it.
#[test]
fn too_many_files_do_not_come_back() {
    let scratch = Scratch::new("files-many");
    let session = session(&scratch, &["stock"]);
    let roots = [root("stock-wt", &scratch.0.join("wt-stock"))];
    let sorted = after(&scratch, &session, &roots, &["**/many"], |tree| {
        let many = tree.join(ADDON).join("stock/many");
        std::fs::create_dir(&many).unwrap();
        for at in 0..=MAX_FILES {
            std::fs::write(many.join(format!("{at}.txt")), "x").unwrap();
        }
    });
    assert!(sorted.back.is_empty());
    assert!(sorted.refused[0].1.contains("keep fewer"), "{:?}", sorted.refused[0]);
    let told = sorted.told();
    assert_eq!(told["notBroughtBackMore"], MAX_FILES + 1 - super::MAX_REFUSED);
}

/// A file that the main tree's committed attributes mark generated comes back past the editor's size, as its generator
/// wrote it whole, and is not counted in the other files' bytes; one that only an uncommitted `.gitattributes` marks, as an
/// agent could write it, does not, nor does one of that size by hand.
#[test]
fn a_generated_file_comes_back_past_the_editors_size() {
    let scratch = Scratch::new("files-generated");
    let session = session(&scratch, &["stock"]);
    let roots = [root("stock-wt", &scratch.0.join("wt-stock"))];
    let main = scratch.0.join("app").join(ADDON).join("stock");
    std::fs::write(
        main.join(".gitattributes"),
        "service/bundle.js linguist-generated=true\n",
    )
    .unwrap();
    git_in(&main, &["add", ".gitattributes"]);
    git_in(&main, &["commit", "-q", "-m", "Generated"]);
    // in the worktree, not committed in the main tree: no file is generated by it
    std::fs::write(
        scratch.0.join("wt-stock/.gitattributes"),
        "service/bundle.js linguist-generated=true\nservice/marked.js linguist-generated=true\n",
    )
    .unwrap();
    let big = "x".repeat(20_000);
    let sorted = after(&scratch, &session, &roots, &["**/*.js"], |tree| {
        let service = tree.join(ADDON).join("stock/service");
        std::fs::create_dir_all(&service).unwrap();
        for name in ["bundle.js", "marked.js", "by-hand.js"] {
            std::fs::write(service.join(name), &big).unwrap();
        }
    });
    assert_eq!(back(&sorted), ["stock-wt:service/bundle.js"], "{:?}", sorted.refused);
    assert_eq!(sorted.back[0].text.as_deref().map(str::len), Some(20_000));
    for name in ["marked.js", "by-hand.js"] {
        let path = format!("{ADDON}/stock/service/{name}");
        assert!(!why(&sorted, &path).is_empty(), "{name}: {:?}", sorted.refused);
    }
}

/// The generated files of one call come back up to `generated-max-bytes` in all: more do not come back at all.
#[test]
fn generated_files_have_a_total() {
    let scratch = Scratch::new("files-generated-all");
    let session = session(&scratch, &["stock"]);
    let roots = [root("stock-wt", &scratch.0.join("wt-stock"))];
    let main = scratch.0.join("app").join(ADDON).join("stock");
    std::fs::write(main.join(".gitattributes"), "service/*.js linguist-generated=true\n").unwrap();
    git_in(&main, &["add", ".gitattributes"]);
    git_in(&main, &["commit", "-q", "-m", "Generated"]);
    let sorted = after(&scratch, &session, &roots, &["**/*.js"], |tree| {
        let service = tree.join(ADDON).join("stock/service");
        std::fs::create_dir_all(&service).unwrap();
        for name in ["one.js", "two.js"] {
            std::fs::write(service.join(name), "x".repeat(60_000)).unwrap();
        }
    });
    assert!(sorted.back.is_empty(), "{:?}", sorted.back.len());
    assert!(
        sorted.refused[0].1.contains("of generated files"),
        "{:?}",
        sorted.refused[0]
    );
}
