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

/// A tree in memory, by the paths of its files. A folder in `broken` cannot be read.
#[derive(Default)]
struct Tree {
    files: BTreeSet<String>,
    broken: BTreeSet<String>,
    away: bool,
    /// The most names one read was asked to keep.
    asked: usize,
}

impl Tree {
    fn of(files: &[&str]) -> Self {
        Self {
            files: files.iter().map(ToString::to_string).collect(),
            ..Self::default()
        }
    }
}

impl WalkSource for Tree {
    fn read_folder(&mut self, read: &mut FolderRead<'_>) -> Result<bool, Error> {
        if self.away {
            return Err(Error::of_kind(ErrorKind::Unavailable, "away"));
        }
        if self.broken.contains(read.path()) {
            return Err(Error::new("broken"));
        }
        let mut found = read.path().is_empty();
        let prefix = below(read.path(), "");
        // the last first: a storage may give its names in any order
        for file in self.files.iter().rev() {
            if let Some(rest) = file.strip_prefix(&prefix) {
                found = true;
                match rest.split_once('/') {
                    Some((folder, _)) => read.name(folder, false),
                    None => read.name(rest, true),
                }
                self.asked = self.asked.max(read.files.held.len());
            }
        }
        Ok(found)
    }

    fn describe(&mut self, folder: &str, names: &[String], _: &mut Vec<WalkProblem>) -> Result<Vec<WalkedFile>, Error> {
        let paths = names.iter().map(|name| below(folder, name));
        Ok(paths
            .filter(|path| self.files.contains(path))
            .map(|path| WalkedFile {
                path,
                ..WalkedFile::default()
            })
            .collect())
    }
}

fn request(after: Option<String>, limit: usize) -> WalkRequest {
    WalkRequest {
        after,
        limit: Some(limit),
        since_version: None,
    }
}

/// Every page of a walk, each ended by `limit`, or after each folder when there is no time.
fn pages(tree: &mut Tree, limit: usize, timeless: bool) -> Vec<WalkPage> {
    let mut found: Vec<WalkPage> = Vec::new();
    loop {
        let after = found.last().and_then(|page| page.after.clone());
        let until = Instant::now() + if timeless { Duration::ZERO } else { PAGE_TIME };
        let page = walk_until(tree, &request(after, limit), until).unwrap();
        let done = page.after.is_none();
        found.push(page);
        assert!(found.len() < 100, "the walk does not end");
        if done {
            return found;
        }
    }
}

fn paths(pages: &[WalkPage]) -> Vec<&str> {
    let files = pages.iter().flat_map(|page| &page.files);
    files.map(|file| file.path.as_str()).collect()
}

const FILES: [&str; 9] = [
    "Z.txt",
    "b.txt",
    "é.txt",
    "a/2.txt",
    "a/z.txt",
    "a/b/c/1.txt",
    "a-b/1.txt",
    "b/.config/no.txt",
    "b/x/1.txt",
];

/// The files of a folder and then its folders, in the order of the names' bytes, whatever the size of a page.
#[test]
fn a_walk_gives_each_file_once_and_in_its_order() {
    let expected = [
        "Z.txt",
        "b.txt",
        "é.txt",
        "a/2.txt",
        "a/z.txt",
        "a/b/c/1.txt",
        "a-b/1.txt",
        "b/x/1.txt",
    ];
    let mut tree = Tree::of(&FILES);
    for limit in [1, 2, 3, 500] {
        for timeless in [false, true] {
            let walked = pages(&mut tree, limit, timeless);
            assert_eq!(paths(&walked), expected, "{limit} {timeless}");
            assert!(walked
                .iter()
                .all(|page| page.files.len() <= limit && page.is_whole_tree));
        }
    }
    assert_eq!(pages(&mut tree, 500, false).len(), 1);
    assert!(expected.windows(2).all(|pair| walk_order(pair[0], pair[1]).is_lt()));
    assert!(walk_order("a/", "a/2.txt").is_lt() && walk_order("é.txt", "a/").is_lt());
}

/// A cursor is a place, not a count: what came or went around it changes nothing of what is after it.
#[test]
fn a_walk_goes_on_from_its_place_in_a_changed_tree() {
    let mut tree = Tree::of(&FILES);
    let first = walk_tree(&mut tree, &request(None, 4)).unwrap();
    assert_eq!(first.after.as_deref(), Some("a/2.txt"));
    for gone in ["a/2.txt", "b.txt", "a/b/c/1.txt"] {
        tree.files.remove(gone);
    }
    for new in ["0.txt", "a/1.txt", "a/3.txt", "c/1.txt"] {
        tree.files.insert(new.to_string());
    }
    let rest = walk_tree(&mut tree, &request(first.after, 500)).unwrap();
    assert_eq!(
        paths(&[rest]),
        ["a/3.txt", "a/z.txt", "a-b/1.txt", "b/x/1.txt", "c/1.txt"]
    );
    // the folder it was in is gone
    tree.files.retain(|path| !path.starts_with("a/"));
    let rest = walk_tree(&mut tree, &request(Some("a/3.txt".to_string()), 500)).unwrap();
    let told: Vec<_> = rest
        .problems
        .iter()
        .map(|told| (told.path.as_str(), told.is_folder))
        .collect();
    assert_eq!(told, [("a", true)]);
    assert_eq!(paths(&[rest]), ["a-b/1.txt", "b/x/1.txt", "c/1.txt"]);
}

/// What cannot be read is told, and is no end of the walk; a storage that is away, or a start that is gone, is an error.
#[test]
fn what_cannot_be_read_is_never_taken_for_empty() {
    let mut tree = Tree::of(&["a/1.txt", "a/x#1.txt", "b/1.txt", "c/1.txt"]);
    tree.broken.insert("b".to_string());
    let page = walk_tree(&mut tree, &request(None, 500)).unwrap();
    let problems: Vec<_> = page
        .problems
        .iter()
        .map(|told| (told.path.as_str(), told.is_folder))
        .collect();
    assert_eq!(problems, [("a/x#1.txt", false), ("b", true)]);
    assert_eq!(paths(&[page]), ["a/1.txt", "c/1.txt"]);

    let after = Some("a/1.txt".to_string());
    tree.broken.insert(String::new());
    assert!(walk_tree(&mut tree, &request(after.clone(), 500)).is_err());
    tree.away = true;
    let err = walk_tree(&mut tree, &request(after, 500)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Unavailable);
    for refused in ["/a", "a//b", "../a", "a/../b", "a/.."] {
        let err = walk_tree(&mut Tree::of(&FILES), &request(Some(refused.to_string()), 5)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::BadRequest, "{refused}");
    }
}

/// Of a folder of very many files no more names are held than a page has.
#[test]
fn a_folder_of_100000_files_is_walked_in_pages() {
    let mut tree = Tree {
        files: (0..100_000).map(|number| format!("big/{number:06}.jpg")).collect(),
        ..Tree::default()
    };
    let mut after = Some("big/097499.jpg".to_string());
    let mut count = 0;
    while let Some(place) = after {
        let page = walk_tree(&mut tree, &request(Some(place), 1000)).unwrap();
        count += page.files.len();
        after = page.after;
    }
    assert_eq!((count, tree.asked), (2_500, 1000));
}
