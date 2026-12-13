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

//! Canvas outlines at the widths of section 6 (72, 100, 120, 153, 180, 240), the frame, and the layout rules of 1.3.

use std::collections::BTreeMap;

use moqui_tui::{
    dotted_label, frame, frame_with, label_column_width, outline, Breakpoints, ScreenModel, WidthClass,
    GALLERY_DETAIL_JSON, GALLERY_LIST_JSON,
};

fn model(json: &str) -> ScreenModel {
    ScreenModel::from_json(json).unwrap_or_else(|err| panic!("{err}: {json}"))
}

fn screen(nodes: &str) -> ScreenModel {
    model(&format!(
        r#"{{"v":1,"screen":{{"path":"/t","title":"T"}},"c":[{nodes}]}}"#
    ))
}

#[test]
fn gallery_list_outline() {
    assert_eq!(
        outline(&model(GALLERY_LIST_JSON), 100),
        "\
class=sm canvas=100
form EnumFind
  field Type beside label=11 value=21
  field Description beside label=11 value=32
  buttons find
list EnumList scroll=false rows=20
  col Identifier w=10
  col Description w=45
  col Code w=15
  col Note w=11
inline openDetail
"
    );
    let narrow = outline(&model(GALLERY_LIST_JSON), 72);
    assert!(narrow.starts_with("class=xs canvas=72\n"), "{narrow}");
    // A form of 40 columns or more keeps label and value on one line on a narrow terminal too (MR-Upgrade 5.6).
    assert!(narrow.contains("field Type beside label=11"), "{narrow}");
    let narrower = outline(&model(GALLERY_LIST_JSON), 39);
    assert!(narrower.contains("field Type above label=0"), "{narrower}");
    assert!(narrow.contains("list EnumList scroll=true"), "{narrow}");
    for width in [120, 153, 180, 240] {
        let wide = outline(&model(GALLERY_LIST_JSON), width);
        assert!(wide.contains("list EnumList scroll=false"), "{wide}");
    }
    assert!(outline(&model(GALLERY_LIST_JSON), 240).starts_with("class=xl"));
}

#[test]
fn detail_boxes_sit_side_by_side_from_md_and_stack_below() {
    let detail = model(GALLERY_DETAIL_JSON);
    let wide = outline(&detail, 153);
    assert!(wide.contains("row\ncol x=0 w=76\n  box Record w=76"), "{wide}");
    assert!(wide.contains("col x=77 w=76\n  box Type w=76"), "{wide}");
    // Labels pad to the longest title of their box, capped at 24.
    assert!(wide.contains("field Enum ID beside label=24"), "{wide}");
    assert!(wide.contains("field Code beside label=6"), "{wide}");
    let at_120 = outline(&detail, 120);
    assert!(at_120.contains("col x=60 w=60"), "{at_120}");
    let narrow = outline(&detail, 100);
    assert!(narrow.starts_with("class=sm canvas=100\nbox Record w=100"), "{narrow}");
    assert!(!narrow.contains("row\n"), "{narrow}");
    assert!(narrow.contains("label=18"), "{narrow}");
}

#[test]
fn the_drawer_docks_while_the_canvas_left_is_still_md() {
    assert_eq!((frame(100).drawer, frame(100).class), (0, WidthClass::Sm));
    let wide = frame(180);
    assert_eq!((wide.drawer, wide.canvas, wide.class), (26, 154, WidthClass::Md));
    assert_eq!(frame(146).drawer, 26);
    assert_eq!(frame(146).class, WidthClass::Md);
    assert_eq!(frame(145).drawer, 0);
    // F9 shows it at any width, or hides it.
    let bp = Breakpoints::default();
    assert_eq!(frame_with(100, &bp, Some(true)).drawer, 26);
    assert_eq!(frame_with(180, &bp, Some(false)).drawer, 0);
    // A theme's breakpoints move the line.
    let (themed, skipped) = Breakpoints::with(&BTreeMap::from([("md".to_string(), 100), ("drawer".to_string(), 30)]));
    assert!(skipped.is_empty());
    assert_eq!(frame_with(130, &themed, None).drawer, 30);
    assert_eq!(frame_with(130, &themed, None).class, WidthClass::Md);
}

