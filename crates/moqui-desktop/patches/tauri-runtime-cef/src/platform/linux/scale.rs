// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! MR Moqui patch: the scale of a logical pixel on X11, which is the device scale factor
//! Chromium draws the pages at (patches/README.md).
//!
//! GDK's X11 backend scales by a whole number only (`GDK_SCALE`, `Gdk/WindowScalingFactor`),
//! so on a desktop at 125% the window's scale (`surface.scale()`, which winit's GTK backend
//! reports) is 1. A fractional desktop scale reaches X11 clients as a font DPI instead
//! (`Xft.dpi`, `Xft/DPI` or `Gdk/UnscaledDPI`, which GTK reads into `gtk-xft-dpi`), and
//! Chromium's GTK UI folds that into its device scale on X11 (`GtkUi::GetDisplayConfig`,
//! `ui/gtk/gtk_util.cc GetFontScale`): the monitor's GDK scale times `gtk-xft-dpi / 1024 / 96`,
//! rounded to 1/64. The runtime takes the same value as its own scale, reading the same GTK
//! settings in the same process, so that a logical pixel is a CSS pixel at zoom 100%, as it is
//! on macOS and Windows; and it hands that value to Chromium as `--force-device-scale-factor`,
//! so the two cannot part (Chromium would otherwise follow a DPI change while the app runs,
//! which the runtime does not).

use std::sync::OnceLock;

/// The switch that fixes Chromium's device scale factor.
pub(crate) const FORCE_DEVICE_SCALE_FACTOR: &str = "force-device-scale-factor";

/// The DPI a scale of 1 stands for (Chromium's `kDefaultDPI`).
const DEFAULT_DPI: f64 = 96.0;

static DEVICE_SCALE: OnceLock<f64> = OnceLock::new();

/// The scale of a logical pixel, once [`init`] has run.
pub(crate) fn device_scale() -> Option<f64> {
  DEVICE_SCALE.get().copied()
}

/// Chromium's device scale on X11 from GDK's whole scale and GTK's `gtk-xft-dpi` (1024ths of a
/// DPI, 0 or less when unset): `max(1, gdk_scale) * round(dpi / 96 * 64) / 64`.
pub(crate) fn chromium_device_scale(gdk_scale: i32, gtk_xft_dpi: i32) -> f64 {
  let font_scale = if gtk_xft_dpi > 0 {
    (f64::from(gtk_xft_dpi) / 1024.0 / DEFAULT_DPI * 64.0).round() / 64.0
  } else {
    1.0
  };
  f64::from(gdk_scale.max(1)) * font_scale
}

/// The scale the last `--force-device-scale-factor` in `args` gives Chromium, which keeps the
/// last value of a switch: its number, or 1 when that is not a positive number (Chromium's
/// `GetForcedDeviceScaleFactor` takes 1 for a value it cannot parse).
pub(crate) fn forced_scale<'a>(
  args: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
) -> Option<f64> {
  let mut forced = None;
  for (name, value) in args {
    // An entry with a value is a switch however it is spelled; one without is a switch only
    // spelled with its dashes (`append_command_line_args`), as `--name=value` on a command line.
    let (name, value) = match value {
      Some(value) => (name, value),
      None if name.starts_with('-') => name.split_once('=').unwrap_or((name, "")),
      None => continue,
    };
    if name.trim_start_matches('-') == FORCE_DEVICE_SCALE_FACTOR {
      let scale = value
        .parse::<f64>()
        .ok()
        .filter(|scale| scale.is_finite() && *scale > 0.0);
      forced = Some(scale.unwrap_or(1.0));
    }
  }
  forced
}

/// Sets the runtime's scale, once GTK is up (the event loop is built) and before CEF starts.
///
/// `forced` is a scale the application or the process command line already gives Chromium,
/// which the runtime then takes as its own; otherwise the runtime reads GTK's and returns the
/// switch that gives it to Chromium. Returns [`None`] when GTK has no display to read.
pub(crate) fn init(forced: Option<f64>) -> Option<(String, Option<String>)> {
  if let Some(scale) = forced {
    let _ = DEVICE_SCALE.set(scale);
    log::info!("logical pixel scale {scale}, from --{FORCE_DEVICE_SCALE_FACTOR}");
    return None;
  }
  let (gdk_scale, gtk_xft_dpi) = read_gtk()?;
  let scale = chromium_device_scale(gdk_scale, gtk_xft_dpi);
  let _ = DEVICE_SCALE.set(scale);
  log::info!(
    "logical pixel scale {scale} (GDK scale {gdk_scale}, gtk-xft-dpi {gtk_xft_dpi}), given to \
     Chromium as --{FORCE_DEVICE_SCALE_FACTOR}"
  );
  Some((
    format!("--{FORCE_DEVICE_SCALE_FACTOR}"),
    Some(scale.to_string()),
  ))
}

