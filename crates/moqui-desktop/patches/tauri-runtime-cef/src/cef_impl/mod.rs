// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

pub(crate) mod client;
pub(crate) mod cookie;
pub(crate) mod ipc;
pub(crate) mod preferences;
pub(crate) mod request_context;
pub(crate) mod request_handler;
// MR Moqui patch: shared with the macOS CEF helper (SEC-CLI-132)
pub(crate) mod web_content;
