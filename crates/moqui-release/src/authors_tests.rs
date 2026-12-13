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
use crate::testutil::{commit, init_repo, scratch};

const AUTHORS: &str = r#"# Authors

## Contributing

- Written in <years> by <legal name> - <GitHub username>

## Copyright Waiver

Signed by git commit adding my legal name and git username:

- Written in 2010-2026 by David E. Jones - jonesde
- written in 2018 by Hans Bakker - hansbak
- Written in 2015-     by Dony Zulkarnaen - donniexyz
- Signed by someone in the wrong form

## Grant of Patent License

Signed by git commit adding my legal name and git username:

- Written in 2010-2026 by David E. Jones - jonesde
- Written in 2018 by Hans Bakker - hansbak

## Git History Authors

How the names and addresses in this repository's git history map to the usernames of the signatures above.

```text
# address or "Name"            username, ai, or bot <operator>
dej@dejc.com                   jonesde
"Hans  Bakker"                 hansbak
t3code@users.noreply.github.com  bot acetousk
noreply@anthropic.com          ai   # the co-author line of an AI tool
just-a-word                    someone
```

- Written in 2020 by Not A Signature - outside
"#;

#[test]
fn both_lists_and_the_mapping_block_are_read_with_their_irregular_lines() {
    let file = parse(AUTHORS);
    assert!(file.has_waiver && file.has_patent && file.has_map);
    let users: Vec<&str> = file.waiver.iter().map(|s| s.username.as_str()).collect();
    assert_eq!(users, ["jonesde", "hansbak", "donniexyz"]);
    assert_eq!(file.patent.len(), 2);
    assert_eq!(file.waiver[1].irregular.as_deref(), Some("lowercase \"written\""));
    assert_eq!(file.waiver[2].years, "2015-");
    assert_eq!(file.waiver[2].irregular.as_deref(), Some("open year range"));
    assert_eq!(file.waiver[0].name, "David E. Jones");
    // the template line under Contributing and the line after the block are not signatures
    assert!(!file
        .waiver
        .iter()
        .chain(&file.patent)
        .any(|s| s.username == "outside" || s.username == "<GitHub"));
    assert_eq!(
        file.mappings,
        [
            Mapping {
                key: Key::Email("dej@dejc.com".into()),
                who: Who::User("jonesde".into())
            },
            Mapping {
                key: Key::Name("hans bakker".into()),
                who: Who::User("hansbak".into())
            },
            Mapping {
                key: Key::Email("t3code@users.noreply.github.com".into()),
                who: Who::Bot("acetousk".into())
            },
            Mapping {
                key: Key::Email("noreply@anthropic.com".into()),
                who: Who::Ai
            },
        ]
    );
    assert_eq!(file.problems.len(), 2, "{:?}", file.problems);
    assert!(file.problems[0].contains("not a signature"));
    assert!(file.problems[1].contains("neither an address nor a quoted name"));
}

#[test]
fn an_author_resolves_by_map_then_noreply_then_legal_name() {
    let repo_map = vec![mapping("dej@dejc.com jonesde").unwrap()];
    let root_map = vec![
        mapping("ean@brainfood.com schue").unwrap(),
        mapping("dej@dejc.com someone-else").unwrap(),
    ];
    let maps: Vec<&[Mapping]> = vec![&repo_map, &root_map];
    let mut signed = HashMap::new();
    signed.insert(normalize_name("Jens Hardings"), "jenshp".to_string());

    assert_eq!(
        resolve(&["David E Jones"], "DEJ@dejc.com", &maps, &signed),
        Resolved::User("jonesde".into(), How::Map)
    );
    assert_eq!(
        resolve(&["Ean"], "ean@brainfood.com", &maps, &signed),
        Resolved::User("schue".into(), How::Map)
    );
    assert_eq!(
        resolve(
            &["acetousk"],
            "29029373+acetousk@users.noreply.github.com",
            &maps,
            &signed
        ),
        Resolved::User("acetousk".into(), How::Noreply)
    );
    assert_eq!(
        resolve(
            &["x"],
            "346563902+acetousk-t3-code-bots[bot]@users.noreply.github.com",
            &maps,
            &signed
        ),
        Resolved::User("acetousk-t3-code-bots[bot]".into(), How::Noreply)
    );
    assert_eq!(
        resolve(&["Jens  Hardings."], "jhp@moit.cl", &maps, &signed),
        Resolved::User("jenshp".into(), How::Name)
    );
    assert_eq!(
        resolve(&["Nobody"], "nobody@example.com", &maps, &signed),
        Resolved::Unresolved
    );
}

#[test]
fn contributors_are_grouped_by_address_with_co_authors_and_years() {
    let log = "David E Jones\x1fdej@dejc.com\x1f2025\x1f\x1e\n\
               David E. Jones\x1fdej@dejc.com\x1f2026\x1fClaude <noreply@anthropic.com>\x1dAna B <ana@example.com>\x1e\n\
               David E. Jones\x1fDEJ@dejc.com\x1f2026\x1f\x1e\n";
    let all = contributors_of(log);
    assert_eq!(all.len(), 3);
    let dej = all
        .iter()
        .find(|c| c.email.eq_ignore_ascii_case("dej@dejc.com"))
        .unwrap();
    assert_eq!((dej.commits, dej.first, dej.last), (3, 2025, 2026));
    assert_eq!(dej.name, "David E. Jones");
    assert_eq!(dej.other_names, ["David E Jones"]);
    let ana = all.iter().find(|c| c.email == "ana@example.com").unwrap();
    assert_eq!((ana.commits, ana.co_authored, ana.name.as_str()), (0, 1, "Ana B"));
}

#[test]
fn the_oldest_commit_adding_a_signature_is_its_adder_in_a_real_history() {
    let repo = scratch("authors");
    init_repo(&repo);
    let first = "## Copyright Waiver\n\n- Written in 2026 by David E. Jones - jonesde\n";
    commit(&repo, "David E. Jones <dej@dejc.com>", "authors", &[("AUTHORS", first)]);
    crate::testutil::sh_git(&repo, &["mv", "AUTHORS", AUTHORS_FILE]);
    commit(&repo, "David E. Jones <dej@dejc.com>", "rename", &[]);
    let second = format!("{first}- Written in 2026 by Ana B - anab\n");
    commit(&repo, "Ana B <ana@example.com>", "sign", &[(AUTHORS_FILE, &second)]);
    commit(&repo, "Ana B <ana@example.com>", "work", &[("x.txt", "x")]);
    commit(
        &repo,
        "Bot <t3code@users.noreply.github.com>",
        "bot work",
        &[("y.txt", "y")],
    );

    let adders = signature_adders(&repo).unwrap();
    assert_eq!(adders["jonesde"].1, "dej@dejc.com");
    assert_eq!(adders["anab"].0, "Ana B");

    let all = contributors(&repo).unwrap();
    let emails: Vec<&str> = all.iter().map(|c| c.email.as_str()).collect();
    assert_eq!(
        emails,
        ["ana@example.com", "dej@dejc.com", "t3code@users.noreply.github.com"]
    );
    assert_eq!(all[0].commits, 2);
}
