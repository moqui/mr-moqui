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

//! The Public Suffix List (`data/public_suffix_list.dat`, MPL-2.0, unmodified; `scripts/psl-update.sh` refreshes
//! it), both its ICANN and its private sections as browsers read them, and the registrable domain of a host by its
//! algorithm (<https://publicsuffix.org/list/>): the longest rule that matches, an exception rule above a wildcard,
//! and `*` when none does.

use std::collections::HashSet;
use std::sync::OnceLock;

use super::site::ascii_host;

const LIST: &str = include_str!("../../data/public_suffix_list.dat");

struct Rules {
    /// `com`, `co.uk`, `github.io`
    exact: HashSet<String>,
    /// The parents of the wildcard rules: `ck` for `*.ck`.
    wildcard: HashSet<String>,
    /// The exception rules, without their `!`: `www.ck`.
    exception: HashSet<String>,
}

fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| {
        let mut rules = Rules {
            exact: HashSet::new(),
            wildcard: HashSet::new(),
            exception: HashSet::new(),
        };
        for line in LIST.lines() {
            let Some(rule) = line.split_whitespace().next().filter(|rule| !rule.starts_with("//")) else {
                continue;
            };
            if let Some(rule) = rule.strip_prefix('!') {
                if let Some(rule) = ascii_host(rule) {
                    rules.exception.insert(rule);
                }
            } else if let Some(parent) = rule.strip_prefix("*.") {
                if let Some(parent) = ascii_host(parent) {
                    rules.wildcard.insert(parent);
                }
            } else if let Some(rule) = ascii_host(rule) {
                rules.exact.insert(rule);
            }
        }
        rules
    })
}

/// The public suffix of an ASCII host (lower case, as [`ascii_host`] gives it): the part under which names are
/// registered (`co.uk` of `login.bank.co.uk`, `github.io` of `me.github.io`).
pub fn public_suffix(host: &str) -> &str {
    let rules = rules();
    let starts: Vec<usize> = std::iter::once(0)
        .chain(host.match_indices('.').map(|(at, _)| at + 1))
        .collect();
    for (i, &start) in starts.iter().enumerate() {
        let candidate = &host[start..];
        let parent = starts.get(i + 1).map(|&next| &host[next..]);
        if rules.exception.contains(candidate) {
            return parent.unwrap_or(candidate);
        }
        if rules.exact.contains(candidate) || parent.is_some_and(|parent| rules.wildcard.contains(parent)) {
            return candidate;
        }
    }
    // the default rule `*`: the last label
    starts.last().map_or(host, |&start| &host[start..])
}

/// The registrable domain of an ASCII host: its public suffix and the label before it (`bank.co.uk`), or `None` for
/// a host that is itself a public suffix (`co.uk`, `github.io`).
pub fn registrable_domain(host: &str) -> Option<&str> {
    let suffix = public_suffix(host);
    if suffix.len() >= host.len() {
        return None;
    }
    let above = &host[..host.len() - suffix.len() - 1];
    let start = above.rfind('.').map_or(0, |dot| dot + 1);
    Some(&host[start..])
}
