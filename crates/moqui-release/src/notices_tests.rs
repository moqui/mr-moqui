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
use crate::testutil::scratch;

fn package(name: &str, license: &str, source: Option<&str>, manifest: &Path) -> Package {
    Package {
        name: name.to_string(),
        version: "1.0.0".to_string(),
        license: Some(license.to_string()),
        license_file: None,
        source: source.map(str::to_string),
        manifest: manifest.to_path_buf(),
        authors: vec!["Ann Author <ann@example.com>".to_string()],
    }
}

#[test]
fn cargo_trees_lines_give_each_crate_once() {
    let out = "moqui-ml-helper v0.1.0 (/src/crates/moqui-ml-helper)\n\
               ahash v0.8.15\n\
               candle-core v0.11.1 (https://github.com/moqui/candle?rev=f6d2#f6d24b08)\n\
               serde_derive v1.0.228 (proc-macro)\n\
               ahash v0.8.15 (*)\n\
               \n";
    let names: Vec<(String, String)> = tree_names(out).into_iter().collect();
    let want: Vec<(String, String)> = [
        ("ahash", "0.8.15"),
        ("candle-core", "0.11.1"),
        ("moqui-ml-helper", "0.1.0"),
        ("serde_derive", "1.0.228"),
    ]
    .iter()
    .map(|(n, v)| (n.to_string(), v.to_string()))
    .collect();
    assert_eq!(names, want);
}

#[test]
fn licence_files_are_found_by_name_and_code_is_not() {
    for name in [
        "LICENSE",
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "LICENCE.txt",
        "COPYING",
        "NOTICE.md",
        "license-ggml",
    ] {
        assert!(is_licence_name(name), "{name}");
    }
    for name in ["license.rs", "README.md", "Cargo.toml", "notices.json", "src"] {
        assert!(!is_licence_name(name), "{name}");
    }
    let dir = scratch("licence-files");
    for file in [
        "LICENSE-MIT",
        "LICENSE-ggml",
        "README.md",
        "license.rs",
        "LICENSES/Unicode-3.0.txt",
    ] {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "text").unwrap();
    }
    let found: Vec<String> = licence_files(&dir)
        .iter()
        .map(|p| p.strip_prefix(&dir).unwrap().display().to_string())
        .collect();
    assert_eq!(found, ["LICENSE-MIT", "LICENSE-ggml", "LICENSES/Unicode-3.0.txt"]);
}