#[test]
fn labels_pad_with_spaced_dot_leaders_and_sit_above_on_xs() {
    assert_eq!(label_column_width(&["Type", "Description"], WidthClass::Sm), 11);
    assert_eq!(label_column_width(&["Type", "Description"], WidthClass::Xs), 0);
    assert_eq!(dotted_label("Type", 11), "Type . . . ");
    assert_eq!(dotted_label("Order ID", 11), "Order ID . ");
    assert_eq!(dotted_label("Type", 0), "Type");
}

/// A wide form gives a long label up to a third of its width (it was cut at 24); a drop-down whose options come from
/// the server as it opens is as wide as a text line (it was 14).
#[test]
fn a_wide_form_keeps_a_long_label_and_a_searched_drop_down_has_a_text_lines_width() {
    let form = screen(
        r#"{"t":"form","id":"F","name":"F","c":[
            {"t":"field","id":"F.extends","name":"extends","title":"Extends (components, comma separated)","w":{"kind":"textLine","value":""}},
            {"t":"field","id":"F.service","name":"service","title":"Service","w":{"kind":"dropDown","value":"","optionsUrl":"/t/services","serverSearch":true}}]}"#,
    );
    let wide = outline(&form, 200);
    assert!(
        wide.contains("field Extends (components, comma separated) beside label=37"),
        "{wide}"
    );
    assert!(wide.contains("field Service beside label=37 value=34"), "{wide}");
    // a value among none of its options (a file it was opened with) shows whole
    let picked = screen(
        r#"{"t":"form","id":"G","name":"G","c":[
            {"t":"field","id":"G.path","name":"path","title":"Go to file","w":{"kind":"dropDown","value":"service/tuitest/TuitestServices.xml","options":[{"value":"a.xml","label":"a.xml"}]}}]}"#,
    );
    assert!(outline(&picked, 200).contains("value=39"), "{}", outline(&picked, 200));
    let narrow = outline(&form, 100);
    assert!(narrow.contains("beside label=18"), "{narrow}");
}

#[test]
fn row_columns_past_twelve_spans_wrap_and_a_narrow_column_takes_its_own_line() {
    let cols: Vec<String> = (0..4)
        .map(|index| {
            format!(
                r#"{{"t":"col","id":"c{index}","md":"6","c":[{{"t":"text","id":"t{index}","text":"Col{index}"}}]}}"#
            )
        })
        .collect();
    let grid = screen(&format!(r#"{{"t":"row","id":"r","c":[{}]}}"#, cols.join(",")));
    assert_eq!(
        outline(&grid, 154),
        "\
class=md canvas=154
row
col x=0 w=76
  text Col0
col x=77 w=76
  text Col1
row
col x=0 w=76
  text Col2
col x=77 w=76
  text Col3
"
    );
    // A 2-of-12 column at 154 is 25 wide, under the 40 minimum: it takes a line of its own where it stands, between the
    // others.
    let narrow = screen(
        r#"{"t":"row","id":"r","c":[
            {"t":"col","id":"a","md":"5","c":[{"t":"text","id":"a1","text":"A"}]},
            {"t":"col","id":"b","md":"2","c":[{"t":"text","id":"b1","text":"B"}]},
            {"t":"col","id":"c","md":"5","c":[{"t":"text","id":"c1","text":"C"}]}]}"#,
    );
    assert_eq!(outline(&narrow, 154), "class=md canvas=154\ntext A\ntext B\ntext C\n");
    // A label column before its value column (FindSupplier's "Current Search String") stays above the value, and the
    // wide columns after a narrow one stay a row.
    let label_first = screen(
        r#"{"t":"row","id":"r","c":[
            {"t":"col","id":"a","md":"2","c":[{"t":"text","id":"a1","text":"Label"}]},
            {"t":"col","id":"b","md":"5","c":[{"t":"text","id":"b1","text":"Value"}]},
            {"t":"col","id":"c","md":"5","c":[{"t":"text","id":"c1","text":"More"}]}]}"#,
    );
    assert_eq!(
        outline(&label_first, 154),
        "class=md canvas=154\ntext Label\nrow\ncol x=0 w=63\n  text Value\ncol x=64 w=63\n  text More\n"
    );
}

