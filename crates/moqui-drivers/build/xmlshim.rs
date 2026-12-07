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

//! The `libxml2.so.2` that forwards theseus's `postgres` to the host's `libxml2.so.16` (`src/xmlshim.rs` writes it into
//! the install at start). Each entry point is one theseus links, by its old symbol version, and jumps to the
//! unversioned function. The library is a filter of `libxml2.so.16` (`DT_FILTER`), so the dynamic linker looks those
//! functions up there; without it the jump could resolve to the forwarding entry point itself.

use std::path::Path;

pub(super) fn build(out: &Path) {
    let compiler = cc::Build::new().cargo_metadata(false).get_compiler();
    std::fs::write(out.join("shim.s"), shim_assembly()).expect("write libxml2 forwarding assembly");
    std::fs::write(out.join("ver.map"), version_script()).expect("write libxml2 symbol versions");
    let status = compiler
        .to_command()
        .current_dir(out)
        .args([
            "-shared",
            "-nostdlib",
            "-fPIC",
            "shim.s",
            "-Wl,-soname,libxml2.so.2",
            "-Wl,--version-script=ver.map",
            "-Wl,-z,noexecstack",
            "-Wl,--filter=libxml2.so.16",
            "-o",
            "libxml2.so.2",
        ])
        .status()
        .expect("link the libxml2 forwarding library");
    assert!(
        status.success(),
        "linking the libxml2 forwarding library failed: {status}"
    );
}

fn shim_assembly() -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    out.push_str(".text\n");
    for (index, (name, version)) in XML_SYMBOLS.iter().enumerate() {
        writeln!(
            out,
            ".globl shim_{index}\n.type shim_{index}, @function\nshim_{index}:\n    jmp {name}@PLT\n.size shim_{index}, .-shim_{index}\n.symver shim_{index}, {name}@{version}"
        )
        .unwrap();
    }
    out
}

fn version_script() -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    for (index, version) in XML_VERSIONS.iter().enumerate() {
        out.push_str(version);
        out.push_str(" {\n  global:\n");
        for (name, symbol_version) in XML_SYMBOLS {
            if symbol_version == version {
                writeln!(out, "    {name};").unwrap();
            }
        }
        out.push_str("  local: *;\n}");
        if index == 0 {
            out.push_str(";\n");
        } else {
            writeln!(out, " {};", XML_VERSIONS[index - 1]).unwrap();
        }
    }
    out
}

const XML_VERSIONS: &[&str] = &[
    "LIBXML2_2.4.30",
    "LIBXML2_2.6.0",
    "LIBXML2_2.6.5",
    "LIBXML2_2.6.8",
    "LIBXML2_2.6.23",
];

const XML_SYMBOLS: &[(&str, &str)] = &[
    ("xmlAddChildList", "LIBXML2_2.4.30"),
    ("xmlBufferContent", "LIBXML2_2.4.30"),
    ("xmlBufferCreate", "LIBXML2_2.4.30"),
    ("xmlBufferFree", "LIBXML2_2.4.30"),
    ("xmlBufferLength", "LIBXML2_2.4.30"),
    ("xmlCharInRange", "LIBXML2_2.6.0"),
    ("xmlCheckVersion", "LIBXML2_2.4.30"),
    ("xmlCopyNode", "LIBXML2_2.4.30"),
    ("xmlCtxtReadDoc", "LIBXML2_2.6.0"),
    ("xmlCtxtReadMemory", "LIBXML2_2.6.0"),
    ("xmlDocSetRootElement", "LIBXML2_2.4.30"),
    ("xmlEncodeSpecialChars", "LIBXML2_2.4.30"),
    ("xmlFreeDoc", "LIBXML2_2.4.30"),
    ("xmlFreeNode", "LIBXML2_2.4.30"),
    ("xmlFreeParserCtxt", "LIBXML2_2.4.30"),
    ("xmlFreeTextWriter", "LIBXML2_2.6.0"),
    ("xmlGetExternalEntityLoader", "LIBXML2_2.4.30"),
    ("xmlGetUTF8Char", "LIBXML2_2.4.30"),
    ("xmlInitParser", "LIBXML2_2.4.30"),
    ("xmlKeepBlanksDefault", "LIBXML2_2.4.30"),
    ("xmlNewDoc", "LIBXML2_2.4.30"),
    ("xmlNewDocText", "LIBXML2_2.4.30"),
    ("xmlNewNode", "LIBXML2_2.4.30"),
    ("xmlNewParserCtxt", "LIBXML2_2.4.30"),
    ("xmlNewStringInputStream", "LIBXML2_2.4.30"),
    ("xmlNewTextWriterMemory", "LIBXML2_2.6.0"),
    ("xmlNodeDump", "LIBXML2_2.4.30"),
    ("xmlParseBalancedChunkMemory", "LIBXML2_2.4.30"),
    ("xmlParserPrintFileContext", "LIBXML2_2.4.30"),
    ("xmlSaveClose", "LIBXML2_2.6.8"),
    ("xmlSaveDoc", "LIBXML2_2.6.8"),
    ("xmlSaveToBuffer", "LIBXML2_2.6.23"),
    ("xmlSaveTree", "LIBXML2_2.6.8"),
    ("xmlSetExternalEntityLoader", "LIBXML2_2.4.30"),
    ("xmlSetGenericErrorFunc", "LIBXML2_2.4.30"),
    ("xmlSetStructuredErrorFunc", "LIBXML2_2.6.0"),
    ("xmlStrchr", "LIBXML2_2.4.30"),
    ("xmlStrcmp", "LIBXML2_2.4.30"),
    ("xmlStrdup", "LIBXML2_2.4.30"),
    ("xmlStrlen", "LIBXML2_2.4.30"),
    ("xmlStrncmp", "LIBXML2_2.4.30"),
    ("xmlStrstr", "LIBXML2_2.4.30"),
    ("xmlTextWriterEndElement", "LIBXML2_2.6.0"),
    ("xmlTextWriterStartElement", "LIBXML2_2.6.0"),
    ("xmlTextWriterWriteAttribute", "LIBXML2_2.6.0"),
    ("xmlTextWriterWriteBase64", "LIBXML2_2.6.0"),
    ("xmlTextWriterWriteBinHex", "LIBXML2_2.6.0"),
    ("xmlTextWriterWriteRaw", "LIBXML2_2.6.0"),
    ("xmlXPathCastBooleanToNumber", "LIBXML2_2.4.30"),
    ("xmlXPathCastBooleanToString", "LIBXML2_2.4.30"),
    ("xmlXPathCastNodeSetToString", "LIBXML2_2.4.30"),
    ("xmlXPathCastNodeToString", "LIBXML2_2.4.30"),
    ("xmlXPathCastNumberToString", "LIBXML2_2.4.30"),
    ("xmlXPathCompiledEval", "LIBXML2_2.4.30"),
    ("xmlXPathCtxtCompile", "LIBXML2_2.6.5"),
    ("xmlXPathFreeCompExpr", "LIBXML2_2.4.30"),
    ("xmlXPathFreeContext", "LIBXML2_2.4.30"),
    ("xmlXPathFreeObject", "LIBXML2_2.4.30"),
    ("xmlXPathNewContext", "LIBXML2_2.4.30"),
    ("xmlXPathRegisterNs", "LIBXML2_2.4.30"),
];