#[test]
fn a_git_crate_takes_its_workspaces_licences_too_and_each_text_is_written_once() {
    // a git checkout as candle's: the licences at the workspace's root, a member with a notice of its own (ggml's)
    let root = scratch("notices-git");
    let checkout = root.join("candle");
    std::fs::create_dir_all(checkout.join("candle-vulkan-kernels")).unwrap();
    std::fs::create_dir_all(checkout.join("candle-nn")).unwrap();
    std::fs::write(checkout.join("Cargo.toml"), "[workspace]\nmembers = []\n").unwrap();
    std::fs::write(
        checkout.join("LICENSE-MIT"),
        "Copyright (c) candle\r\nMIT terms  \r\n\r\n",
    )
    .unwrap();
    std::fs::write(checkout.join("candle-vulkan-kernels/Cargo.toml"), "[package]\n").unwrap();
    std::fs::write(
        checkout.join("candle-vulkan-kernels/LICENSE-ggml"),
        "Copyright (c) The ggml authors",
    )
    .unwrap();
    std::fs::write(checkout.join("candle-nn/Cargo.toml"), "[package]\n").unwrap();
    // a crates.io crate with the same MIT text as candle's (written once) and one with no file at all
    std::fs::create_dir_all(root.join("same")).unwrap();
    std::fs::write(root.join("same/LICENSE"), "Copyright (c) candle\nMIT terms\n").unwrap();
    std::fs::create_dir_all(root.join("bare")).unwrap();
    let git = Some("git+https://github.com/moqui/candle?rev=f6d2#f6d24b08");
    let registry = Some("registry+https://github.com/rust-lang/crates.io-index");
    let crates: Vec<Linked> = [
        package(
            "candle-nn",
            "MIT OR Apache-2.0",
            git,
            &checkout.join("candle-nn/Cargo.toml"),
        ),
        package(
            "candle-vulkan-kernels",
            "MIT OR Apache-2.0",
            git,
            &checkout.join("candle-vulkan-kernels/Cargo.toml"),
        ),
        package("pulp-wasm-simd-flag", "MIT", registry, &root.join("bare/Cargo.toml")),
        package("same", "MIT", registry, &root.join("same/Cargo.toml")),
    ]
    .into_iter()
    .map(|package| Linked {
        texts: texts_of(&package),
        package,
    })
    .collect();
    assert_eq!(
        crates[0].texts,
        [(
            "LICENSE-MIT (its workspace's)".to_string(),
            "Copyright (c) candle\nMIT terms".to_string()
        )]
    );
    assert_eq!(crates[1].texts.len(), 2);
    assert!(crates[2].texts.is_empty());
    let text = render(
        "Third-party notices of moqui-ml-helper",
        "tree -p moqui-ml-helper",
        &[
            "moqui-ml".to_string(),
            "moqui-ml-helper".to_string(),
            "moqui-ml".to_string(),
        ],
        &crates,
    );
    assert!(text.starts_with("Third-party notices of moqui-ml-helper\n"), "{text}");
    assert!(
        text.contains("from the workspace's crates\n  moqui-ml, moqui-ml-helper."),
        "{text}"
    );
    assert!(text.contains("It links the 4 third-party crates below"), "{text}");
    assert_eq!(text.matches("MIT terms").count(), 1, "one copy of a text: {text}");
    assert!(
        text.contains("[1] candle-nn 1.0.0 LICENSE-MIT (its workspace's); candle-vulkan-kernels 1.0.0 LICENSE-MIT (its workspace's); same 1.0.0 LICENSE"),
        "{text}"
    );
    assert!(
        text.contains("[2] candle-vulkan-kernels 1.0.0 LICENSE-ggml\n"),
        "{text}"
    );
    assert!(text.contains("Copyright (c) The ggml authors"), "{text}");
    assert!(
        text.contains("candle-vulkan-kernels 1.0.0  MIT OR Apache-2.0  [1] [2]"),
        "{text}"
    );
    assert!(
        text.contains("pulp-wasm-simd-flag 1.0.0    MIT  no licence file: see the end"),
        "{text}"
    );
    assert!(
        text.contains("pulp-wasm-simd-flag 1.0.0 (MIT): Copyright (c) Ann Author <ann@example.com>"),
        "{text}"
    );
    assert!(text.contains("Permission is hereby granted, free of charge"), "{text}");
}

#[test]
fn a_texts_line_ends_and_blank_edges_do_not_make_it_another() {
    assert_eq!(normalize("\n\n  A  \r\nB\t\r\n\r\n"), "  A\nB");
    assert_eq!(normalize("\n \n"), "");
}

#[test]
fn the_tree_command_names_the_features_and_target_and_stays_offline() {
    let opts = Options {
        package: "moqui-ml-helper".to_string(),
        features: Some("vulkan".to_string()),
        target: Some("x86_64-pc-windows-msvc".to_string()),
        ..Options::default()
    };
    assert_eq!(
        command_of(&opts).join(" "),
        "tree -p moqui-ml-helper -e normal,no-proc-macro --prefix none --format {p} --features vulkan --target x86_64-pc-windows-msvc --locked --offline"
    );
    let plain = Options {
        package: "moqui-ml-helper".to_string(),
        features: Some(String::new()),
        ..Options::default()
    };
    assert!(!command_of(&plain).iter().any(|a| a == "--features"));
}

