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

//! The text of a trace on the trace's own fixture (`trace_tests.rs`).

use super::*;
use crate::autodoc::source::MemorySource;
use crate::hemp::trace::{self, Toward, DEFAULT_LIMIT};

/// Each artifact under its step of the process, each line `file:line: id`; the tombstone, the link through an earlier
/// reference, the broken and the not verifiable links each under its own heading.
#[test]
fn a_trace_is_grouped_by_the_step_of_the_process() {
    let index = trace::tests::index();
    let source = MemorySource::new(&index);
    let found = trace::trace(
        &source,
        "screen:component://my-site/screen/MySite/Pack.xml",
        Toward::Requirements,
        DEFAULT_LIMIT,
    )
    .unwrap()
    .unwrap();
    let text = render(&found, &|path: &str| path.trim_start_matches("/c/").to_string());
    let heading = |title: &str| {
        text.lines()
            .position(|line| line == title)
            .unwrap_or_else(|| panic!("{title} in {text}"))
    };
    let (requirements, stories, designs, implementation) = (
        heading("Requirements"),
        heading("Stories and activities"),
        heading("Designs"),
        heading("Implementation"),
    );
    assert!(
        requirements < stories && stories < designs && designs < implementation,
        "{text}"
    );
    let line_of = |id: &str| {
        text.lines()
            .position(|line| line.contains(id))
            .unwrap_or_else(|| panic!("{id} in {text}"))
    };
    let objective = line_of("objective:my-site:business-case#o2bc");
    assert!(objective > requirements && objective < stories);
    let activity = line_of(": activity:my-site:story/FulfilOrder#a7k2");
    assert!(activity > stories && activity < designs);
    assert!(
        text.contains(
            "my-site/hemp/story/FulfilOrder.xml:2: activity:my-site:story/FulfilOrder#a7k2  Packer packs the shipment."
        ),
        "{text}"
    );
    let element = line_of(": outline-element:my-site:outline/Pack#e3m9");
    assert!(element > designs && element < implementation);
    assert!(
        line_of("my-site/screen/MySite/Pack.xml:3: screen:component://my-site/screen/MySite/Pack.xml") > implementation
    );
    assert!(heading("Removed (a tombstone, not walked)") > implementation);
    assert!(text.contains("names my-site:story/Old#a6al, now activity:my-site:story/FulfilOrder#a6al"));
    assert_eq!(
        text.lines().nth(heading("Changed since the link was made or last confirmed: read the activity, then --repin the item when it still fits") + 1),
        Some("  my-site/hemp/outline/Pack.xml:9: outline-element:my-site:outline/Pack#e3m9 hemp-designs activity:my-site:story/FulfilOrder#a6al")
    );
    assert!(text.contains("hemp-designs my-site:story/FulfilOrder#a0zz"));
    assert!(text.contains("hemp-designs mantle-usl:story/PackShipment#a1b2"));
    assert!(!text.contains("Tagged files"));
}