#[test]
fn field_row_cells_stay_side_by_side_while_each_has_its_label_and_24_columns() {
    let form = screen(
        r#"{"t":"form","id":"F","name":"F","c":[{"t":"row","id":"F.l0","c":[
            {"t":"field","id":"F.a","name":"a","title":"First name of person","w":{"kind":"textLine","value":""}},
            {"t":"field","id":"F.b","name":"b","title":"Second","w":{"kind":"textLine","value":""}}]},
            {"t":"row","id":"F.actions","c":[
                {"t":"field","id":"F.save","name":"save","title":"Save","w":{"kind":"submit","text":"Save"}},
                {"t":"field","id":"F.hidden","name":"applyToAll","title":"Apply To All","w":{"kind":"hidden","value":"N"}}]},
            {"t":"row","id":"F.more","c":[
                {"t":"field","id":"F.reset","name":"reset","title":"Reset","w":{"kind":"reset","text":"Reset"}},
                {"t":"field","id":"F.active","name":"active","title":"Active","w":{"kind":"check","value":"N","options":[{"value":"Y","label":"Active"}]}}]}]}"#,
    );
    // Each cell needs its label (20), the ` : ` and 24 columns: 47, so two fit at 120 and not at 90.
    let wide = outline(&form, 120);
    assert!(wide.contains("cells First name of person@0 Second@60"), "{wide}");
    assert!(wide.contains("buttons F.save F.reset"), "{wide}");
    assert!(wide.contains("field Active beside"), "{wide}");
    assert!(
        !wide.contains("Apply To All") && !wide.contains("cells Save") && !wide.contains("cells Reset"),
        "{wide}"
    );
    let narrow = outline(&form, 90);
    assert!(narrow.contains("field First name of person beside"), "{narrow}");
    assert!(narrow.contains("field Second beside"), "{narrow}");
    assert!(narrow.contains("buttons F.save F.reset"), "{narrow}");
    assert!(!narrow.contains("Apply To All"), "{narrow}");
}

#[test]
fn a_panel_and_a_split_stack_below_md() {
    let nodes = r#"{"t":"panel","id":"P","c":[
            {"t":"region","id":"P.left","name":"left","size":200,"c":[{"t":"text","id":"l","text":"side"}]},
            {"t":"region","id":"P.center","name":"center","c":[{"t":"text","id":"m","text":"main"}]}]},
        {"t":"split","id":"S","sideWidth":240,"c":[
            {"t":"region","id":"S.side","name":"side","c":[{"t":"text","id":"s","text":"list"}]},
            {"t":"region","id":"S.main","name":"main","c":[{"t":"text","id":"r","text":"record"}]}]}"#;
    let wide = outline(&screen(nodes), 160);
    assert!(wide.contains("col x=0 w=25\n  text side"), "{wide}");
    assert!(wide.contains("col x=0 w=30\n  text list"), "{wide}");
    assert!(wide.contains("col x=31 w=129\n  text record"), "{wide}");
    let narrow = outline(&screen(nodes), 90);
    assert_eq!(
        narrow,
        "class=sm canvas=90\ntext side\ntext main\ntext list\ntext record\n"
    );
}

/// Stacked, a split whose select parameter has a value (a file open in the Workspace) shows that record first and the
/// list to pick another after it; side by side nothing moves.
#[test]
fn a_stacked_split_with_a_selection_puts_the_main_pane_first() {
    let nodes = r#"{"t":"split","id":"S","selectParameter":"path","selected":true,"c":[
            {"t":"region","id":"S.side","name":"side","c":[{"t":"text","id":"s","text":"list"}]},
            {"t":"region","id":"S.main","name":"main","c":[{"t":"text","id":"r","text":"record"}]}]}"#;
    assert_eq!(
        outline(&screen(nodes), 90),
        "class=sm canvas=90\ntext record\ntext list\n"
    );
    assert!(outline(&screen(nodes), 160).contains("col x=0 w=35\n  text list"));
}

#[test]
fn a_box_toolbar_and_buttons_are_their_own_lines() {
    let nodes = r#"{"t":"box","id":"B","title":"Order","c":[
        {"t":"region","id":"B.toolbar","name":"toolbar","c":[{"t":"link","id":"ship","text":"Ship","url":"/ship"}]},
        {"t":"text","id":"b","text":"body"}]}"#;
    let text = outline(&screen(nodes), 100);
    assert_eq!(
        text,
        "class=sm canvas=100\nbox Order w=100\n  toolbar ship\n  text body\n"
    );
}

