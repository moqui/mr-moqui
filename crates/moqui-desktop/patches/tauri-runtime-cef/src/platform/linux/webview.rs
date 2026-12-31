// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use cef::ImplBrowserHost;
use std::os::raw::c_ulong;
use tauri_runtime::dpi::{PhysicalPosition, PhysicalSize, Rect};
use tauri_utils::config::Color;
use x11_dl::xlib;

use crate::{webview::AppWebview, window::AppWindow};

use super::utils::{atom, with_cef_display};

impl AppWebview {
  pub(crate) fn native_parent_matches(&self, parent: &AppWindow) -> Option<bool> {
    let xid = self.host.window_handle();
    if xid == 0 {
      return None;
    }
    with_cef_display(None, |xlib, display| unsafe {
      let mut root = 0;
      let mut native_parent = 0;
      let mut children = std::ptr::null_mut();
      let mut count = 0;
      let status = (xlib.XQueryTree)(
        display,
        xid as xlib::Window,
        &mut root,
        &mut native_parent,
        &mut children,
        &mut count,
      );
      if !children.is_null() {
        (xlib.XFree)(children.cast());
      }
      // Browsers are created under (and reparented into) the X11 host, not the GTK toplevel.
      (status != 0).then_some(native_parent == parent.cef_host_handle() as xlib::Window)
    })
  }

  pub(crate) fn native_visible(&self) -> Option<bool> {
    let xid = self.host.window_handle();
    if xid == 0 {
      return None;
    }
    with_cef_display(None, |xlib, display| unsafe {
      let mut attributes = std::mem::MaybeUninit::<xlib::XWindowAttributes>::uninit();
      if (xlib.XGetWindowAttributes)(display, xid as xlib::Window, attributes.as_mut_ptr()) == 0 {
        return None;
      }
      // XGetWindowAttributes initializes the complete structure on success.
      Some(attributes.assume_init().map_state == xlib::IsViewable)
    })
  }

  fn xid(&self) -> xlib::Window {
    let xid = self.host.window_handle();
    assert_ne!(xid, 0, "failed to get XID");
    xid as xlib::Window
  }

  pub(crate) fn set_background_color(&self, color: Option<Color>) {
    let _ = (self, color);
    // Native child-window background is not equivalent to Chromium's rendered
    // background. Creation still applies BrowserSettings.
  }

  pub(crate) fn bounds(&self) -> Option<Rect> {
    if let Some(view) = &self.offscreen {
      return Some(view.bounds());
    }
    // MR Moqui patch: the bounds asked for, not the X11 window's, which may be a pixel short so
    // that Chromium sizes it right (`apply_physical_bounds`): read back into `set_bounds` (a
    // move, a reparent) the window's would shrink a little more each time.
    if let Some((x, y, width, height)) = self.requested_bounds.get() {
      return Some(Rect {
        position: PhysicalPosition::new(x, y).into(),
        size: PhysicalSize::new(width.max(1) as u32, height.max(1) as u32).into(),
      });
    }
    let xid = self.xid();

    with_cef_display(None, |xlib, display| unsafe {
      let mut root: xlib::Window = 0;
      let mut x: i32 = 0;
      let mut y: i32 = 0;
      let mut width: u32 = 0;
      let mut height: u32 = 0;
      let mut border_width: u32 = 0;
      let mut depth: u32 = 0;

      if (xlib.XGetGeometry)(
        display,
        xid,
        &mut root,
        &mut x,
        &mut y,
        &mut width,
        &mut height,
        &mut border_width,
        &mut depth,
      ) == 0
      {
        return None;
      }

      Some(Rect {
        position: PhysicalPosition::new(x, y).into(),
        size: PhysicalSize::new(width, height).into(),
      })
    })
  }

  pub(crate) fn reparent(&self, parent: &AppWindow) {
    let xid = self.xid();
    // Linux reparents into the GTK content-area X11 host, unlike Windows/macOS
    // where the CEF host handle is the native window/view.
    let parent_xid = parent.cef_host_handle();

    with_cef_display((), |xlib, display| unsafe {
      (xlib.XReparentWindow)(display, xid, parent_xid as xlib::Window, 0, 0);
      (xlib.XMapRaised)(display, xid);
    });
  }

  pub(crate) fn apply_visible(&self, visible: bool) {
    let xid = self.xid();

    with_cef_display((), |xlib, display| unsafe {
      let net_wm_state = atom(xlib, display, "_NET_WM_STATE");
      const PROP_MODE_REPLACE: i32 = 0;

      if visible {
        (xlib.XChangeProperty)(
          display,
          xid,
          net_wm_state,
          xlib::XA_ATOM,
          32,
          PROP_MODE_REPLACE,
          std::ptr::null(),
          0,
        );
        (xlib.XMapWindow)(display, xid);
      } else {
        let hidden: [c_ulong; 1] = [atom(xlib, display, "_NET_WM_STATE_HIDDEN")];
        (xlib.XChangeProperty)(
          display,
          xid,
          net_wm_state,
          xlib::XA_ATOM,
          32,
          PROP_MODE_REPLACE,
          hidden.as_ptr() as *const u8,
          1,
        );
        (xlib.XUnmapWindow)(display, xid);
      }
    });
  }

