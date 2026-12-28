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

//! Bounded RTF text extraction (plans/archive/Document-Reading.md). Skip destinations, fields, pictures and objects.
use super::{json, Document, Result};
#[derive(Clone, Copy, Default)]
struct State {
    omit: bool,
    fallback: usize,
    hidden: bool,
}

fn push(state: State, skip: &mut usize, text: &mut Vec<u16>, ch: u16) {
    if *skip > 0 {
        *skip -= 1;
    } else if !state.omit && !state.hidden {
        text.push(ch)
    }
}
fn ansi(byte: u8) -> u16 {
    if byte.is_ascii() {
        return u16::from(byte);
    }
    encoding_rs::WINDOWS_1252
        .decode(&[byte])
        .0
        .encode_utf16()
        .next()
        .unwrap_or(0xfffd)
}
pub(super) fn read(bytes: &[u8], doc: &mut Document) -> Result {
    if !bytes.starts_with(br"{\rtf1") {
        return Err("malformed");
    }
    let mut stack = Vec::new();
    let mut state = State {
        fallback: 1,
        ..State::default()
    };
    let mut text = Vec::new();
    let (mut i, mut skip, mut index) = (0, 0, 0);
    while let Some(&b) = bytes.get(i) {
        doc.check()?;
        i += 1;
        match b {
            b'{' => {
                if stack.len() >= 128 {
                    return Err("limit");
                }
                stack.push(state);
            }
            b'}' => {
                state = stack.pop().ok_or("malformed")?;
                if stack.is_empty() && !bytes[i..].iter().all(u8::is_ascii_whitespace) {
                    return Err("malformed");
                }
            }
            b'\r' | b'\n' => {}
            b'\\' => {
                let &next = bytes.get(i).ok_or("malformed")?;
                if !next.is_ascii_alphabetic() {
                    i += 1;
                    match next {
                        b'*' => state.omit = true,
                        b'{' | b'}' | b'\\' => push(state, &mut skip, &mut text, next.into()),
                        b'~' => push(state, &mut skip, &mut text, 160),
                        b'\'' => {
                            let h = bytes
                                .get(i..i + 2)
                                .and_then(|b| std::str::from_utf8(b).ok())
                                .ok_or("malformed")?;
                            push(
                                state,
                                &mut skip,
                                &mut text,
                                ansi(u8::from_str_radix(h, 16).map_err(|_| "malformed")?),
                            );
                            i += 2;
                        }
                        _ => {}
                    }
                    continue;
                }
                let start = i;
                while bytes.get(i).is_some_and(u8::is_ascii_alphabetic) {
                    i += 1
                }
                let word = &bytes[start..i];
                let start = i;
                if bytes.get(i) == Some(&b'-') {
                    i += 1
                }
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1
                }
                let number = if start == i {
                    None
                } else {
                    Some(
                        std::str::from_utf8(&bytes[start..i])
                            .ok()
                            .and_then(|s| s.parse::<i32>().ok())
                            .ok_or("malformed")?,
                    )
                };
                if bytes.get(i) == Some(&b' ') {
                    i += 1
                }
                match word {
                    b"header" | b"headerl" | b"headerr" | b"headerf" | b"footer" | b"footerl" | b"footerr"
                    | b"footerf" | b"footnote" | b"ftnsep" | b"ftnsepc" | b"ftncn" | b"aftnsep" | b"aftnsepc"
                    | b"aftncn" => {
                        if !state.omit {
                            doc.warn("Headers, footers and note parts were omitted");
                        }
                        state.omit = true;
                    }
                    b"info" | b"fonttbl" | b"colortbl" | b"stylesheet" | b"pict" | b"object" | b"fldinst"
                    | b"deleted" | b"filetbl" | b"listtable" | b"annotation" | b"datastore" | b"xmlopen" => {
                        state.omit = true;
                    }
                    b"v" => state.hidden = number != Some(0),
                    b"bin" => {
                        let size = usize::try_from(number.ok_or("malformed")?).map_err(|_| "malformed")?;
                        if size > bytes.len() - i {
                            return Err("malformed");
                        }
                        i += size;
                        doc.warn("Embedded binary omitted");
                    }
                    b"ansicpg" if number != Some(1252) => doc.warn("Unsupported code page read as Windows-1252"),
                    _ if state.omit || state.hidden => {}
                    b"uc" => state.fallback = number.filter(|n| (0..=16).contains(n)).ok_or("malformed")? as usize,
                    b"u" => {
                        text.push(number.filter(|n| (-32768..=65535).contains(n)).ok_or("malformed")? as u16);
                        skip = state.fallback
                    }
                    b"line" | b"row" => text.push(10),
                    b"tab" | b"cell" => text.push(9),
                    b"emdash" => push(state, &mut skip, &mut text, 0x2014),
                    b"endash" => push(state, &mut skip, &mut text, 0x2013),
                    b"lquote" => push(state, &mut skip, &mut text, 0x2018),
                    b"rquote" => push(state, &mut skip, &mut text, 0x2019),
                    b"ldblquote" => push(state, &mut skip, &mut text, 0x201c),
                    b"rdblquote" => push(state, &mut skip, &mut text, 0x201d),
                    b"bullet" => push(state, &mut skip, &mut text, 0x2022),
                    b"par" if !text.is_empty() => {
                        index += 1;
                        if !doc.text(json!({"paragraphs":[index,index]}), &String::from_utf16_lossy(&text)) {
                            return Ok(());
                        }
                        text.clear();
                    }
                    _ => {}
                }
            }
            _ => push(state, &mut skip, &mut text, ansi(b)),
        }
    }
    if !stack.is_empty() {
        return Err("malformed");
    }
    if !text.is_empty() {
        index += 1;
        doc.text(json!({"paragraphs":[index,index]}), &String::from_utf16_lossy(&text));
    }
    if doc.info {
        doc.outline.push(json!({"paragraphs":index}));
    }
    Ok(())
}
