// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(any(
  target_os = "linux",
  target_os = "dragonfly",
  target_os = "freebsd",
  target_os = "netbsd",
  target_os = "openbsd"
))]
pub mod linux;

use tauri_runtime::dpi::{PhysicalRect, Position, Size};
use winit::monitor::MonitorHandle;

/// MR Moqui patch: the scale of a logical pixel where it is not the windowing system's, which
/// is on X11, where GDK's scale is whole and Chromium's is not (`linux::scale`).
#[cfg(any(
  target_os = "linux",
  target_os = "dragonfly",
  target_os = "freebsd",
  target_os = "netbsd",
  target_os = "openbsd"
))]
pub(crate) fn device_scale() -> Option<f64> {
  linux::scale::device_scale()
}

/// MR Moqui patch: the scale of a logical pixel is the windowing system's.
#[cfg(not(any(
  target_os = "linux",
  target_os = "dragonfly",
  target_os = "freebsd",
  target_os = "netbsd",
  target_os = "openbsd"
)))]
pub(crate) fn device_scale() -> Option<f64> {
  None
}

/// MR Moqui patch: the scale of a logical pixel in `window`, which is the device scale factor
/// of the pages it shows.
pub(crate) fn window_scale_factor(window: &dyn winit::window::Window) -> f64 {
  device_scale().unwrap_or_else(|| window.scale_factor())
}

/// MR Moqui patch: the scale of a logical pixel on `monitor`.
pub(crate) fn monitor_scale_factor(monitor: &MonitorHandle) -> f64 {
  device_scale().unwrap_or_else(|| monitor.scale_factor())
}

/// MR Moqui patch: a size for winit, which converts a logical one with its own scale: a
/// logical size is made physical with [`device_scale`] where there is one.
pub(crate) fn winit_size(size: Size) -> Size {
  match (size, device_scale()) {
    (Size::Logical(size), Some(scale)) => Size::Physical(size.to_physical(scale)),
    (size, _) => size,
  }
}

/// MR Moqui patch: a position for winit, as [`winit_size`].
pub(crate) fn winit_position(position: Position) -> Position {
  match (position, device_scale()) {
    (Position::Logical(position), Some(scale)) => Position::Physical(position.to_physical(scale)),
    (position, _) => position,
  }
}

pub(crate) trait MonitorExt {
  /// Get the work area of this monitor.
  ///
  /// TODO: upstream work-area support into winit and replace this native shim.
  fn work_area(&self) -> PhysicalRect<i32, u32>;
}

fn monitor_bounds(monitor: &MonitorHandle) -> PhysicalRect<i32, u32> {
  PhysicalRect {
    position: monitor.position().unwrap_or_default(),
    size: monitor
      .current_video_mode()
      .map(|video_mode| video_mode.size())
      .unwrap_or_default(),
  }
}

pub trait EventLoopExt {
  #[cfg(target_os = "macos")]
  fn set_activation_policy(&self, policy: tauri_runtime::ActivationPolicy);
  #[cfg(target_os = "macos")]
  fn set_dock_visibility(&self, visible: bool);
  #[cfg(target_os = "macos")]
  fn show_application(&self);
  #[cfg(target_os = "macos")]
  fn hide_application(&self);
  #[cfg(target_os = "macos")]
  fn set_progress_bar(&self, state: tauri_runtime::ProgressBarState);
  fn set_badge_count(&self, count: Option<i64>, desktop_filename: Option<String>);
  fn set_badge_label(&self, label: Option<String>);
  fn cursor_position(&self) -> tauri_runtime::Result<tauri_runtime::dpi::PhysicalPosition<f64>>;
}
