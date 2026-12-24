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

//! What the binary carries for this crate: the framework's macro modules (`template/XmlActions.js`,
//! `template/screen/ScreenHtml.js` and the others) and the templates of `moqui autodoc`, read from the binary and not
//! from a runtime's disk, and the source revision. They are not compiled into this crate, which every edit to one and
//! every commit would then compile again with all that depends on it: the program that links the framework submits a
//! [`BuiltIn`] (moqui-host, from the files of moqui-embedded-data; moqui-browser, from its preloaded package).

use std::collections::BTreeMap;
use std::sync::Mutex;

use moqui_lib::sync::lock;

pub use inventory::submit;

use crate::context::Error;

/// Where a program has what it was built with.
pub struct BuiltIn {
    /// The text of a framework file, by its path in the framework component; `None` when the program does not have it.
    pub framework_file: fn(&str) -> Option<String>,
    /// The source revision the program was built from; `None` when it does not know.
    pub revision: fn() -> Option<&'static str>,
}
inventory::collect!(BuiltIn);

/// The framework file `path` (`template/XmlActions.js`) as the program has it, read once. A program with no built-in
/// files, which is a test of this crate or of one above it, reads the source tree it was built from.
///
/// # Errors
///
/// Returns an error when neither has the file.
pub fn framework_text(path: &'static str) -> Result<&'static str, Error> {
    static TEXTS: Mutex<BTreeMap<&'static str, &'static str>> = Mutex::new(BTreeMap::new());
    let mut texts = lock(&TEXTS);
    if let Some(text) = texts.get(path) {
        return Ok(text);
    }
    let text = match inventory::iter::<BuiltIn>
        .into_iter()
        .find_map(|built_in| (built_in.framework_file)(path))
    {
        Some(text) => text,
        None => source_tree_text(path)?,
    };
    // kept for the life of the process, as a file compiled in would be; one for each of the few paths the code names
    let text: &'static str = Box::leak(text.into_boxed_str());
    texts.insert(path, text);
    Ok(text)
}

/// The text of a script location that is always the program's own: the helpers of the Autodoc templates, so that
/// `moqui autodoc` runs no script of the project it documents. None for every other location.
pub(crate) fn script_text(location: &str) -> Option<Result<&'static str, Error>> {
    (location == "component://framework/template/autodoc/AutodocLib.js")
        .then(|| framework_text("template/autodoc/AutodocLib.js"))
}

fn source_tree_text(path: &str) -> Result<String, Error> {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/framework")
        .join(path);
    std::fs::read_to_string(&file)
        .map_err(|err| Error::new(format!("the framework file {path} is not built into this program")).with_source(err))
}

/// The source revision the program was built from, or `unknown`.
pub(crate) fn revision() -> &'static str {
    inventory::iter::<BuiltIn>
        .into_iter()
        .find_map(|built_in| (built_in.revision)())
        .unwrap_or("unknown")
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_module_is_read_once_and_one_that_is_not_there_is_named() {
        let first = super::framework_text("template/XmlActions.js").unwrap();
        assert!(!first.is_empty());
        assert!(std::ptr::eq(
            first,
            super::framework_text("template/XmlActions.js").unwrap()
        ));
        let err = super::framework_text("template/NoSuchModule.js")
            .unwrap_err()
            .to_string();
        assert!(err.contains("template/NoSuchModule.js"), "{err}");
    }
}
