// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

fn main() {
  println!("cargo:rerun-if-changed=build.rs");
  // exposed to the build scripts of crates depending on this one as `DEP_TAURI_RUNTIME_CEF_RUNTIME`,
  // which is how `tauri-build` detects that the application uses the CEF runtime.
  println!("cargo:runtime=cef");
  // The CEF binary distribution `cef-dll-sys` resolved for this build, downloading it when it
  // was missing, passed on to the build scripts of crates depending on this one as
  // `DEP_TAURI_RUNTIME_CEF_CEF_DIR`: where the framework, `libcef` and the resources are.
  println!("cargo:rerun-if-env-changed=DEP_CEF_DLL_WRAPPER_CEF_DIR");
  if let Ok(cef_dir) = std::env::var("DEP_CEF_DLL_WRAPPER_CEF_DIR") {
    println!("cargo:cef_dir={cef_dir}");
    // MR Moqui patch: the Chromium of that distribution, which is a newer build of the line than the cef crate's constants
    // name when patches/download-cef takes one.
    let header = std::path::Path::new(&cef_dir).join("include/cef_version.h");
    println!("cargo:rerun-if-changed={}", header.display());
    let text = std::fs::read_to_string(&header).unwrap_or_default();
    let part = |name: &str| {
      text.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        (words.next() == Some("#define") && words.next() == Some(name)).then(|| words.next())?
      })
    };
    if let (Some(major), Some(minor), Some(build), Some(patch)) = (
      part("CHROME_VERSION_MAJOR"),
      part("CHROME_VERSION_MINOR"),
      part("CHROME_VERSION_BUILD"),
      part("CHROME_VERSION_PATCH"),
    ) {
      println!("cargo:rustc-env=CEF_CHROMIUM_VERSION={major}.{minor}.{build}.{patch}");
    }
  }
}