/// GDK's whole scale of the first monitor (X11 has one for the whole display, so every
/// monitor has the same; Chromium takes the primary one's) and GTK's `gtk-xft-dpi`.
fn read_gtk() -> Option<(i32, i32)> {
  use gtk::{gdk, prelude::*};

  let display = gdk::Display::default()?;
  let gdk_scale = display
    .monitors()
    .item(0)
    .and_then(|monitor| monitor.downcast::<gdk::Monitor>().ok())
    .map(|monitor| monitor.scale_factor())
    .unwrap_or(1);
  let gtk_xft_dpi = gtk::Settings::for_display(&display).gtk_xft_dpi();
  Some((gdk_scale, gtk_xft_dpi))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn device_scale_is_gdk_scale_times_the_font_scale() {
    // KDE at 125% under XWayland: GDK scale 1, Xft.dpi 120.
    assert_eq!(chromium_device_scale(1, 120 * 1024), 1.25);
    // GDK_SCALE=2 with the default DPI, and with the 125% DPI as well.
    assert_eq!(chromium_device_scale(2, 96 * 1024), 2.0);
    assert_eq!(chromium_device_scale(2, 120 * 1024), 2.5);
    assert_eq!(chromium_device_scale(1, 144 * 1024), 1.5);
    assert_eq!(chromium_device_scale(1, 192 * 1024), 2.0);
  }

  #[test]
  fn an_unset_dpi_or_scale_counts_as_one() {
    assert_eq!(chromium_device_scale(1, -1), 1.0);
    assert_eq!(chromium_device_scale(1, 0), 1.0);
    assert_eq!(chromium_device_scale(0, 96 * 1024), 1.0);
    assert_eq!(chromium_device_scale(2, -1), 2.0);
  }

  #[test]
  fn font_scale_is_rounded_to_a_64th() {
    // 110 DPI is 1.1458..., which Chromium keeps as 73/64.
    assert_eq!(chromium_device_scale(1, 110 * 1024), 73.0 / 64.0);
    // Xft.dpi 97 (an odd value some desktops write) is 1.0104..., 65/64.
    assert_eq!(chromium_device_scale(1, 97 * 1024), 65.0 / 64.0);
  }

  #[test]
  fn forced_scale_is_the_last_switch() {
    assert_eq!(
      forced_scale([("--force-device-scale-factor", Some("1.5"))]),
      Some(1.5)
    );
    assert_eq!(
      forced_scale([("--force-device-scale-factor=2", None)]),
      Some(2.0)
    );
    assert_eq!(
      forced_scale([("force-device-scale-factor", Some("1.25"))]),
      Some(1.25)
    );
    assert_eq!(
      forced_scale([
        ("--force-device-scale-factor", Some("1.5")),
        ("--other", None),
        ("--force-device-scale-factor", Some("2")),
      ]),
      Some(2.0)
    );
  }

  #[test]
  fn a_bad_forced_value_is_one_as_in_chromium() {
    assert_eq!(
      forced_scale([("--force-device-scale-factor", None)]),
      Some(1.0)
    );
    assert_eq!(
      forced_scale([("--force-device-scale-factor", Some("big"))]),
      Some(1.0)
    );
    assert_eq!(
      forced_scale([("--force-device-scale-factor", Some("-1"))]),
      Some(1.0)
    );
    assert_eq!(
      forced_scale([
        ("--force-device-scale-factor", Some("1.5")),
        ("--force-device-scale-factor", Some("0")),
      ]),
      Some(1.0)
    );
  }

  #[test]
  fn other_arguments_force_nothing() {
    assert_eq!(forced_scale([]), None);
    assert_eq!(forced_scale([("--force-device-scale", Some("2"))]), None);
    // A positional argument (a deep link) is not a switch.
    assert_eq!(forced_scale([("force-device-scale-factor=2", None)]), None);
    assert_eq!(
      forced_scale([("https://example.com/?force-device-scale-factor=2", None)]),
      None
    );
  }
}
