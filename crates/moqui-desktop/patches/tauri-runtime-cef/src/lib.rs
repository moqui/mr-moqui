// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

#![allow(clippy::arc_with_non_send_sync)]
#![allow(clippy::too_many_arguments)]

mod cef_impl;
// MR Moqui patch: the application's own screen picker (patches/README.md)
pub use cef_impl::client::{grant_next_desktop_capture, requesting_origin};
mod devtools;
mod dialog;
/// The `Last Version` breadcrumb in the root cache path, and what a rollback to an older CEF
/// does with the profile a newer one left there.
mod downgrade;
/// The diagnostic environment variables Chromium and CEF read, and the policy over them.
mod environment;
mod external_message_pump;
mod frame;
pub use dialog::{
  NativeDialogKind, NativeDialogObservation, NativeDialogSnapshot, NativeDialogToken,
};
pub use environment::DebugEnvironment;
mod frame_navigation;
/// The languages the user asked their operating system for.
mod locale;
mod macros;
mod offscreen;
pub use offscreen::{CursorHandler, Offscreen, OffscreenView};
mod platform;
mod popup;
mod runtime;
// `SandboxPolicy` itself is public API and lives in `runtime`; this module holds the
// decision behind it.
mod sandbox;
/// Helpers for the Chromium command line the runtime hands to CEF.
mod switches;
mod tauri_ext;
// MR Moqui patch: the application's hooks into a web content browser (patches/README.md)
mod web_hooks;
pub use web_hooks::*;
mod webview;
pub use devtools::{DevToolsMessageIdExhausted, allocate_devtools_message_id};
pub use frame::{FrameEvent, FrameEventHandler, FrameEventKind};
pub use frame_navigation::{FrameNavigationState, NativeDocumentToken};
mod window;
mod window_builder;
mod window_handle;

pub use cef::sys::CEF_API_VERSION_LAST;

// MR Moqui patch: keep web tabs disabled until CEF has initialized with the sandbox.
static SANDBOX_ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether CEF started with its process sandbox enabled.
pub fn sandbox_enabled() -> bool {
  SANDBOX_ENABLED.load(std::sync::atomic::Ordering::Acquire)
}

/// MR Moqui patch: the version of the Chromium this CEF build is, as `156.0.8078.96`.
pub fn chromium_version() -> String {
  format!(
    "{}.{}.{}.{}",
    cef::sys::CHROME_VERSION_MAJOR,
    cef::sys::CHROME_VERSION_MINOR,
    cef::sys::CHROME_VERSION_BUILD,
    cef::sys::CHROME_VERSION_PATCH
  )
}
#[cfg(target_os = "macos")]
pub use platform::macos::setup_application as prepare_macos_application;
pub use runtime::*;
pub use tauri_ext::*;
/// Marks the application entry point so non-browser CEF processes (renderer, GPU, ...) are handled.
pub use tauri_macros::cef_entry_point;
pub use webview::*;
pub use window::{CefWindowDispatcher, NativeWindowToken};
pub use window_builder::WindowBuilderWrapper;
