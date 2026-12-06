use std::collections::HashMap;

use super::*;

/// Files in memory, with a write that fails (as a save the loop check refuses), and a later save that lands while the
/// change set runs.
#[derive(Default)]
struct Memory {
    files: HashMap<String, Vec<u8>>,
    /// The path whose write fails.
    fail: Option<String>,
    /// When the failing write happens: another user's save of this path with these bytes, just before.
    later_save: Option<(String, Vec<u8>)>,
    put_back: Vec<(String, bool)>,
    /// What each `finish` found written: the files of the set as they were then.
    finished: Vec<Vec<Option<String>>>,
}

impl Disk for Memory {
    fn current(&self, _root_id: &str, relative: &str) -> Result<Option<Vec<u8>>, LibError> {
        Ok(self.files.get(relative).cloned())
    }

    fn write(&mut self, change: &FileChange, _problems: &mut Vec<Json>) -> Result<(Option<String>, bool), LibError> {
        if self.fail.as_deref() == Some(change.relative.as_str()) {
            if let Some((path, bytes)) = self.later_save.take() {
                self.files.insert(path, bytes);
            }
            return Err(LibError::new("the detailed stories would loop"));
        }
        match &change.text {
            Some(text) => {
                self.files.insert(change.relative.clone(), text.as_bytes().to_vec());
                Ok((Some(sha256(text.as_bytes())), false))
            }
            None => {
                self.files.remove(&change.relative);
                Ok((None, false))
            }
        }
    }

    fn put_back(&mut self, file: &Written, removal: bool) -> Result<(), LibError> {
        match &file.before {
            Some(bytes) => self.files.insert(file.relative.clone(), bytes.clone()),
            None => self.files.remove(&file.relative),
        };
        self.put_back.push((file.relative.clone(), removal));
        Ok(())
    }

    fn finish(&mut self, changes: &[FileChange], problems: &mut Vec<Json>) {
        self.finished
            .push(changes.iter().map(|change| text(self, &change.relative)).collect());
        problems.push(json!({"message": "checked once the set is written"}));
    }
}

fn disk(files: &[(&str, &str)]) -> Memory {
    Memory {
        files: files
            .iter()
            .map(|(path, text)| (path.to_string(), text.as_bytes().to_vec()))
            .collect(),
        ..Memory::default()
    }
}

fn hash(text: &str) -> String {
    sha256(text.as_bytes())
}

fn text(disk: &Memory, path: &str) -> Option<String> {
    disk.files
        .get(path)
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
}

/// A rename's change set: the other file's link rewritten, the new file made, the old one removed.
fn rename() -> Vec<FileChange> {
    vec![
        FileChange::update("r", "outline/Pack.xml", &hash("<old link/>"), "<new link/>".into()),
        FileChange::create("r", "story/New.xml", "<new story/>".into()),
        FileChange::remove(
            "r",
            "story/Old.xml",
            &hash("<old story/>"),
            Some("story/New.xml".into()),
        ),
    ]
}

#[test]
fn a_change_set_writes_every_file_the_removals_last() {
    let mut memory = disk(&[("outline/Pack.xml", "<old link/>"), ("story/Old.xml", "<old story/>")]);
    let outcome = run(&mut memory, &rename()).unwrap();
    assert_eq!(outcome.saved.len(), 3);
    assert_eq!(outcome.saved[2]["removed"], json!(true));
    assert_eq!(text(&memory, "outline/Pack.xml").as_deref(), Some("<new link/>"));
    assert_eq!(text(&memory, "story/New.xml").as_deref(), Some("<new story/>"));
    assert_eq!(text(&memory, "story/Old.xml"), None);
}

#[test]
fn the_set_is_checked_once_after_its_last_file_is_written() {
    let mut memory = disk(&[("outline/Pack.xml", "<old link/>"), ("story/Old.xml", "<old story/>")]);
    let outcome = run(&mut memory, &rename()).unwrap();
    // every file as the set left it, so a link checked there sees the tag or actor a later file added
    assert_eq!(
        memory.finished,
        [vec![
            Some("<new link/>".to_string()),
            Some("<new story/>".to_string()),
            None
        ]]
    );
    assert_eq!(
        outcome.problems,
        [json!({"message": "checked once the set is written"})]
    );
}

#[test]
fn a_failure_midway_puts_back_the_files_written_before_it() {
    let before = disk(&[("outline/Pack.xml", "<old link/>"), ("story/Old.xml", "<old story/>")]);
    let mut memory = disk(&[("outline/Pack.xml", "<old link/>"), ("story/Old.xml", "<old story/>")]);
    memory.fail = Some("story/New.xml".into());
    let err = run(&mut memory, &rename()).unwrap_err().to_string();
    assert!(
        err.starts_with("story/New.xml: the detailed stories would loop; nothing was written"),
        "{err}"
    );
    assert_eq!(memory.files, before.files, "nothing of the operation stays");
    assert_eq!(memory.put_back, [("outline/Pack.xml".to_string(), false)]);
    assert!(memory.finished.is_empty(), "a set put back is not checked");
}

#[test]
fn a_removal_that_fails_after_the_writes_puts_them_back_and_a_later_save_is_left() {
    let mut memory = disk(&[("outline/Pack.xml", "<old link/>"), ("story/Old.xml", "<old story/>")]);
    memory.fail = Some("story/Old.xml".into());
    // another user saves the rewritten outline while the change set runs: theirs is not clobbered
    memory.later_save = Some(("outline/Pack.xml".into(), b"<their edit/>".to_vec()));
    let err = run(&mut memory, &rename()).unwrap_err().to_string();
    assert!(
        err.contains("and outline/Pack.xml was not put back: it changed since this operation wrote it"),
        "{err}"
    );
    assert_eq!(text(&memory, "outline/Pack.xml").as_deref(), Some("<their edit/>"));
    assert_eq!(text(&memory, "story/New.xml"), None, "the new file is taken away");
    assert_eq!(text(&memory, "story/Old.xml").as_deref(), Some("<old story/>"));
    assert_eq!(memory.put_back, [("story/New.xml".to_string(), false)]);
}

#[test]
fn a_file_changed_since_it_was_read_refuses_the_whole_set() {
    let mut memory = disk(&[("outline/Pack.xml", "<edited/>"), ("story/Old.xml", "<old story/>")]);
    let err = run(&mut memory, &rename()).unwrap_err().to_string();
    assert!(err.contains("outline/Pack.xml changed since it was read"), "{err}");
    assert_eq!(text(&memory, "story/New.xml"), None);
    let mut there = disk(&[
        ("outline/Pack.xml", "<old link/>"),
        ("story/Old.xml", "<old story/>"),
        ("story/New.xml", "x"),
    ]);
    assert!(run(&mut there, &rename())
        .unwrap_err()
        .to_string()
        .contains("there already"));
    let twice = vec![
        FileChange::create("r", "a.xml", "1".into()),
        FileChange::create("r", "a.xml", "2".into()),
    ];
    assert!(run(&mut disk(&[]), &twice).unwrap_err().to_string().contains("twice"));
}
