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

//! Desktop printing (plans/archive/Layout-Print.md, P1–2). A page identifies an authorized shipment file.
//! Only the host selects the queue, fetches the data and builds the native spool request.

use serde_json::Value;

pub(crate) mod host;
#[cfg(not(windows))]
#[path = "cups.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
mod settings;
mod spool;
#[cfg(test)]
mod tests;

const MAX_BYTES: usize = 32 * 1024 * 1024;
const UNCERTAIN: &str = "Uncertain: ";
const MISSING_SIZE: &str = "PNG requires width and height in mm";

#[derive(Debug)]
struct Request {
    path: String,
    item: String,
    role: &'static str,
    format: String,
    copies: u8,
    size: Option<(f64, f64)>,
    automatic: bool,
}

fn identifier(value: &str) -> bool {
    (1..=100).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:@-".contains(&c))
}

impl Request {
    fn parse(data: &Value) -> Result<Self, String> {
        let invalid = "Invalid shipment print request";
        let path = data["url"].as_str().ok_or(invalid)?;
        let (route, query) = path.split_once('?').ok_or(invalid)?;
        if path.len() > 1024 || query.contains([';', '#', '?']) {
            return Err(invalid.into());
        }
        let mut shipment = None;
        let mut label = None;
        let mut invoice = false;
        for (key, id) in url::form_urlencoded::parse(query.as_bytes()) {
            match key.as_ref() {
                "shipmentId" if shipment.is_none() && identifier(&id) => shipment = Some(id),
                "shipmentPackageLabelId" if label.is_none() && identifier(&id) => label = Some(id),
                "invoice" if !invoice && id == "true" => invoice = true,
                _ => return Err(invalid.into()),
            }
        }
        let shipment = shipment.ok_or(invalid)?;
        let item = data["itemId"].as_str().ok_or(invalid)?;
        if item.is_empty() || item.len() > 160 || item.chars().any(char::is_control) {
            return Err(invalid.into());
        }
        let automatic = data
            .get("automatic")
            .map_or(Some(false), Value::as_bool)
            .ok_or(invalid)?;
        // Reconstruct the entire URL. A reference can never select a different origin, arbitrary
        // path, filename, data payload, service, response mode or a redirect target.
        let mut path = format!("{route}?shipmentId={shipment}");
        let role = match route {
            "/apps/marble/Shipment/ShipmentDetail/printFile" => {
                let label = label.ok_or(invalid)?;
                let kind = if invoice { "invoice" } else { "label" };
                if automatic && item != format!("shipment-{kind}-{label}") {
                    return Err(invalid.into());
                }
                path.push_str(&format!("&shipmentPackageLabelId={label}"));
                if invoice {
                    path.push_str("&invoice=true");
                    "main"
                } else {
                    "label"
                }
            }
            "/fop/apps/marble/Shipment/ShipmentPick"
            | "/fop/apps/marble/Shipment/ShipmentPack"
            | "/fop/apps/marble/Shipment/ShipmentByPackage"
            | "/fop/apps/marble/Shipment/ShipmentInsert"
                if !automatic && !invoice && label.is_none() =>
            {
                "main"
            }
            _ => return Err(invalid.into()),
        };
        let format = data["format"].as_str().ok_or(invalid)?;
        if data["role"] != role
            || !matches!(format, "pdf" | "png" | "zpl" | "auto")
            || (role == "main" && !matches!(format, "pdf" | "auto"))
        {
            return Err("Incompatible document role or format".into());
        }
        let copies = data.get("copies").map_or(Some(1), Value::as_u64).ok_or(invalid)?;
        if !(1..=99).contains(&copies) || (automatic && copies != 1) {
            return Err(invalid.into());
        }
        let size = match (&data["widthMm"], &data["heightMm"]) {
            (Value::Null, Value::Null) => None,
            (width, height) => {
                let (w, h) = (width.as_f64().ok_or(invalid)?, height.as_f64().ok_or(invalid)?);
                if !(1.0..=1500.0).contains(&w) || !(1.0..=1500.0).contains(&h) {
                    return Err(invalid.into());
                }
                Some((w, h))
            }
        };
        Ok(Self {
            path,
            item: item.into(),
            role,
            format: format.into(),
            copies: copies as u8,
            size,
            automatic,
        })
    }

