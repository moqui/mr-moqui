// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! The bundler's tests of the helper, and the key of web content the browser process sets.

use super::{API_VERSION_SWITCH, child_process_api_version};

fn version(args: &[&str]) -> Option<i32> {
  child_process_api_version(args.iter().map(std::ffi::OsString::from))
}

#[test]
fn reads_the_version_the_browser_process_passed() {
  let arg = format!("--{API_VERSION_SWITCH}=15101");
  assert_eq!(version(&["app", "--type=renderer", &arg]), Some(15101));
  assert_eq!(version(&["app", &arg, "--type=gpu-process"]), Some(15101));
}

#[test]
fn absent_or_garbage_means_the_default() {
  assert_eq!(version(&["app", "--type=renderer"]), None);
  assert_eq!(
    version(&["app", "--type=renderer", "--tauri-cef-api-version=latest"]),
    None
  );
}

#[test]
fn a_browser_process_ignores_the_switch() {
  assert_eq!(version(&["app", "--tauri-cef-api-version=15101"]), None);
}

/// scripts/moq/desktop.sh checks a bundle's helpers by this key, which the helper's binary carries.
#[test]
fn the_web_content_key_is_the_runtime_s() {
  assert_eq!(super::web_content::WEB_CONTENT_EXTRA_INFO, "mr-moqui:web-content");
}
