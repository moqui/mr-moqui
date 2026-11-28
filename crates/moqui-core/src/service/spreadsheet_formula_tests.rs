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

/// plans/archive/IronCalc-DB2.md CG5.3: an ods formula in OpenFormula is written as Excel writes it: its references out
/// of their brackets, the sheet before `!`, `;` between arguments, an inline array's rows by `;`, a text as it is.
#[test]
fn an_open_formula_is_translated_to_excels_syntax() {
    let cases = [
        ("of:=SUM([.A1:.A3])", "SUM(A1:A3)"),
        ("of:=[.B2]*2", "B2*2"),
        (
            "of:=IF([.A1]>1;\"a;b [x]\";[Data.$C$4])",
            "IF(A1>1,\"a;b [x]\",Data!$C$4)",
        ),
        ("of:=SUM([$Data.A1:.B3])", "SUM(Data!A1:B3)"),
        ("of:=SUM([$Data.A1:$Data.B3])", "SUM(Data!A1:B3)"),
        ("of:=COUNT(['My data'.A1:.A9])", "COUNT('My data'!A1:A9)"),
        ("of:=[.A:.A]", "A:A"),
        ("of:=SUM({1;2|3;4})", "SUM({1,2;3,4})"),
        ("of:=\"say \"\"hi\"\"\"&[.A1]", "\"say \"\"hi\"\"\"&A1"),
        ("of:=[.#REF!]+1", "#REF!+1"),
        ("msoxl:=SUM(A1:A3)", "SUM(A1:A3)"),
        ("of:=COM.MICROSOFT.CONCAT([.A1];\"x\")", "CONCAT(A1,\"x\")"),
        ("of:=\"COM.MICROSOFT.\"&[.A1]", "\"COM.MICROSOFT.\"&A1"),
        ("=1+2", "1+2"),
    ];
    for (open, excel) in cases {
        assert_eq!(open_formula_to_excel(open).as_deref(), Some(excel), "{open}");
    }
}

/// An xls or xlsb formula is taken as calamine decodes it only where calamine decodes it as the file has it: not one
/// that names another sheet (its column comes out wrong), nor one with a cell past column XFD (an xlsb area's relative
/// flags left in its column), nor one with a mixed reference (calamine puts its `$` on the other part: `moqui-calc`
/// `testdata/mixed.xls` has `$A1*10+B$1`, which comes out `A$1*10+$B1`); a function's name with digits is no cell, and a text holds anything.
#[test]
fn an_xls_formula_is_taken_only_where_calamine_decodes_it_as_it_is() {
    for taken in [
        "SUM(A1:A3)",
        "$B$4*2",
        "LOG10(A1)+ATAN2(B1,C1)",
        "IF(A1>1,\"see Other!A1\",XFD1)",
        "$A$1+B2",
        "SUM($B$2:$B$3)",
        "SUM($A$1:B2)",
        "SUM($1:$2)",
    ] {
        assert!(decoded_reliably(taken), "{taken}");
    }
    for left in [
        "Costs!E$4+1",
        "SUM(Data!$A$1:$B$3)",
        "SUM($XFE$2:$XFE$3)",
        "BKXQ2*2",
        "#REF!+1",
        "A$1*10+$B1",
        "SUM(A$1:$B1)",
        "SUM($1:2)",
        "SUM($A:B)",
        "$B1",
    ] {
        assert!(!decoded_reliably(left), "{left}");
    }
}

/// What has no Excel form here is left out, so its cell keeps its value: a reference across sheets, another file's, a
/// text or a reference that does not close, and no formula at all.
#[test]
fn an_open_formula_with_no_excel_form_is_left_out() {
    for open in [
        "of:=SUM([Data.A1:Other.B3])",
        "of:=['file:///tmp/x.ods'#$Sheet1.A1]",
        "of:=[.A1",
        "of:=\"open",
        "of:SUM(A1)",
        "",
    ] {
        assert_eq!(open_formula_to_excel(open), None, "{open}");
    }
}
