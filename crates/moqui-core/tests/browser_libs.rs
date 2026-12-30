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

//! The vendored browser libraries under `webroot/libs`: the manifest matches the files, and the Vue
//! compiler bundle runs in the script engine, quickjs-oxide (Spike 4 of `plans/archive/QvtServerStatic.md`).

use std::path::PathBuf;
use std::time::Instant;

use moqui_core::script::standalone::Standalone;
use sha2::{Digest, Sha256};

fn libs_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/webroot/screen/webroot/libs")
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

#[test]
fn every_file_in_the_manifest_exists_with_its_recorded_sha256() {
    let dir = libs_dir();
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("MANIFEST.json")).expect("MANIFEST.json")).unwrap();
    let selection = "fonts-extra/installed.json";
    let installed: Vec<String> =
        serde_json::from_slice(&std::fs::read(dir.join(selection)).expect("run ./moq build-js"))
            .expect("installed font packs");
    let mut listed: Vec<String> = vec!["MANIFEST.json".into(), selection.into()];
    let mut check = |path: &str, sha: &str, size: Option<u64>| {
        let bytes = std::fs::read(dir.join(path)).unwrap_or_else(|err| panic!("{path}: {err}"));
        assert_eq!(hex(&Sha256::digest(&bytes)), sha, "sha256 of {path}");
        if let Some(size) = size {
            assert_eq!(bytes.len() as u64, size, "size of {path}");
        }
        listed.push(path.to_string());
    };
    let notices = &manifest["notices"];
    check(
        notices["path"].as_str().unwrap(),
        notices["sha256"].as_str().unwrap(),
        None,
    );
    let libraries = manifest["libraries"].as_array().unwrap();
    assert!(libraries.len() >= 14);
    for lib in libraries {
        let id = lib["id"].as_str().unwrap();
        assert!(!lib["license"].as_str().unwrap().is_empty(), "{id} has no license");
        if id != "license-texts" {
            let source = lib["source"].as_str().unwrap();
            assert!(source.starts_with("https://"), "{id}");
            // a library that no registry has is kept in build/libs/assets, at the commit its source names
            if let Some(commit) = lib["commit"].as_str() {
                assert!(commit.len() == 40 && source.ends_with(commit), "{id}");
            } else {
                assert!(lib["tarballIntegrity"].as_str().unwrap().starts_with("sha512-"), "{id}");
            }
        }
        for file in lib["files"].as_array().unwrap() {
            if file["pack"]
                .as_str()
                .is_some_and(|pack| !installed.iter().any(|name| name == pack))
            {
                continue;
            }
            check(
                file["path"].as_str().unwrap(),
                file["sha256"].as_str().unwrap(),
                file["size"].as_u64(),
            );
        }
        for patch in lib["patches"].as_array().into_iter().flatten() {
            let path = patch["path"].as_str().expect("patch path");
            let bytes = std::fs::read(dir.join("../../../build/libs").join(path)).expect("reviewed patch");
            assert_eq!(hex(&Sha256::digest(bytes)), patch["sha256"].as_str().unwrap(), "{path}");
        }
    }
    // Nothing else sits in the tree: no source maps, tests, or docs.
    let mut found = Vec::new();
    let mut stack = vec![dir.clone()];
    while let Some(next) = stack.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                found.push(path.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    listed.sort();
    assert_eq!(
        found, listed,
        "files in libs/ that are not in MANIFEST.json, or the reverse"
    );
}

