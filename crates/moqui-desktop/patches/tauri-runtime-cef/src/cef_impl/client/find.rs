// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! MR Moqui patch: the results of a find in a web content browser's page (`BrowserHost::find`), to the application's
//! hook, which the published runtime wired to nothing.

use std::sync::Arc;

use cef::*;

wrap_find_handler! {
  pub struct TauriCefFindHandler {
    hook: Arc<crate::WebFindHook>,
  }

  impl FindHandler {
    fn on_find_result(
      &self,
      _browser: Option<&mut Browser>,
      identifier: ::std::os::raw::c_int,
      count: ::std::os::raw::c_int,
      _selection_rect: Option<&Rect>,
      active_match_ordinal: ::std::os::raw::c_int,
      final_update: ::std::os::raw::c_int,
    ) {
      (self.hook)(crate::WebFindResult {
        identifier,
        count,
        active: active_match_ordinal,
        final_update: final_update != 0,
      });
    }
  }
}