/// A run of buttons wider than the canvas wraps onto more lines, as many to a line as fit (AppList at 120 columns).
#[test]
fn a_row_of_buttons_wraps() {
    let links: Vec<String> = (0..8)
        .map(|n| {
            format!(r#"{{"t":"link","id":"app{n}","text":"Application Number {n}","kind":"anchor-button","url":"/apps/a{n}"}}"#)
        })
        .collect();
    let model = screen(&links.join(","));
    let wide = outline(&model, 240);
    assert_eq!(wide.matches("inline ").count(), 1, "{wide}");
    // Each button is `[ Application Number n ]`, 26 columns, 28 with the gap: four to a line at 120.
    let narrow = outline(&model, 120);
    assert_eq!(narrow.matches("inline ").count(), 2, "{narrow}");
    assert!(narrow.contains("inline app0 app1 app2 app3\ninline app4"), "{narrow}");
}

/// A section is a grouping, not a block: in a row container (`style="row"`) the buttons of its sections (a section-iterate
/// of tabs, one link in a section per iteration, as Product 360's) flow on one line; elsewhere each section is its own.
#[test]
fn the_sections_of_a_row_container_flow_on_its_line() {
    let tabs = |row: &str| {
        let sections: Vec<String> = ["Summary", "Prices", "Stock"]
            .iter()
            .map(|name| {
                format!(
                    r#"{{"t":"section","id":"Tab.{name}","name":"ProductTabActive","c":[
                        {{"t":"link","id":"tab{name}","text":"{name}","kind":"anchor-button","url":"/p/{name}"}}]}}"#
                )
            })
            .collect();
        screen(&format!(
            r#"{{"t":"container","id":"ProductTabs"{row},"c":[
                {{"t":"section","id":"ProductTab","name":"ProductTab","iterate":true,"c":[{}]}}]}}"#,
            sections.join(",")
        ))
    };
    let row = outline(&tabs(r#","row":true"#), 120);
    assert_eq!(
        row, "class=md canvas=120\ninline tabSummary tabPrices tabStock\n",
        "{row}"
    );
    let stacked = outline(&tabs(""), 120);
    assert_eq!(stacked.matches("inline ").count(), 3, "{stacked}");
}

/// A form field whose widget is a link carries the field's title (`label`): it is a line of the form with that label in
/// the label column and the link as its value, not one of the buttons under the form.
#[test]
fn a_fields_link_keeps_the_fields_label() {
    let form = screen(
        r#"{"t":"form","id":"F","name":"F","c":[
            {"t":"link","id":"F.target","text":"Lathe 3","url":"/asset?id=L3","kind":"anchor","label":"Equipment or facility"},
            {"t":"field","id":"F.by","name":"by","title":"Reported by","w":{"kind":"display","text":"Joe"}},
            {"t":"link","id":"F.other","text":"Other","url":"/other"}]}"#,
    );
    assert_eq!(
        outline(&form, 100),
        "class=sm canvas=100\nform F\n  link Equipment or facility beside label=18 -> F.target\n  field Reported by beside label=18 value=3\n  buttons F.other\n"
    );
}

/// Round 2 terminal fixes: a box's toolbar wider than the box wraps inside it (Pack Shipment's at 132 columns, in a
/// half-width box), each line of it a toolbar line.
#[test]
fn a_box_toolbar_wraps_inside_a_narrow_box() {
    let links: Vec<String> = (0..6)
        .map(|n| format!(r#"{{"t":"link","id":"act{n}","text":"Action {n}","kind":"button","url":"/a{n}"}}"#))
        .collect();
    let boxes = format!(
        r#"{{"t":"box","id":"A","title":"Pack","c":[{{"t":"region","id":"A.toolbar","name":"toolbar","c":[{}]}},
            {{"t":"text","id":"a","text":"body"}}]}},
           {{"t":"box","id":"B","title":"Other","c":[{{"t":"text","id":"b","text":"other"}}]}}"#,
        links.join(",")
    );
    let half = outline(&screen(&boxes), 132);
    // two boxes of 65: each button is `[ Action n ]`, 12 columns, 14 with the gap, so four to a line of 61
    assert!(
        half.contains("toolbar act0 act1 act2 act3\n    toolbar act4 act5"),
        "{half}"
    );
    let whole = outline(&screen(&boxes), 240);
    assert!(whole.contains("toolbar act0 act1 act2 act3 act4 act5\n"), "{whole}");
}

