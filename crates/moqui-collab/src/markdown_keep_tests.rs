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

/// A page as people and other programs write them, with much that a document writes otherwise or does not hold.
const FILE: &str = "---\ntitle: A plan\ntags: [a, b]\n---\n\nThe plan\n========\n\nWrapped here,\nand there. See [it][ref] and [that](/x \"A title\").\n\n\n\
    [ref]: https://example.com/ \"Ref\"\n\n* one\n* two\n    * inner\n* three\n\n1) first\n2) second\n\n| Name | Count |\n|:-----|------:|\n| a    |     1 |\n| b    |     2 |\n\n\
    <!-- a note\n     of two lines -->\n\n***\n\n__Bold__ and _slanted_ text.\\\nA hard break.\n\n~~~js\nlet a = 1\n~~~\n\nThe end.\n";

/// The file once `change` is made in its document.
fn after(file: &str, change: impl Fn(&str) -> String) -> String {
    let said = normal(file);
    let changed = change(&said);
    assert_ne!(changed, said, "the change is one");
    let out = as_written(file, &changed);
    assert_eq!(normal(&out), normal(&changed), "it says what the document says");
    out
}

#[test]
fn a_change_of_one_block_leaves_the_others_as_the_file_has_them() {
    assert_eq!(as_written(FILE, &normal(FILE)), FILE, "no change is no change");
    let replaced = |from: &str, to: &str| after(FILE, |text| text.replace(from, to));
    assert_eq!(
        replaced("The end.", "The very end."),
        FILE.replace("The end.", "The very end.")
    );
    // within a list and a table the lines beside it stay too
    assert_eq!(replaced("three", "3"), FILE.replace("three", "3"));
    let rows = replaced("| b | 2 |", "| b | 3 |");
    assert!(
        rows.contains("|:-----|------:|\n| a    |     1 |\n| b | 3 |\n"),
        "{rows}"
    );
    assert!(rows.contains("* one\n* two\n    * inner\n"), "{rows}");
    // a block put in and one taken out
    let more = replaced("The end.\n", "The end.\n\nOne more.\n");
    assert_eq!(more, format!("{FILE}\nOne more.\n"));
    let less = after(FILE, |text| text.replace("\nThe end.\n", ""));
    assert_eq!(less, FILE.replace("\nThe end.\n", ""));
    // the address of a link stays where the block before it goes
    let less = after(FILE, |text| {
        let from = text.find("Wrapped").unwrap();
        let to = text[from..].find("\n\n").unwrap() + from + 2;
        format!("{}{}", &text[..from], &text[to..])
    });
    assert!(less.contains("[ref]: https://example.com/ \"Ref\""), "{less}");
}

#[test]
fn a_file_keeps_its_line_ends() {
    let file = FILE.replace('\n', "\r\n");
    let out = after(&file, |text| text.replace("The end.\n", "The end.\n\nOne more.\n"));
    assert_eq!(out, format!("{file}\r\nOne more.\r\n"));
}

/// Lists beside each other are told apart by their marks, which the ones kept must not take from the one put in.
#[test]
fn what_does_not_read_the_same_when_kept_is_written_as_the_document_has_it() {
    let out = after("* a\n* b\n\nBetween.\n\n- c\n", |text| text.replace("Between.\n\n", ""));
    assert!(out.contains('a') && out.contains('c'), "{out}");
    let blank = after("One.\n", |_| String::new());
    assert_eq!(blank.trim(), "");
    // a space at the end that only the document has, in a block nobody changed
    assert_eq!(as_written("One.&#x20;\n\nTwo.\n", "One.\n\n2.\n"), "One.&#x20;\n\n2.\n");
    let new = after("", |_| "One.\n".to_string());
    assert_eq!(new, "One.\n");
}
