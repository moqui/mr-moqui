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

/// What stood between two blocks is taken out, and they are not read as one: only what tells them apart is written otherwise.
#[test]
fn two_blocks_that_come_beside_each_other_keep_all_but_their_marks() {
    let front = "---\ntitle: Plan\n---\n\n| a | b |\n|:--|--:|\n| 1 | 2 |\n\nSee [it][ref],\nwrapped.\n\n[ref]: /x \"Its title\"\n\n";
    let lists = format!(
        "{front}- a [t](/t \"T\"),\n  wrapped\n- b\n\nBetween.\n\n- c [u](/u \"U\"),\n  wrapped\n- d\n\nThe end.\n"
    );
    let expected = lists
        .replace("Between.\n\n", "")
        .replace("- c [u]", "* c [u]")
        .replace("- d", "* d");
    // as a document writes the two lists
    let less = |text: &str| text.replace("Between.\n\n- c", "* c").replace("- d", "* d");
    assert_eq!(after(&lists, less), expected);
    let returns = |text: &str| text.replace('\n', "\r\n");
    assert_eq!(
        after(&returns(&lists), less),
        returns(&expected),
        "with the line ends of its file"
    );
    // code by its indent would be of the list before it
    let code = format!("{front}- a [t](/t \"T\")\n- b\n\nBetween.\n\n    let x = 1\n\nThe end.\n");
    assert_eq!(
        after(&code, |text| text.replace("Between.\n\n", "")),
        code.replace("Between.\n\n    let x = 1\n", "```\nlet x = 1\n```\n")
    );
}

/// An item put in or taken out changes the numbers after it, and no more of their items.
#[test]
fn the_items_after_a_new_one_keep_all_but_their_number() {
    let file = "1. one\n2. two [t](/t \"T\"),\n   wrapped\n3. three\n   * inner [u](/u \"U\")\n4. four\n";
    assert_eq!(
        after(file, |text| text
            .replace("2. two", "2. new\n3. two")
            .replace("3. three", "4. three")
            .replace("4. four", "5. four")),
        file.replace("4. four", "5. four")
            .replace("3. three", "4. three")
            .replace("2. two", "2. new\n3. two")
    );
    assert_eq!(
        after(file, |text| text
            .replace("1. one\n", "")
            .replace("2. two", "1. two")
            .replace("3. three", "2. three")
            .replace("4. four", "3. four")),
        file.replace("1. one\n", "")
            .replace("2. two", "1. two")
            .replace("3. three", "2. three")
            .replace("4. four", "3. four")
    );
    // one that has the same number everywhere has it still
    let same = "1. one\n1. two [t](/t \"T\")\n1. three\n";
    assert_eq!(
        after(same, |text| text.replace("3. three", "3. three, more")),
        same.replace("three", "three, more")
    );
    // a number of one more digit moves what is under its item
    let nine: String =
        (1..=9).map(|at| format!("{at}. item {at}\n")).collect::<String>() + "   * under [t](/t \"T\")\n";
    let more = after(&nine, |text| {
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        lines.insert(0, "1. new".to_string());
        for (at, line) in lines.iter_mut().enumerate().skip(1).take(9) {
            *line = format!("{}. {}", at + 1, line.split_once(". ").unwrap().1);
        }
        lines[10] = format!(" {}", lines[10]);
        lines.join("\n") + "\n"
    });
    assert!(
        more.contains("10. item 9\n") && more.contains("* under [t](/t \"T\")\n"),
        "{more}"
    );
}

#[test]
fn a_list_in_a_quote_and_one_beside_another_keep_their_lines() {
    let quote = "> * one [t](/t \"T\"),\n>   wrapped\n> * two\n>\n> Said [so](/s \"S\").\n";
    assert_eq!(after(quote, |text| text.replace("two", "2")), quote.replace("two", "2"));
    let beside = "- a\n- b\n\n* c [t](/t \"T\"),\n  wrapped\n* d\n";
    assert_eq!(
        after(beside, |text| text.replace("* d", "* 4")),
        beside.replace("* d", "* 4")
    );
    assert_eq!(
        after(beside, |text| text.replace("- b", "- 2")),
        beside.replace("- b", "- 2")
    );
    // an item with an empty line before it has that still
    let loose = "* one\n\n* two\n\n* three\n";
    assert_eq!(after(loose, |text| text.replace("two", "2")), loose.replace("two", "2"));
}

#[test]
fn a_word_changed_in_the_head_of_a_table_leaves_its_alignment() {
    let table = "| Name | Count |\n|:-----|------:|\n| a    |     1 |\n";
    assert_eq!(
        after(table, |text| text.replace("Count", "Number")),
        "| Name | Number |\n|:-----|------:|\n| a    |     1 |\n"
    );
    // its first and its last row changed, and there is another block
    let table = "| Name | Count |\n|:-----|------:|\n| a    |     1 |\n| b    |     2 |\n";
    assert_eq!(
        after(table, |text| text.replace("Name", "Who").replace("| 2 |", "| 3 |")
            + "\nMore.\n"),
        "| Who | Count |\n|:-----|------:|\n| a    |     1 |\n| b | 3 |\n\nMore.\n"
    );
}

#[test]
fn html_in_an_item_with_an_indent_of_its_own_leaves_the_item_its_marks() {
    let list = "* one [t](/t \"T\"),\n  wrapped\n\n   <tr>\n    <td>x</td>\n  </tr>\n";
    let expected = "* one [t](/t \"T\"),\n  wrapped\n\n  <tr>\n    <td>y</td>\n  </tr>\n";
    assert_eq!(after(list, |text| text.replace("<td>x", "<td>y")), expected);
}
