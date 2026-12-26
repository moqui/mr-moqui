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
    // one with a comment keeps it below the item, which does not take it along
    let third = out(0, 2, text);
    assert!(
        third.contains("<g n=\"3\">\n        <a id=\"1\"/>\n<!-- none yet --></g>"),
        "{third}"
    );
    let text = text.replace("<!-- none yet -->", "\n        <!-- none yet -->\n\n    ");
    let third = out(0, 2, &text);
    assert!(
        third.contains("<g n=\"3\">\n        <a id=\"1\"/>\n        <!-- none yet -->\n\n    </g>"),
        "{third}"
    );
    assert_eq!(out(2, 0, &third), text);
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

/// The only item of an alternate flow goes right after the activity, wherever the flow is on its line, and an item that
/// was put in a flow written on one line leaves that line as it was.
#[test]
fn an_alternate_flow_on_a_shared_line_gives_its_item_up() {
    let flow = "<alternate after=\"1\"><a id=\"2\"/></alternate>";
    let unit = Unit {
        parent: vec![1],
        run: vec![0],
    };
    let out = |text: String| put(&text, &unit, &Spot::After(vec![1])).unwrap();
    for (before, after, result) in [
        (
            "<a id=\"1\"/>\n    ",
            " <a id=\"3\"/>",
            "<a id=\"1\"/>\n    <a id=\"2\"/> <a id=\"3\"/>",
        ),
        (
            "<a id=\"1\"/>",
            " <a id=\"3\"/>",
            "<a id=\"1\"/><a id=\"2\"/> <a id=\"3\"/>",
        ),
        (
            "<a id=\"1\"/> ",
            " <a id=\"3\"/>",
            "<a id=\"1\"/>\n    <a id=\"2\"/> <a id=\"3\"/>",
        ),
    ] {
        let text = format!("<r>\n    {before}{flow}{after}\n</r>\n");
        assert_eq!(out(text), format!("<r>\n    {result}\n</r>\n"));
    }
    let text = format!("<r>\n    <a id=\"1\"/>\n    {flow}\n    <a id=\"3\"/>\n</r>\n");
    let joined = put(
        &text,
        &Unit {
            parent: Vec::new(),
            run: vec![2],
        },
        &Spot::After(vec![1, 0]),
    )
    .unwrap();
    assert!(
        joined.contains("<a id=\"2\"/>\n        <a id=\"3\"/></alternate>"),
        "{joined}"
    );
    let unit = Unit {
        parent: vec![1],
        run: vec![1],
    };
    assert_eq!(put(&joined, &unit, &Spot::After(vec![1])).unwrap(), text);
}