/// Round 2 terminal fixes: a field row of a title, label widgets and untitled inputs (Marble's phone row) is one line
/// where it fits, the title in the label column; where it does not, it wraps with each label widget beside its input.
#[test]
fn a_field_row_of_labels_and_untitled_inputs_is_one_line() {
    let phone = screen(
        r#"{"t":"form","id":"F","name":"F","c":[
            {"t":"field","id":"F.name","name":"name","title":"To Name","w":{"kind":"textLine","value":""}},
            {"t":"row","id":"F.l0","c":[{"t":"text","id":"F.l0.title","text":"Phone:"},
            {"t":"field","id":"F.cl","name":"countryCode","title":"","w":{"kind":"label","text":"+"}},
            {"t":"field","id":"F.cc","name":"countryCode","title":"","w":{"kind":"textLine","value":"1","size":4}},
            {"t":"field","id":"F.al","name":"areaCode","title":"","w":{"kind":"label","text":"-"}},
            {"t":"field","id":"F.ac","name":"areaCode","title":"","w":{"kind":"textLine","value":"","size":4}},
            {"t":"field","id":"F.nl","name":"contactNumber","title":"","w":{"kind":"label","text":"-"}},
            {"t":"field","id":"F.cn","name":"contactNumber","title":"","w":{"kind":"textLine","value":"","size":12}},
            {"t":"field","id":"F.id","name":"contactMechId","title":"","w":{"kind":"hidden","value":"9"}}]}]}"#,
    );
    let wide = outline(&phone, 100);
    assert!(
        wide.contains(
            "parts label:Phone@0 field:F.cl@11 field:F.cc@13 field:F.al@20 field:F.ac@22 field:F.nl@29 field:F.cn@31"
        ),
        "{wide}"
    );
    let narrow = outline(&phone, 40);
    assert!(
        narrow.contains("parts label:Phone@0 field:F.cl@11 field:F.cc@13 field:F.al@20 field:F.ac@22\n"),
        "{narrow}"
    );
    assert!(narrow.contains("parts field:F.nl@11 field:F.cn@13\n"), "{narrow}");
}

/// A row that is one field's widgets (an input and a label widget beside it, Gallery's Task: `Pick . . : [4] of 4 · scan
/// or type`) takes the field's title once, in the form's label column, its parts untitled, rather than each widget
/// labelled with the title on its own.
#[test]
fn one_fields_widgets_are_one_line_under_its_title() {
    let pick = screen(
        r#"{"t":"form","id":"F","name":"F","c":[
            {"t":"field","id":"F.loc","name":"locationId","title":"Location","w":{"kind":"display","text":"A-03-12"}},
            {"t":"row","id":"F.l0","c":[
            {"t":"field","id":"F.scan","name":"scanInput","title":"Pick","w":{"kind":"textLine","value":"4","size":10}},
            {"t":"field","id":"F.scanl","name":"scanInput","title":"Pick","w":{"kind":"label","text":"of 4 · scan or type"}}]}]}"#,
    );
    let laid = outline(&pick, 120);
    assert!(laid.contains("parts label:Pick@0 field:F.scan@"), "{laid}");
    assert!(
        !laid.contains("beside label=4"),
        "neither widget labelled with the title on its own: {laid}"
    );
}

/// The cards of a `section-iterate` in a dashboard (Gallery's Landing: one card, then a card per enumeration type) take
/// their places in the dashboard's rows, four to a row at 120 columns, rather than stacking in one column as a single
/// cell.
#[test]
fn a_dashboards_iterated_cards_flow_in_its_rows() {
    let cards: Vec<String> = (1..=5)
        .map(|n| format!(r#"{{"t":"numberCard","id":"C{n}","title":"Type {n}","value":"{n}","url":"/t?n={n}"}}"#))
        .collect();
    let landing = screen(&format!(
        r#"{{"t":"dashboard","id":"D","c":[
            {{"t":"numberCard","id":"All","title":"All","value":"15","url":"/t"}},
            {{"t":"section","id":"S","name":"S","iterate":true,"c":[{}]}}]}}"#,
        cards.join(",")
    ));
    let laid = outline(&landing, 120);
    assert_eq!(laid.matches("row\n").count(), 2, "{laid}");
    assert_eq!(laid.matches("col x=").count(), 6, "{laid}");
    assert!(laid.contains("col x=90 "), "a fourth card on the first row: {laid}");
}
