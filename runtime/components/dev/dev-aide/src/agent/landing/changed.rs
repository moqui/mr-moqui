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
//! What a change of a file is about, for its mark: the lines that changed, and of XML the elements they are in, whose names an
//! unchanged line above them may have. What else is in the file says nothing of the change.

/// What changed in a file of which `hunks` has every line, as it was and as it is.
pub(super) fn of(hunks: &str) -> String {
    let lines = || {
        let lines = hunks
            .split('\n')
            .filter(|line| !line.starts_with("@@ ") && !line.starts_with('\\'));
        lines.filter_map(|line| Some((line.chars().next()?, line.get(1..)?)))
    };
    let mut found = String::new();
    for sign in ['-', '+'] {
        let side: Vec<(bool, &str)> = lines()
            .filter(|(kind, _)| *kind == sign || *kind == ' ')
            .map(|(kind, line)| (kind == sign, line))
            .collect();
        if !side.iter().any(|(changed, _)| *changed) {
            continue;
        }
        let whole = || side.iter().map(|(_, line)| *line).collect::<Vec<_>>().join("\n");
        let has = |what: &str| side.iter().any(|(_, line)| line.contains(what));
        if has("<!DOCTYPE") || has("<!ENTITY") {
            // a name may be put together from elsewhere in it
            found.push_str(&whole());
        } else {
            if has("<entity-facade-xml") {
                found.push_str("<entity-facade-xml>\n");
                elements(&side, &mut found);
            }
            for (_, line) in side.iter().filter(|(changed, _)| *changed) {
                found.push_str(line);
                found.push('\n');
            }
        }
    }
    found
}

/// Add the start tags of each element that a changed line of `lines` is in, the outer ones too, to `found`.
fn elements(lines: &[(bool, &str)], found: &mut String) {
    /// Where the reading stands: between tags, in one with the quote that is open, or in what is no element up to its end.
    enum At {
        Text,
        Tag(String, Option<char>, bool),
        Until(&'static str),
    }
    let mut at = At::Text;
    let mut open: Vec<String> = Vec::new();
    let mut add = |open: &[String], tag: &str| {
        for tag in open.iter().map(String::as_str).chain([tag]) {
            found.push_str(tag);
            found.push('\n');
        }
    };
    for (changed, line) in lines {
        if *changed {
            add(&open, "");
        }
        if let At::Tag(_, _, touched) = &mut at {
            *touched |= changed;
        }
        let mut rest = *line;
        while let Some(ch) = rest.chars().next() {
            match &mut at {
                At::Text if ch == '<' => {
                    let skips = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")];
                    at = match skips.iter().find(|(start, _)| rest.starts_with(start)) {
                        Some((_, end)) => At::Until(end),
                        None => At::Tag("<".to_string(), None, *changed),
                    };
                }
                At::Text => {}
                At::Until(end) => {
                    if rest.starts_with(*end) {
                        rest = &rest[end.len()..];
                        at = At::Text;
                        continue;
                    }
                }
                At::Tag(tag, quote, touched) => {
                    tag.push(ch);
                    match quote {
                        Some(with) if *with == ch => *quote = None,
                        Some(_) => {}
                        None if ch == '"' || ch == '\'' => *quote = Some(ch),
                        None if ch == '>' => {
                            if *touched {
                                add(&open, tag);
                            }
                            if tag.starts_with("</") {
                                open.pop();
                            } else if !tag.ends_with("/>") {
                                open.push(std::mem::take(tag));
                            }
                            at = At::Text;
                        }
                        None => {}
                    }
                }
            }
            rest = &rest[ch.len_utf8()..];
        }
        if let At::Tag(tag, _, _) = &mut at {
            tag.push('\n');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::of;

    /// A changed line is of the elements it is in, by a name lines above it, and not of those beside it.
    #[test]
    fn a_change_is_of_the_elements_it_is_in() {
        let about = |hunks: &str| of(&format!("@@ -1,9 +1,9 @@\n{hunks}"));
        let data = " <entity-facade-xml>\n   <!-- <a.Note --> <moqui.security.UserGroup id=\"A > B\"\n     x=\"1\">\n\
                    -    <perms p=\"old\"/>\n+    <perms p=\"new\"/>\n   </moqui.security.UserGroup>\n";
        let found = about(data);
        assert!(
            found.contains("moqui.security.UserGroup") && found.contains("new") && !found.contains("a.Note"),
            "{found}"
        );
        let beside = " <entity-facade-xml>\n   <moqui.security.UserGroup id=\"A\"/>\n-  <a.Thing id=\"1\"/>\n+  <a.Thing id=\"2\"/>\n";
        assert!(!about(beside).contains("security"), "{}", about(beside));
        let many = " <entity-facade-xml>\n <moqui.security.UserGroupMember\n   a=\"1\"\n-  b=\"2\"\n   c=\"3\"/>\n";
        assert!(about(many).contains("UserGroupMember"));
        assert!(!about("+fn a() {}\n // moqui.security.UserGroup\n").contains("security"));
        assert!(about(" <!DOCTYPE a [<!ENTITY b \"moqui.security.X\">]>\n+<c/>\n").contains("security"));
    }
}
