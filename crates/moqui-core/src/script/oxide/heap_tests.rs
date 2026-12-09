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

//! The heap cap setting and a piece of work's heap peak (heap.rs).

use super::{cap_bytes_from, parse_cap_mib, HeapPeak};
use crate::context::Error;
use crate::script::{clear_context_stack, push_context_frame};

const MIB: usize = 1024 * 1024;

#[test]
fn the_cap_setting_is_whole_mib_and_a_bad_value_keeps_the_default() {
    assert_eq!(parse_cap_mib(""), Ok(None));
    assert_eq!(parse_cap_mib("  "), Ok(None));
    assert_eq!(parse_cap_mib("32"), Ok(Some(32)));
    assert_eq!(parse_cap_mib(" 128 "), Ok(Some(128)));
    for bad in ["0", "-1", "12.5", "64MiB", "lots", "65537"] {
        assert!(parse_cap_mib(bad).is_err(), "{bad:?} is refused");
    }
    assert_eq!(cap_bytes_from(""), 64 * MIB);
    assert_eq!(cap_bytes_from("24"), 24 * MIB);
    assert_eq!(cap_bytes_from("not a number"), 64 * MIB);
    assert_eq!(cap_bytes_from("0"), 64 * MIB);
}

/// A thread with no script runtime has no peak; one whose runtime made values has one, counted again from the start of
/// the next piece of work, and an inner peak counts in its outer one.
#[test]
fn a_peak_counts_the_runtime_from_its_begin() {
    std::thread::spawn(|| -> Result<(), Error> {
        assert_eq!(HeapPeak::begin().finish(), None, "no runtime, no peak");
        clear_context_stack();
        push_context_frame();
        let outer = HeapPeak::begin();
        let inner = HeapPeak::begin();
        crate::script::run_script("const held = []; for (let i = 0; i < 20000; i++) held.push({ i, text: 'x' + i });")?;
        let inner = inner.finish().expect("a peak once a script ran");
        assert!(inner > MIB, "{inner}");
        let outer = outer.finish().expect("the inner peak counts in the outer");
        assert!(outer >= inner, "{outer} < {inner}");
        // a later piece of work on the thread starts again from the runtime's bytes now, not from a past high
        let later = HeapPeak::begin().finish().expect("the runtime is still there");
        assert!(later <= outer, "{later} > {outer}");
        Ok(())
    })
    .join()
    .expect("the thread ran")
    .expect("the script ran");
}
