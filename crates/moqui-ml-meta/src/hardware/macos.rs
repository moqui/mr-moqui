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

//! macOS readings (plans/archive/Machine-Learning.md §2.4): the system's own `sysctl` and `vm_stat` commands, read
//! without
//! `unsafe` (the sysctl and Mach calls have no safe binding in the tree). The CPU and the total memory do not change and
//! are read once; the available memory is read on each call (a few milliseconds, at each admission check of a load).

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use super::{run_for, Memory};

const LIMIT: Duration = Duration::from_secs(3);

/// `sysctl -n` of the names, one line each: brand string, physical cores, memory size.
fn static_readings() -> &'static (Option<String>, Option<usize>, Option<u64>) {
    static READINGS: OnceLock<(Option<String>, Option<usize>, Option<u64>)> = OnceLock::new();
    READINGS.get_or_init(|| {
        let text = run_for(
            Path::new("/usr/sbin/sysctl"),
            &["-n", "machdep.cpu.brand_string", "hw.physicalcpu", "hw.memsize"],
            LIMIT,
        )
        .unwrap_or_default();
        parse_sysctl(&text)
    })
}

/// The three lines of [`static_readings`]'s command.
pub(crate) fn parse_sysctl(text: &str) -> (Option<String>, Option<usize>, Option<u64>) {
    let mut lines = text.lines().map(str::trim);
    let model = lines.next().filter(|l| !l.is_empty()).map(str::to_string);
    let physical = lines.next().and_then(|l| l.parse().ok());
    let total = lines.next().and_then(|l| l.parse().ok());
    (model, physical, total)
}

pub(super) fn cpu() -> (Option<String>, Option<usize>) {
    let (model, physical, _) = static_readings();
    (model.clone(), *physical)
}

pub(super) fn memory() -> Memory {
    let available = run_for(Path::new("/usr/bin/vm_stat"), &[], LIMIT).and_then(|text| parse_vm_stat(&text));
    Memory {
        total_bytes: static_readings().2,
        available_bytes: available,
    }
}

/// Free, speculative and inactive pages (inactive pages are reclaimed before anything swaps) times the page size
/// `vm_stat` states in its first line.
pub(crate) fn parse_vm_stat(text: &str) -> Option<u64> {
    let first = text.lines().next()?;
    let page: u64 = first
        .split("page size of ")
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let pages = |name: &str| -> Option<u64> {
        let line = text.lines().find(|l| l.starts_with(name))?;
        line[name.len()..].trim().trim_end_matches('.').parse().ok()
    };
    let free = pages("Pages free:")?;
    let inactive = pages("Pages inactive:")?;
    let speculative = pages("Pages speculative:").unwrap_or(0);
    free.checked_add(inactive)?.checked_add(speculative)?.checked_mul(page)
}