#[test]
fn the_manifest_licenses_are_the_reviewed_set() {
    let dir = libs_dir();
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("MANIFEST.json")).unwrap()).unwrap();
    for lib in manifest["libraries"].as_array().unwrap() {
        let id = lib["id"].as_str().unwrap();
        let license = lib["license"].as_str().unwrap();
        let reviewed = match id {
            "excalidraw" => "MIT AND MIT-Modern-Variant AND Apache-2.0 AND 0BSD AND CC0-1.0 AND Zlib AND OFL-1.1",
            name if name.starts_with("font-noto-sans") => "OFL-1.1",
            "fontawesome" => "OFL-1.1 AND MIT",
            "atkinson-next" | "atkinson-mono" => "OFL-1.1",
            // the Lab theme's fonts and font options (plans/archive/License-Review.md)
            "orbitron" | "barlow" => "OFL-1.1",
            // the map label fonts (Noto Sans from @fontsource/noto-sans)
            "mapfonts" => "OFL-1.1",
            // the TypeScript compiler of the dev-aide's type checker (plans/archive/design-dev-aide.md 5.4)
            "tom-select" | "material-icons" | "material-symbols" | "typescript" => "Apache-2.0",
            // with the OpenJPEG and PDFium JBIG2 decoders of scans (plans/archive/License-Review.md)
            "pdfjs" => "Apache-2.0 AND BSD-2-Clause AND BSD-3-Clause",
            // Mermaid 12 bundles elkjs (EPL-2.0 OR GPL-3.0-or-later, taken as EPL-2.0; plans/archive/License-Review.md)
            "mermaid" => "MIT AND ISC AND BSD-3-Clause AND Apache-2.0 AND EPL-2.0",
            "dompurify" => "MPL-2.0 OR Apache-2.0",
            "highlightjs" => "BSD-3-Clause",
            // ol, ol-mapbox-style, ol-pmtiles, pmtiles and what they bundle (libs/NOTICES.md, OPENLAYERS_PACKAGES), with the
            // lazy raster part's geotiff and its decoders (lerc Apache-2.0, pako's zlib port, xml-utils CC0) and proj4
            // (RASTER_PACKAGES; plans/archive/Maps.md P4c)
            "openlayers" => "BSD-2-Clause AND BSD-3-Clause AND ISC AND MIT AND Apache-2.0 AND Zlib AND CC0-1.0",
            "naturalearth" => "ISC",
            // the local Protomaps profile: styles generated by @protomaps/basemaps (BSD-3-Clause, a CC0 design with
            // Mapzen icon derivatives, MIT) and the basemaps-assets sprites (from tangrams/icons, MIT)
            "protomaps" => "BSD-3-Clause AND CC0-1.0 AND MIT",
            "vue-compiler-dom" => "MIT AND BSD-2-Clause",
            "matrix-sdk-crypto" => {
                "Apache-2.0 AND MIT AND BSD-3-Clause AND ISC AND Zlib AND Unicode-3.0 AND BSL-1.0 AND MPL-2.0"
            }
            // the package is MIT; the emoji data is Unicode's (Unicode License v3, libs/licenses/Unicode-3.0.txt)
            "emoji" => "MIT AND Unicode-3.0",
            "license-texts" => "n/a",
            _ => "MIT",
        };
        assert_eq!(
            license, reviewed,
            "{id}: license changed, review plans/archive/License-Review.md"
        );
    }
}

fn compiler_script() -> String {
    std::fs::read_to_string(libs_dir().join("vue/compiler-dom.cjs.js")).expect("compiler-dom.cjs.js")
}

/// Run `body` with the compiler bundle loaded in a runtime of its own.
fn with_compiler<R>(body: impl FnOnce(&Standalone) -> R) -> R {
    let js = Standalone::start(256 * 1024 * 1024, || false);
    let started = Instant::now();
    js.run(&compiler_script()).unwrap_or_else(|err| panic!("load: {err}"));
    eprintln!("compiler-dom bundle loaded in {:?}", started.elapsed());
    body(&js)
}

fn compile(js: &Standalone, template: &str) -> String {
    let source = format!(
        "VueCompilerDOM.compile({}, {{prefixIdentifiers: true, mode: 'function'}}).code",
        serde_json::to_string(template).unwrap()
    );
    js.text(&source).unwrap_or_else(|err| panic!("compile: {err}"))
}

#[test]
fn the_vue_compiler_bundle_compiles_with_prefix_identifiers() {
    with_compiler(|js| {
        let code = compile(js, r#"<div :a="b">{{c}}</div>"#);
        eprintln!("generated:\n{code}");
        assert!(code.contains("_ctx.b"), "{code}");
        assert!(code.contains("_toDisplayString(_ctx.c)"), "{code}");
        assert!(!code.contains("with ("), "prefixIdentifiers output has no with: {code}");
        assert!(!code.contains("new Function"));

        // A larger template: v-if, v-for, v-model, an event handler, a slot, a component.
        let code = compile(
            js,
            r#"<q-form @submit.prevent="save(row)"><q-input v-model="form.name" label="Name"/>
            <div v-if="rows.length"><q-item v-for="(row, i) in rows" :key="row.id" @click="pick(i)">{{ row.name | 0 }}</q-item></div>
            <template v-slot:after><q-btn label="Go"/></template></q-form>"#,
        );
        assert!(code.contains("_ctx.rows"), "{code}");
        assert!(code.contains("_resolveComponent(\"q-form\")"), "{code}");
        assert!(!code.contains("with ("));

        // The code is a body that takes Vue and returns the render function.
        let kind: String = js
            .text(&format!(
                "typeof (new Function('Vue', {}))({{}})",
                serde_json::to_string(&code).unwrap()
            ).replace("({})", "({toDisplayString(){},resolveComponent(){},openBlock(){},createBlock(){},createVNode(){},createElementBlock(){},createElementVNode(){},createCommentVNode(){},createTextVNode(){},withCtx(){},withModifiers(){},Fragment:1,renderList(){}})"))
            .unwrap_or_else(|err| panic!("evaluate: {err}"));
        assert_eq!(kind, "function");
    });
}

#[test]
fn a_bad_expression_is_reported_through_on_error() {
    with_compiler(|js| {
        let message: String = js
            .text(
                "var errors = []; VueCompilerDOM.compile('<div :a=\"b c\"></div>', {prefixIdentifiers: true, mode: 'function', onError: function (e) { errors.push(String(e.code) + ' ' + e.message); }}); errors.join('|')",
            )
            .unwrap_or_else(|err| panic!("compile: {err}"));
        assert!(!message.is_empty(), "an invalid expression must reach onError");
    });
}
