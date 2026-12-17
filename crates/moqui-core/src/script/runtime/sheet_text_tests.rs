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

//! `ec.resource.extractText` of a spreadsheet (script/host/files.rs) when no slot frees for it (Big-Reviews1 6.6,
//! fourth review): nothing is kept, so the Drive's next index run reads it again; a file that does not read is kept as
//! having no text.

use std::time::Duration;

use crate::context::ExecutionContextFactory;
use crate::script::{clear_context_stack, eval_condition, run_script, set_context_name};
use crate::service::spreadsheet::{book_slot_for, set_test_slot_wait, SlotUse};

fn holds(expression: &str) {
    assert!(eval_condition(expression).unwrap(), "{expression}");
}

#[test]
fn a_spreadsheet_not_read_for_want_of_a_slot_is_tried_again_not_kept_as_textless() {
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    clear_context_stack();
    let dir = std::env::temp_dir().join(format!("moqui-sheet-text-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut book = rust_xlsxwriter::Workbook::new();
    book.add_worksheet().write_string(0, 0, "findable words").unwrap();
    std::fs::write(dir.join("book.xlsx"), book.save_to_buffer().unwrap()).unwrap();
    std::fs::write(dir.join("broken.xlsx"), b"PK\x03\x04 not a workbook").unwrap();
    set_context_name(
        "dir",
        moqui_lib::object::Value::string(format!("file://{}", dir.display())),
    )
    .unwrap();
    let key = format!("spec-busy-{}", std::process::id());
    set_context_name("key", moqui_lib::object::Value::string(key.clone())).unwrap();
    let cache = context.factory().runtime_dir().join("tmp").join("file-text");
    let _ = std::fs::remove_file(cache.join(format!("{key}.none")));
    let _ = std::fs::remove_file(cache.join(format!("{key}.txt")));

    // the background slot is held: the read waits its turn, then throws, and nothing is kept
    let held = book_slot_for(SlotUse::Background).unwrap();
    set_test_slot_wait(Some(Duration::from_millis(50)));
    let refused = run_script(r#"ec.resource.extractText(dir + "/book.xlsx", key, 1000, false)"#).unwrap_err();
    assert!(refused.to_string().contains("not read now"), "{refused}");
    assert!(
        !cache.join(format!("{key}.none")).exists(),
        "no marker that it has no text"
    );
    holds("ec.resource.extractText(dir + '/book.xlsx', key, 1000, true) === null");
    drop(held);
    // other tests read in the background slot too: wait for it as a job does
    set_test_slot_wait(None);

    // its turn: read and kept
    run_script(r#"found = ec.resource.extractText(dir + "/book.xlsx", key, 1000, false)"#).unwrap();
    holds("found.includes('findable words')");
    assert!(cache.join(format!("{key}.txt")).exists());

    // a file that does not read is kept as having none
    let broken = format!("{key}-broken");
    set_context_name("broken", moqui_lib::object::Value::string(broken.clone())).unwrap();
    holds("ec.resource.extractText(dir + '/broken.xlsx', broken, 1000, false) === ''");
    assert!(cache.join(format!("{broken}.none")).exists());
    for name in [format!("{key}.txt"), format!("{broken}.none")] {
        let _ = std::fs::remove_file(cache.join(name));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
