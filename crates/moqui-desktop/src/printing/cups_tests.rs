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

#[test]
fn only_installed_queues_and_exact_print_options() {
    let printers = queues("printer Main is idle.\nprinter Zebra disabled\nprinter -invalid\n");
    assert_eq!(printers, vec!["Main", "Zebra"]);
    let args = |role, format| {
        command("Zebra", role, &format, 1)
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(args("label", Format::Zpl), "-d Zebra -n 1 -t MR Moqui -o raw");
    let png = args(
        "label",
        Format::Png {
            width: 101.6,
            height: 152.4,
            dpi: 203,
        },
    );
    assert!(png.contains("monochrome") && png.contains("scaling=fit") && !png.contains("scaling=none"));
    assert!(png.ends_with("-o ppi=203 -o media=Custom.101.6x152.4mm"));
    let stock = args("label", Format::Pdf(Some((101.6, 152.4))));
    assert!(stock.ends_with("-o print-scaling=none -o media=Custom.101.6x152.4mm"));
    let pdf = args("main", Format::Pdf(None));
    assert!(pdf.contains("print-color-mode=color") && pdf.contains("scaling=fit"));
}
