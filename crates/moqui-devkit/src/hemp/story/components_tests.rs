use std::io;
use std::sync::Arc;

use super::*;

const STORY: &str = r#"<process-story title="Pack"><activity id="a1" actors="Packer"/></process-story>"#;

/// A directory of components of this test, removed after it.
struct Components(PathBuf);

impl Components {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-story-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, path: &str, text: &[u8]) {
        let file = self.0.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn sets(&self, names: &[&str]) -> LoadedSets {
        LoadedSets::at(names.iter().map(|name| ((*name).to_string(), self.0.join(name))))
    }
}

impl Drop for Components {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_stories_of_a_loaded_component_are_read_by_their_names() {
    let disk = Components::new("names");
    disk.write("site/hemp/story/Pack.xml", STORY.as_bytes());
    disk.write("site/hemp/story/Pack.xml.bak", STORY.as_bytes());
    disk.write("site/hemp/story/old/Ship.xml", STORY.as_bytes());
    disk.write("site/hemp/outline/Bench.xml", b"<screen-outline/>");
    disk.write("site/hemp/actors.xml", b"<actors/>");
    disk.write("bare/component.xml", b"<component/>");
    let sets = disk.sets(&["site", "bare"]);
    assert_eq!(sets.components(), ["site"], "a component with no hemp/ has no set");
    assert_eq!(sets.stories("site"), ["story/Pack.xml"]);
    assert_eq!(sets.story("site", "Pack"), Some("story/Pack.xml"));
    assert_eq!(sets.read("site", "story/Pack.xml").unwrap().as_deref(), Some(STORY));
    assert!(sets.read("site", "actors.xml").unwrap().is_some());
    // a name is a story's, not a path; and only stories and actors are read
    for name in ["story/Pack", "Pack.xml", "Bench", ""] {
        assert_eq!(sets.story("site", name), None, "{name}");
    }
    assert_eq!(sets.story("other", "Pack"), None);
    assert_eq!(sets.read("site", "outline/Bench.xml"), Ok(None));
}

#[test]
fn a_file_too_large_or_no_text_is_a_problem_said_without_its_place() {
    let disk = Components::new("problems");
    let limit = usize::try_from(MAX_FILE_BYTES).unwrap();
    disk.write("site/hemp/story/Full.xml", &vec![b' '; limit]);
    disk.write("site/hemp/story/Large.xml", &vec![b' '; limit + 1]);
    disk.write("site/hemp/story/Latin.xml", b"<process-story title=\"Caf\xe9\"/>");
    let sets = disk.sets(&["site"]);
    let read = |name: &str| sets.read("site", &format!("story/{name}.xml"));
    assert_eq!(read("Full").unwrap().map(|text| text.len()), Some(limit));
    assert_eq!(read("Large").unwrap_err(), "the file is larger than 256 KB");
    assert_eq!(read("Latin").unwrap_err(), "the file is not UTF-8 text");
    assert_eq!(sets.text("site", "story/Large.xml"), None);
}

/// The files of a binary: paths under the mount and their texts.
struct Packed(Vec<(&'static str, &'static str)>);

impl vfs::Overlay for Packed {
    fn read(&self, path: &str) -> io::Result<Option<Vec<u8>>> {
        let found = self.0.iter().find(|(name, _)| *name == path);
        Ok(found.map(|(_, text)| text.as_bytes().to_vec()))
    }

    fn is_file(&self, path: &str) -> bool {
        self.0.iter().any(|(name, _)| *name == path)
    }

    fn is_dir(&self, path: &str) -> bool {
        path.is_empty() || self.0.iter().any(|(name, _)| name.starts_with(&format!("{path}/")))
    }

    fn children(&self, dir: &str) -> Vec<(String, bool)> {
        let within = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let mut children: Vec<(String, bool)> = self
            .0
            .iter()
            .filter_map(|(name, _)| name.strip_prefix(&within))
            .map(|rest| match rest.split_once('/') {
                Some((first, _)) => (first.to_string(), true),
                None => (rest.to_string(), false),
            })
            .collect();
        children.dedup();
        children
    }
}

#[test]
fn a_set_built_into_the_binary_is_read_as_one_on_disk() {
    let disk = Components::new("packed");
    vfs::mount(&disk.0, Arc::new(Packed(vec![("site/hemp/story/Pack.xml", STORY)])));
    let sets = disk.sets(&["site", "bare"]);
    assert_eq!(sets.components(), ["site"]);
    assert_eq!(sets.stories("site"), ["story/Pack.xml"]);
    assert_eq!(sets.read("site", "story/Pack.xml").unwrap().as_deref(), Some(STORY));
    vfs::unmount(&disk.0);
}