  pub(crate) fn apply_physical_bounds(&self, scale: f64, x: i32, y: i32, width: i32, height: i32) {
    let xid = self.xid();
    self.requested_bounds.set(Some((x, y, width, height)));

    with_cef_display((), |xlib, display| unsafe {
      // MR Moqui patch: Chromium takes the window's DIP size from its root position, so a
      // window off the scale's grid is sized to come out as long as one on it
      // (`scale::chromium_window_length`, patches/README.md). Finding the root position costs
      // two round trips (`root_origin`), at a scale above 1 only.
      let (width, height) = match (scale > 1.0)
        .then(|| root_origin(xlib, display, xid, x, y))
        .flatten()
      {
        Some((root_x, root_y)) => (
          super::scale::chromium_window_length(root_x, width, scale),
          super::scale::chromium_window_length(root_y, height, scale),
        ),
        None => (width, height),
      };
      (xlib.XMoveResizeWindow)(
        display,
        xid,
        x,
        y,
        width.max(1) as u32,
        height.max(1) as u32,
      );
      // `with_cef_display` issues an `XFlush` once the closure returns, so a blocking `XSync`
      // round-trip here would stall every resize frame; above a scale of 1 `root_origin`'s two
      // round trips are paid anyway, once per view resized.
    });
  }

  /// MR Moqui patch: move X11's keyboard focus to this view. Chromium activates its window by asking the window
  /// manager, which leaves a child window alone, so between two views of a window the keyboard stayed with the first.
  /// Only from the same toplevel: a view focused while another application has the keyboard does not take it.
  pub(crate) fn take_keyboard(&self) {
    let xid = self.host.window_handle() as xlib::Window;
    if xid == 0 || self.offscreen.is_some() || self.native_visible() != Some(true) {
      return;
    }
    with_cef_display((), |xlib, display| unsafe {
      let (mut focus, mut revert) = (0, 0);
      (xlib.XGetInputFocus)(display, &mut focus, &mut revert);
      // none and the pointer's root are no window (None and PointerRoot)
      if focus > 1 && focus != xid && toplevel_of(xlib, display, focus) == toplevel_of(xlib, display, xid) {
        (xlib.XSetInputFocus)(display, xid, xlib::RevertToParent, xlib::CurrentTime);
      }
    });
  }

  /// MR Moqui patch: the bounds last asked for applied again, which sizes the window for its
  /// root position now (`apply_physical_bounds`).
  pub(crate) fn reapply_physical_bounds(&self, scale: f64) {
    if self.offscreen.is_some() {
      return;
    }
    if let Some((x, y, width, height)) = self.requested_bounds.get() {
      self.host.notify_move_or_resize_started();
      self.apply_physical_bounds(scale, x, y, width, height);
      self.host.was_resized();
    }
  }
}

/// MR Moqui patch: the ancestor of `xid` that is the root window's child (the toplevel, or its frame under a window
/// manager that makes one), `None` for a window that has gone.
unsafe fn toplevel_of(xlib: &xlib::Xlib, display: *mut xlib::Display, xid: xlib::Window) -> Option<xlib::Window> {
  let mut window = xid;
  loop {
    let (mut root, mut parent, mut count) = (0, 0, 0);
    let mut children = std::ptr::null_mut();
    // SAFETY: as the caller's: CEF's open display, and the child list is freed once.
    let found = unsafe {
      let found = (xlib.XQueryTree)(display, window, &mut root, &mut parent, &mut children, &mut count);
      if !children.is_null() {
        (xlib.XFree)(children.cast());
      }
      found
    };
    if found == 0 || parent == 0 {
      return None;
    }
    if parent == root {
      return Some(window);
    }
    window = parent;
  }
}

/// MR Moqui patch: where `(x, y)` of the parent of `xid` is on the root window, which is the
/// origin `xid` has once moved there. Two round trips.
unsafe fn root_origin(
  xlib: &xlib::Xlib,
  display: *mut xlib::Display,
  xid: xlib::Window,
  x: i32,
  y: i32,
) -> Option<(i32, i32)> {
  let mut root: xlib::Window = 0;
  let mut parent: xlib::Window = 0;
  let mut children = std::ptr::null_mut();
  let mut count = 0;
  let status = unsafe {
    (xlib.XQueryTree)(
      display,
      xid,
      &mut root,
      &mut parent,
      &mut children,
      &mut count,
    )
  };
  if !children.is_null() {
    unsafe { (xlib.XFree)(children.cast()) };
  }
  if status == 0 || parent == 0 {
    return None;
  }
  let (mut root_x, mut root_y) = (0, 0);
  let mut child: xlib::Window = 0;
  let translated = unsafe {
    (xlib.XTranslateCoordinates)(
      display,
      parent,
      root,
      x,
      y,
      &mut root_x,
      &mut root_y,
      &mut child,
    )
  };
  (translated != 0).then_some((root_x, root_y))
}