    fn queue<'a>(&self, settings: &'a Value, installed: &[String]) -> Result<&'a str, String> {
        if self.automatic && settings["automatic"] != true {
            return Err("Automatic desktop printing is disabled".into());
        }
        let queue = settings[self.role]
            .as_str()
            .ok_or_else(|| format!("Choose a {} printer", self.role))?;
        if !installed.iter().any(|name| name == queue) {
            return Err(format!("The selected {} printer is unavailable", self.role));
        }
        Ok(queue)
    }

    fn document(&self, data: &[u8], settings: &Value) -> Result<Format, String> {
        if data.len() > MAX_BYTES {
            return Err("Document too large".into());
        }
        let format = if data.starts_with(b"%PDF-") && data.windows(5).any(|w| w == b"%%EOF") {
            Format::Pdf(self.size)
        } else if data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
            let (w, h) = self.size.ok_or(MISSING_SIZE)?;
            let pixels = |start| -> Result<u32, String> {
                let n = data
                    .get(start..start + 4)
                    .and_then(|b| b.try_into().ok())
                    .map(u32::from_be_bytes);
                n.filter(|p| (1..=20000).contains(p))
                    .ok_or_else(|| "Invalid PNG dimensions".into())
            };
            let (x, y) = (pixels(16)?, pixels(20)?);
            let (dx, dy) = (f64::from(x) * 25.4 / w, f64::from(y) * 25.4 / h);
            if x * y > 40_000_000 || (dx - dy).abs() > dx * 0.02 || !(36.0..=2400.0).contains(&dx) {
                return Err("Check PNG dimensions and aspect ratio".into());
            }
            Format::Png {
                width: w,
                height: h,
                dpi: dx.round() as u32,
            }
        } else if zpl_label(data) {
            Format::Zpl
        } else {
            return Err("Unsupported print data".into());
        };
        if (self.format != "auto" && self.format != format.name())
            || (self.role == "main" && !matches!(format, Format::Pdf(_)))
        {
            return Err("The document format did not match the requested file".into());
        }
        if format == Format::Zpl && settings["zpl"] != true {
            return Err("Select a ZPL II compatible Label printer or download the file".into());
        }
        Ok(format)
    }
}

#[derive(Debug, PartialEq)]
enum Format {
    Pdf(Option<(f64, f64)>),
    Png { width: f64, height: f64, dpi: u32 },
    Zpl,
}

impl Format {
    fn name(&self) -> &'static str {
        match self {
            Self::Pdf(_) => "pdf",
            Self::Png { .. } => "png",
            Self::Zpl => "zpl",
        }
    }
}

// Permit one self-contained carrier label. No device commands, file operations, format recalls,
// multiple labels, persistent configuration, command-prefix changes or binary command streams.
fn zpl_label(bytes: &[u8]) -> bool {
    if !bytes.iter().all(|c| matches!(*c, b' '..=b'}' | b'\n' | b'\r')) {
        return false;
    }
    let Some(body) = std::str::from_utf8(bytes)
        .ok()
        .map(str::trim)
        .and_then(|s| s.strip_prefix("^XA"))
        .and_then(|s| s.strip_suffix("^XZ"))
    else {
        return false;
    };
    let mut content = false;
    for field in body.trim().split('^').skip(1) {
        match field.get(..2) {
            Some("FD" | "GF") => content = true,
            Some("PQ") if matches!(field.trim(), "PQ1" | "PQ1,0,1,Y" | "PQ1,0,1,N") => (),
            Some(
                "FO" | "FS" | "FT" | "FX" | "FH" | "FR" | "FW" | "FB" | "FP" | "GB" | "GD" | "GC" | "GE" | "LL" | "LH"
                | "LS" | "LT" | "PW" | "PO" | "CI" | "CF" | "BY" | "BC" | "BD" | "B3" | "B7" | "B8" | "BE" | "BQ"
                | "BX" | "BU" | "A0" | "AA" | "AB" | "AC" | "AD" | "AE" | "AF" | "AG" | "AH",
            ) => (),
            _ => return false,
        }
    }
    body.trim().starts_with('^') && content
}

type Receipt = Result<Option<String>, String>;

trait Spooler {
    fn installed(&self) -> Result<Vec<String>, String>;
    fn submit(&self, queue: &str, role: &str, format: &Format, copies: u8, data: &[u8]) -> Receipt;
}

struct Native;

/// Validate before reserving an automatic item. After reservation an interrupted submission is
/// uncertain, so a refresh cannot enqueue it twice.
fn submit(
    spooler: &impl Spooler,
    settings: &Value,
    job: &Request,
    data: &[u8],
    reserve: impl FnOnce() -> Result<(), String>,
) -> Receipt {
    let queue = job.queue(settings, &spooler.installed()?)?;
    let format = job.document(data, settings)?;
    reserve()?;
    spooler.submit(queue, job.role, &format, job.copies, data)
}
