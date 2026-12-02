use super::*;

#[test]
fn the_three_forms_parse_and_others_do_not() {
    assert_eq!(parse_rgb("#fff"), Some((255, 255, 255)));
    assert_eq!(parse_rgb(" #2563eb "), Some((0x25, 0x63, 0xeb)));
    assert_eq!(parse_rgb("rgb(1, 2, 3)"), Some((1, 2, 3)));
    for text in [
        "#ffff",
        "rgba(0,0,0,.5)",
        "var(--m-text)",
        "hsl(0 0% 0%)",
        "rgb(256,0,0)",
        "",
    ] {
        assert_eq!(parse_rgb(text), None, "{text}");
    }
}

#[test]
fn black_on_white_is_21_and_a_color_on_itself_is_1() {
    assert!((contrast_ratio((0, 0, 0), (255, 255, 255)) - 21.0).abs() < 1e-9);
    assert!((contrast_ratio((200, 30, 30), (200, 30, 30)) - 1.0).abs() < 1e-9);
    // the WCAG example: #767676 on white is just over 4.5
    assert!((contrast_ratio((0x76, 0x76, 0x76), (255, 255, 255)) - 4.54).abs() < 0.01);
}
