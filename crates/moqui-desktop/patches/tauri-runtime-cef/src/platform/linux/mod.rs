// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

mod event_loop;
mod monitor;
// MR Moqui patch: a logical pixel is Chromium's CSS pixel on X11 (patches/README.md)
pub(crate) mod scale;
mod taskbar;
mod utils;
mod webview;
mod window;

pub(crate) use window::CefX11Host;
