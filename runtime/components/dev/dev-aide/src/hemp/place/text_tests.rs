use super::*;

/// `text` with the children `run` of the root put at `spot`.
fn moved(text: &str, run: &[usize], spot: Spot) -> String {
    let unit = Unit {
        parent: Vec::new(),
        run: run.to_vec(),
    };
    put(text, &unit, &spot).unwrap()
}

/// What moves is as it was written: a line indented less than its element, a CDATA section, trailing space, its tag and
/// the comment after it, each with its own line end. A blank line and a comment that stands alone stay.
#[test]
fn the_lines_of_an_item_move_as_they_are_written() {
    let text = "<r>\r\n  <a id=\"1\"/>\n\n  <!-- packing -->\n\n  <!-- hemp: site:story/A#a1 -->\n  <b id=\"2\"><text>one\nleft of it\n      <![CDATA[ two\n three ]]></text></b> <!-- checked -->  \r\n  <c id=\"3\"/>\n</r>\n";
    let down = moved(text, &[1], Spot::After(vec![2]));
    assert_eq!(
        down,
        "<r>\r\n  <a id=\"1\"/>\n\n  <!-- packing -->\n\n  <c id=\"3\"/>\n  <!-- hemp: site:story/A#a1 -->\n  <b id=\"2\"><text>one\nleft of it\n      <![CDATA[ two\n three ]]></text></b> <!-- checked -->  \r\n</r>\n"
    );
    assert_eq!(moved(&down, &[2], Spot::Before(vec![1])), text);
    // to its own place: nothing
    assert_eq!(moved(text, &[1], Spot::After(vec![0])).len(), text.len());
    assert_eq!(moved(text, &[1], Spot::Before(vec![2])), text);
}

/// At another depth the lines are indented as the ones there, and those of a CDATA section are not.
#[test]
fn an_item_at_another_depth_is_indented_as_the_ones_there() {
    let text = "<r>\n\t<a id=\"1\">\n\t\t<text>one\n\t\t\ttwo <![CDATA[\n\tthree]]></text>\n\t</a>\n\t<g>\n\t\t<a id=\"2\"/>\n\t</g>\n</r>\n";
    let unit = |parent: &[usize], index| Unit {
        parent: parent.to_vec(),
        run: vec![index],
    };
    let deeper = put(text, &unit(&[], 0), &Spot::After(vec![1, 0])).unwrap();
    assert_eq!(
        deeper,
        "<r>\n\t<g>\n\t\t<a id=\"2\"/>\n\t\t<a id=\"1\">\n\t\t\t<text>one\n\t\t\t\ttwo <![CDATA[\n\tthree]]></text>\n\t\t</a>\n\t</g>\n</r>\n"
    );
    assert_eq!(put(&deeper, &unit(&[0], 1), &Spot::Before(vec![0])).unwrap(), text);
}

/// An element left empty is written as one, and an item put in it opens it.
#[test]
fn the_last_item_leaves_an_empty_element() {
    let text = "<r>\n    <g n=\"1\">\n        <a id=\"1\"/>\n    </g>\n    <g n=\"2\"/>\n    <g n=\"3\"><!-- none yet --></g>\n</r>\n";
    let out = |parent: usize, to: usize, text: &str| {
        let unit = Unit {
            parent: vec![parent],
            run: vec![0],
        };
        put(text, &unit, &Spot::In(vec![to])).unwrap()
    };
    let second = out(0, 1, text);
    assert_eq!(
        second,
        "<r>\n    <g n=\"1\"/>\n    <g n=\"2\">\n        <a id=\"1\"/>\n    </g>\n    <g n=\"3\"><!-- none yet --></g>\n</r>\n"
    );
    assert_eq!(out(1, 0, &second), text);
    // one with a comment keeps it
    let third = out(0, 2, text);
    assert!(
        third.contains("<g n=\"3\"><!-- none yet -->\n        <a id=\"1\"/>\n    </g>"),
        "{third}"
    );
}

/// Items that share a line stay well formed, each with its own comment.
#[test]
fn items_on_one_line_move_too() {
    let text = "<r><a id=\"1\"/> <b id=\"2\"/><!-- two --> <c id=\"3\"/></r>";
    assert_eq!(
        moved(text, &[1], Spot::Before(vec![0])),
        "<r><b id=\"2\"/><!-- two --> <a id=\"1\"/> <c id=\"3\"/></r>"
    );
    let last = moved(text, &[0], Spot::After(vec![2]));
    assert_eq!(
        last,
        "<r><b id=\"2\"/><!-- two --> <c id=\"3\"/>\n    <a id=\"1\"/></r>"
    );
    let unit = Unit {
        parent: Vec::new(),
        run: vec![0, 1],
    };
    assert!(put(text, &unit, &Spot::After(vec![0])).is_err(), "inside what moves");
}
