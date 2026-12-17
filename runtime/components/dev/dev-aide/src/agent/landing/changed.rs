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
//! What a change of a file is about, for its mark. Of a file of data it is the rows that it would load before and after, as the
//! loader reads them ([`data_rows`]), however the text is written; of any other, the lines that changed.

use moqui_core::entity::load_feed::{data_rows, DataRow};
use moqui_core::entity::EntityFacade;
use moqui_llm::approval::auto::row_decides;

/// The two texts of a file of which `hunks` has every line: as it was and as it is.
fn sides(hunks: &str) -> [String; 2] {
    let side = |sign: char| {
        let lines = hunks
            .split('\n')
            .filter(|line| !line.starts_with("@@ ") && !line.starts_with('\\'));
        let lines = lines.filter_map(|line| match line.chars().next() {
            // git may write an empty line of both sides so
            None => Some(""),
            Some(kind) => (kind == sign || kind == ' ').then(|| &line[1..]),
        });
        lines.collect::<Vec<_>>().join("\n")
    };
    [side('-'), side('+')]
}

/// The lines of `hunks` that were taken out or put in.
pub(super) fn lines(hunks: &str) -> String {
    let lines = hunks.split_inclusive('\n');
    lines.filter_map(|line| line.strip_prefix(['-', '+'])).collect()
}

/// Whether the file `path` is of a kind that the loader reads, by its extension.
pub(super) fn is_data_kind(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    [".xml", ".csv", ".json"].iter().any(|end| path.ends_with(end))
}

/// Why a change of the data file `path` decides who may do what: the rows that do are others than before, in their fields, their
/// number, their order or the type they load for, it calls other services, or one of the two texts cannot be read. `None` when they are the same, wherever they stand.
pub(super) fn rows(facade: Option<&EntityFacade>, path: &str, hunks: &str) -> Option<String> {
    let unread = || {
        // where the loader looks, or what it knows by its words
        let folders = format!("/{}", path.to_ascii_lowercase());
        let of_data = ["/data/", "/entity/"].iter().any(|folder| folders.contains(folder));
        let says = ["entity-facade-xml", "seed-data", "_entity"]
            .iter()
            .any(|word| hunks.contains(word));
        (of_data || says).then(|| "could not be read as data, so what it loads is not known".to_string())
    };
    // what is no UTF-8 was made into other characters on its way here
    if hunks.contains(['\0', '\u{fffd}']) {
        return unread();
    }
    let mut sets: Vec<Vec<DataRow>> = Vec::new();
    for side in sides(hunks) {
        match data_rows(facade, path, &side) {
            Ok(rows) => sets.push(rows),
            Err(_) => return unread(),
        }
    }
    // in their order, as the last of two with one key is what stays
    let differ = |which: &dyn Fn(&DataRow) -> bool| {
        let of = |rows: &[DataRow]| rows.iter().filter(|row| which(row)).cloned().collect::<Vec<_>>();
        of(&sets[0]) != of(&sets[1])
    };
    if differ(&|row| row_decides(&row.text)) {
        return Some("has rows that decide who may do what".into());
    }
    if differ(&|row| row.service.is_some()) {
        let name = sets[1].iter().find_map(|row| row.service.clone());
        return Some(match name {
            Some(name) => format!("calls a service as it loads: {name}"),
            None => "called a service as it loaded, and does not any more".into(),
        });
    }
    // the name of what this server does not have yet, as an alias that lands with it
    let name = sets[1].iter().find_map(|row| row.unknown.clone());
    name.filter(|_| differ(&|row| row.unknown.is_some()))
        .map(|name| format!("has rows of {name}, which this server does not know"))
}

#[cfg(test)]
mod tests {
    use super::{lines, rows};

    /// A change decides by the rows that load, not by the lines that moved.
    #[test]
    fn a_change_of_data_is_of_its_rows() {
        let says = |path: &str, hunks: &str| rows(None, path, &format!("@@ -1,9 +1,9 @@\n{hunks}"));
        let decides = |path: &str, hunks: &str| says(path, hunks).is_some_and(|why| why.contains("who may do what"));
        let member = r#"<moqui.security.UserGroupMember userGroupId="ADMIN" userId="X"/>"#;
        // only the marks of a comment, and only the type of the root
        assert!(decides(
            "data/a.xml",
            &format!(" <entity-facade-xml>\n-<!--\n {member}\n--->\n </entity-facade-xml>\n")
        ));
        assert!(decides(
            "data/a.xml",
            &format!("-<entity-facade-xml type=\"none\">\n+<entity-facade-xml type=\"seed\">\n {member}\n </entity-facade-xml>\n")
        ));
        let many =
            " <moqui.security.UserGroupMember\n   userGroupId=\"ADMIN\"\n-  userId=\"A\"\n+  userId=\"B\"\n />\n";
        assert!(decides("data/a.xml", &format!(" <seed-data>\n{many} </seed-data>\n")));
        assert!(decides(
            "entity/E.xml",
            &format!(" <entities>\n+<seed-data>{member}</seed-data>\n </entities>\n")
        ));
        assert!(decides(
            "data/a.json",
            "+[{\"_entity\": \"moqui.sec\\u0075rity.UserGroupMember\", \"userId\": \"X\"}]\n"
        ));
        assert!(decides(
            "data/a.csv",
            " moqui.security.UserGroupMember\n userGroupId,userId\n+ADMIN,X\n"
        ));
        // the same rows elsewhere and written otherwise, beside one that decides nothing
        let moved = format!(
            " <entity-facade-xml>\n-{member}\n-<a.Thing id=\"1\"/>\n+<a.Thing id=\"2\"/>\n+<!-- moqui.security.UserGroup -->\n\
             +<moqui.security.UserGroupMember userId=\"X\"\n+  userGroupId=\"ADMIN\"/>\n </entity-facade-xml>\n"
        );
        assert_eq!(says("data/a.xml", &moved), None);
        let other = member.replace("ADMIN", "NONE");
        assert!(decides(
            "data/a.xml",
            &format!(" <seed-data>\n-{other}\n {member}\n+{other}\n </seed-data>\n")
        ));
        // a load calls a service that a row names, whatever it does
        let call = "+<org.moqui.impl.UserServices.update-PasswordInternal userId=\"X\"/>\n+<a.b.C.run-Thing/>\n";
        let why = says("data/a.xml", &format!(" <seed-data>\n{call} </seed-data>\n")).unwrap();
        assert!(why.contains("UserServices.update#PasswordInternal"), "{why}");
        // a comment is not ended by its own beginning
        let hidden = format!("+<seed-data><!-->{member}<!-- --></seed-data>\n");
        assert_eq!(says("data/a.xml", &hidden), None);
        // what cannot be read is data only where it may be loaded
        assert!(says("data/a.xml", "-<a/>\n+<a>\n")
            .unwrap()
            .contains("could not be read"));
        assert!(says("data/a.csv", "+\u{fffd}\n").is_some());
        assert_eq!(says("screen/a.xml", "-<a/>\n+<a>\n"), None);
        assert_eq!(lines("@@ -1 +1 @@\n a\n-b\n+c\n"), "b\nc\n");
    }
}