#[test]
fn a_binary_with_moqui_core_carries_the_password_lists_notice() {
    let with = render("T", "tree", &["moqui-core".to_string()], &[]);
    assert!(with.contains("Data in moqui-core: the common and breached passwords"), "{with}");
    assert!(with.contains("Copyright (c) 2018 Daniel Miessler"), "{with}");
    assert!(!render("T", "tree", &["moqui-lib".to_string()], &[]).contains("Miessler"));
}

#[test]
fn candles_cuda_and_metal_kernels_get_ggmls_notice_which_vulkans_carries() {
    let added = ported_notices("candle-kernels", &[]);
    assert_eq!(added.len(), 1);
    assert!(added[0].1.contains("Copyright (c) 2023-2026 The ggml authors"));
    assert_eq!(ported_notices("candle-metal-kernels", &[]).len(), 1);
    // once there, not again; and no other crate
    assert!(ported_notices("candle-kernels", &added).is_empty());
    assert!(ported_notices("candle-nn", &[]).is_empty());
    // candle-core's quantized CPU code ports ggml's too, so a CPU-only helper carries the notice
    assert_eq!(ported_notices("candle-core", &[]).len(), 1);
    // the text is candle-vulkan-kernels' LICENSE-ggml, so the notices print it once for all three
    assert_eq!(normalize(GGML_MIT), GGML_MIT);
}

#[test]
fn a_crates_deeper_licence_files_are_taken_by_name() {
    let dir = scratch("extra-files");
    std::fs::create_dir_all(dir.join("src/unicode_tables")).unwrap();
    std::fs::write(dir.join("src/unicode_tables/LICENSE-UNICODE"), "Unicode terms").unwrap();
    std::fs::write(dir.join("LICENSE-MIT"), "MIT terms").unwrap();
    assert_eq!(
        extra_files("regex-syntax", &dir),
        [dir.join("src/unicode_tables/LICENSE-UNICODE")]
    );
    assert!(extra_files("regex", &dir).is_empty());
    let package = package(
        "regex-syntax",
        "MIT OR Apache-2.0",
        Some("registry+x"),
        &dir.join("Cargo.toml"),
    );
    let labels: Vec<String> = texts_of(&package).into_iter().map(|(label, _)| label).collect();
    assert_eq!(labels, ["LICENSE-MIT", "src/unicode_tables/LICENSE-UNICODE"]);
}

#[test]
fn a_bare_crates_licence_is_read_from_any_spelling_of_its_expression() {
    let bare = |license: &str| package("bare", license, Some("registry+x"), Path::new("/nowhere/Cargo.toml"));
    assert!(names_licence(&bare("MIT/Apache-2.0"), "MIT"));
    assert!(names_licence(&bare("MIT/Apache-2.0"), "Apache-2.0"));
    assert!(names_licence(&bare("(Zlib OR Apache-2.0)"), "Apache-2.0"));
    assert!(!names_licence(&bare("MIT-0"), "MIT"));
    assert!(!names_licence(&bare("Apache-2.0 WITH LLVM-exception"), "MIT"));
    // the Apache text is written for a bare Apache crate, or pointed at when a crate's file already has it
    let lone = Linked {
        package: bare("Apache-2.0"),
        texts: Vec::new(),
    };
    let text = render("T", "tree", &[], std::slice::from_ref(&lone));
    assert!(text.contains("The Apache License 2.0, for those under it:"), "{text}");
    assert!(
        text.contains("TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION"),
        "{text}"
    );
    let with_file = Linked {
        package: package(
            "other",
            "Apache-2.0",
            Some("registry+x"),
            Path::new("/nowhere/Cargo.toml"),
        ),
        texts: vec![("LICENSE-APACHE".to_string(), normalize(APACHE_2_0))],
    };
    let text = render("T", "tree", &[], &[lone, with_file]);
    assert!(
        text.contains("The Apache License 2.0, for those under it, is [1] above."),
        "{text}"
    );
    assert_eq!(text.matches("TERMS AND CONDITIONS FOR USE").count(), 1, "{text}");
}
