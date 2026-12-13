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

//! The helpers shared by the HEMP services.

use super::*;

#[test]
fn sentences_join_without_a_stop_before_a_semicolon() {
    assert_eq!(
        join_sentences(["Business Analyst writes the budgets.", "", "Expert User reviews them."]),
        "Business Analyst writes the budgets. Expert User reviews them."
    );
    assert_eq!(
        join_sentences(["Overlap: Orders", "Gap: billing"]),
        "Overlap: Orders; Gap: billing"
    );
    assert_eq!(join_sentences(["Asks why?", "  ", "picks one"]), "Asks why? picks one");
    assert_eq!(join_sentences(Vec::<String>::new()), "");
}
