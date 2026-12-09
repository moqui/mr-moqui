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

fn decode(bytes: &[u8]) -> RgbaImage {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .expect("a PNG")
        .to_rgba8()
}

fn white(pixel: &Rgba<u8>) -> bool {
    pixel[0] > 230 && pixel[1] > 230 && pixel[2] > 230 && pixel[3] > 230
}

#[test]
fn a_label_is_the_name_in_white_on_a_translucent_bar() {
    let label = decode(&label_png("Ann Lee"));
    assert_eq!(label.height(), LABEL_HEIGHT);
    assert!(label.width() > 60 && label.width() < 200, "{}", label.width());
    assert_eq!(label.width() % 2, 0);
    // the bar's corner is dark and translucent; the text is white
    assert_eq!(*label.get_pixel(0, 0), Rgba([0, 0, 0, 160]));
    let text = label.pixels().filter(|pixel| white(pixel)).count();
    assert!(text > 40, "{text} white pixels");
    // a longer name is a wider label; a very long one is cut to the most
    let longer = decode(&label_png("Ann Lee-Fitzgerald of the Hills"));
    assert!(longer.width() > label.width());
    let longest = decode(&label_png(&"Wolfeschlegelsteinhausenbergerdorff ".repeat(10)));
    assert!(longest.width() <= LABEL_MAX_WIDTH);
    // latin-ext letters come from the second subset; a script neither has is left out, not a crash
    assert!(
        decode(&label_png("Łukasz Žák"))
            .pixels()
            .filter(|pixel| white(pixel))
            .count()
            > 40
    );
    assert_eq!(decode(&label_png("山田")).height(), LABEL_HEIGHT);
}

#[test]
fn a_card_has_initials_on_the_names_colour() {
    let card = decode(&card_png("Ann Lee", None));
    assert_eq!((card.width(), card.height()), (CARD_WIDTH, CARD_HEIGHT));
    let [r, g, b] = colour_of("Ann Lee");
    assert_eq!(*card.get_pixel(4, 4), Rgba([r, g, b, 255]));
    // the circle is lighter than the card, with white initials in it
    let circle = card.get_pixel(CARD_WIDTH / 2 - 60, (CARD_HEIGHT as f32 * 0.42) as u32);
    assert!(circle[0] > r || circle[1] > g || circle[2] > b, "{circle:?}");
    let middle_white = (CARD_HEIGHT * 3 / 10..CARD_HEIGHT * 5 / 10)
        .flat_map(|y| (CARD_WIDTH * 2 / 5..CARD_WIDTH * 3 / 5).map(move |x| (x, y)))
        .filter(|(x, y)| white(card.get_pixel(*x, *y)))
        .count();
    assert!(middle_white > 100, "{middle_white}");
    // the same name, the same colour; the names spread over the colours
    assert_eq!(colour_of("Ann Lee"), colour_of("Ann Lee"));
    let colours: std::collections::HashSet<[u8; 3]> = ["Ann", "Bob", "Cy", "Di", "Ed", "Flo", "Gus", "Hal"]
        .iter()
        .map(|name| colour_of(name))
        .collect();
    assert!(colours.len() > 3);
}

#[test]
fn a_card_shows_the_avatar_when_there_is_one() {
    let mut avatar = RgbaImage::from_pixel(300, 200, Rgba([250, 10, 10, 255]));
    avatar.put_pixel(0, 0, Rgba([0, 0, 255, 255]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(avatar)
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    let card = decode(&card_png("Ann Lee", Some(&bytes)));
    let centre = card.get_pixel(CARD_WIDTH / 2, (CARD_HEIGHT as f32 * 0.42) as u32);
    assert!(centre[0] > 230 && centre[1] < 40 && centre[2] < 40, "{centre:?}");
    // bytes that are not an image are passed over for the initials
    let plain = card_png("Ann Lee", None);
    assert_eq!(card_png("Ann Lee", Some(b"not an image")), plain);
    assert_eq!(card_png("Ann Lee", Some(&vec![0u8; AVATAR_MAX_BYTES + 1])), plain);
}

#[test]
fn initials_are_the_first_and_last_words_letters() {
    assert_eq!(initials("Ann Lee"), "AL");
    assert_eq!(initials("ann marie van lee"), "AL");
    assert_eq!(initials("Bob"), "B");
    assert_eq!(initials("Bob · screen"), "BS");
    assert_eq!(initials("  "), "?");
    assert_eq!(initials("łukasz żak"), "ŁŻ");
    // a script neither subset of the font holds: no glyphs, so a question mark rather than an empty circle
    assert_eq!(initials("山田 太郎"), "?");
    assert_eq!(initials("Ann 山田"), "?");
}

#[test]
fn the_fonts_licence_travels_with_it() {
    assert!(FONT_LICENSE.contains("SIL OPEN FONT LICENSE Version 1.1"));
    assert!(FONT_LICENSE.contains("Copyright 2020-2024 The Atkinson Hyperlegible Next Project Authors"));
    assert!(!FONT_LICENSE.contains("Italic"));
}
