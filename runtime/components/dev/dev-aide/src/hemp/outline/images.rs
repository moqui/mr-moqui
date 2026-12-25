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

//! The attached wireframes of a Screen Outline (plans/Dev-HEMP.md §7.2, H20): images drawn elsewhere, kept beside the
//! outline and named for it (`outline/Pack.png`, `Pack-2.svg` for another state), listed, uploaded, removed and sent
//! for the screen to show with the policy that runs nothing in an SVG. The Overview counts them with [`image_of`].

use std::collections::HashSet;
use std::path::Path;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use super::{edit_of, name_of, outline_path};
use crate::audit::{self, Write};
use crate::hemp::{set_of, Set};
use crate::tier::Tier;
use crate::workspace::{sha256, text, Context};

// hemp: dev-aide:outline/Outlines
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_outline_image), get_outline_image)?;
    registry.service_function(
        moqui_core::service_location!(upload_outline_image),
        upload_outline_image,
    )?;
    registry.service_function(
        moqui_core::service_location!(remove_outline_image),
        remove_outline_image,
    )
}

/// The image files that are an outline's attached wireframe (H20), as the Overview counts them.
pub(crate) const IMAGE_EXTENSIONS: &[&str] = &["png", "svg", "jpg", "jpeg", "webp", "gif"];

/// Whether `file` is an image of the outline `stem` (`Pack.png`, `Pack-2.svg`).
pub(crate) fn image_of(stem: &str, file: &str) -> bool {
    beside(stem, file, IMAGE_EXTENSIONS)
}

/// Whether `file` is named for the outline `stem` with one of `extensions`: `<stem>.<ext>`, or `<stem>-<n>.<ext>` for
/// another state (an attached image, a layout sketch's `excalidraw`).
pub(crate) fn beside(stem: &str, file: &str, extensions: &[&str]) -> bool {
    let Some((name, extension)) = file.rsplit_once('.') else {
        return false;
    };
    if !extensions.contains(&extension.to_ascii_lowercase().as_str()) {
        return false;
    }
    match name.strip_prefix(stem) {
        Some("") => true,
        Some(rest) => rest
            .strip_prefix('-')
            .is_some_and(|number| !number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit())),
        None => false,
    }
}

/// The names of the images beside the outline `stem` in `dir` (its `outline/` directory), sorted.
pub(super) fn images_in(dir: &Path, stem: &str) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
                .filter(|name| image_of(stem, name))
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

/// The name of a new image of the outline `stem` with `extension`: `<stem>.<extension>` when the outline has no image
/// yet, else `<stem>-<n>.<extension>` with the first number from 2 no image of it has.
pub(crate) fn next_image_name(names: &[String], stem: &str, extension: &str) -> String {
    let numbered = |file: &str| -> Option<u32> {
        let (name, _) = file.rsplit_once('.')?;
        match name.strip_prefix(stem)? {
            "" => Some(1),
            rest => rest.strip_prefix('-')?.parse().ok(),
        }
    };
    let used: HashSet<u32> = names.iter().filter_map(|file| numbered(file)).collect();
    if used.is_empty() {
        return format!("{stem}.{extension}");
    }
    let mut number = 2;
    while used.contains(&number) {
        number += 1;
    }
    format!("{stem}-{number}.{extension}")
}

/// `bytes` written to a new file at `path` (`relative`, its path in its root, for the messages), created exclusively:
/// two uploads given the same name write one file and refuse the other, never one over the other. A file left half
/// written by a failed write is taken away.
///
/// # Errors
///
/// Returns an error when a fence refuses the write, the file is there already, or it cannot be written.
pub(crate) fn write_new(path: &Path, relative: &str, bytes: &[u8]) -> Result<(), LibError> {
    use std::io::Write as _;
    crate::workspace::unfenced(moqui_core::entity::fence::Effect::Resource, relative)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| LibError::new(format!("{relative}: {err}")))?;
    }
    let mut file = match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(LibError::new(format!("{relative} is there already")))
        }
        Err(err) => return Err(LibError::new(format!("{relative}: {err}"))),
    };
    if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(LibError::new(format!("{relative}: {err}")));
    }
    Ok(())
}

/// The extension an uploaded image is kept with, from its file name, checked against its first bytes: PNG, JPEG, GIF
/// and WebP by their signature, SVG as UTF-8 text with an `<svg` element.
///
/// # Errors
///
/// Returns an error when it is not one of those or its bytes are not what its name says.
pub(crate) fn image_extension(file_name: &str, bytes: &[u8]) -> Result<&'static str, LibError> {
    let extension = file_name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    let (kept, matches) = match extension.as_str() {
        "png" => ("png", bytes.starts_with(b"\x89PNG\r\n\x1a\n")),
        "jpg" | "jpeg" => ("jpg", bytes.starts_with(&[0xff, 0xd8, 0xff])),
        "gif" => ("gif", bytes.starts_with(b"GIF8")),
        "webp" => (
            "webp",
            bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        ),
        "svg" => (
            "svg",
            std::str::from_utf8(bytes).is_ok_and(|text| text.trim_start().starts_with('<') && text.contains("<svg")),
        ),
        _ => {
            return Err(LibError::new(format!(
                "an attached wireframe is an image: {}",
                IMAGE_EXTENSIONS.join(", ")
            )))
        }
    };
    if !matches {
        return Err(LibError::new(format!("{file_name} is not the image its name says")));
    }
    Ok(kept)
}

/// A content type of an image's extension.
fn content_type(extension: &str) -> &'static str {
    match extension {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "image/svg+xml",
    }
}

/// The image `name` of the outline of the parameters: its set, its path under `hemp/`, refused when it is no image of
/// that outline.
fn image_place(context: &Context, parameters: &Parameters) -> Result<(Set, String, String), LibError> {
    let set = set_of(context, parameters)?;
    let path = outline_path(&text(parameters, "outline"))?;
    let stem = name_of(&path).to_string();
    let name = text(parameters, "name");
    if !image_of(&stem, &name) {
        return Err(LibError::new(format!("{name} is no image of the outline {stem}")));
    }
    Ok((set, format!("outline/{name}"), name))
}

/// `get#HempOutlineImage`: an attached wireframe's bytes and content type, for the screen to send with the policy that
/// runs nothing in an SVG (as the Book's figures are sent).
fn get_outline_image(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let (set, path, name) = image_place(&context, parameters)?;
    let root = context.root(&set.root_id)?;
    let resolved = context.resolve(root, &set.relative(&path))?;
    let bytes = std::fs::read(&resolved.path).map_err(|err| LibError::new(format!("{name}: {err}")))?;
    let extension = name
        .rsplit_once('.')
        .map_or("", |(_, extension)| extension)
        .to_ascii_lowercase();
    let mut out = Parameters::new();
    out.insert("bytes".into(), Value::Bytes(bytes));
    out.insert("contentType".into(), Value::string(content_type(&extension)));
    out.insert("name".into(), Value::string(&name));
    Ok(out)
}

/// The bytes and file name of an upload parameter `file`: an uploaded file, or bytes with `fileName`.
fn upload_of(parameters: &Parameters) -> Result<(Vec<u8>, String), LibError> {
    match parameters.get("file") {
        Some(Value::Object(object)) => {
            let file = object
                .downcast::<moqui_core::web::multipart::UploadedFile>()
                .ok_or_else(|| LibError::new("choose the image to attach"))?;
            Ok((file.read_bytes()?, file.file_name.clone()))
        }
        Some(Value::Bytes(bytes)) => Ok((bytes.clone(), text(parameters, "fileName"))),
        _ => Err(LibError::new("choose the image to attach")),
    }
}

/// `upload#HempOutlineImage`: an attached wireframe (H20), an image drawn elsewhere kept beside its outline as
/// `outline/<Screen>.<ext>`, or `<Screen>-2.<ext>` and on for another state; PNG, JPEG, GIF, WebP or SVG, checked by its
/// first bytes, at most the editor's size limit. Not through the save pipeline, which writes text: the root's
/// confinement, the upstream lock and an audit row as a save has, and the file created exclusively ([`write_new`]),
/// never over another; an image is not reloaded or checked, since nothing reads it.
fn upload_outline_image(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, _) = edit_of(&context, parameters)?;
    let stem = name_of(&path).to_string();
    let (bytes, file_name) = upload_of(parameters)?;
    if bytes.len() as u64 > context.settings.max_edit_bytes {
        return Err(LibError::new(format!(
            "the image is over {} bytes",
            context.settings.max_edit_bytes
        )));
    }
    let extension = image_extension(&file_name, &bytes)?;
    let name = next_image_name(&images_in(&set.hemp_dir().join("outline"), &stem), &stem, extension);
    let root = context.root(&set.root_id)?;
    let resolved = context.resolve(root, &set.relative(&format!("outline/{name}")))?;
    context.may_write(root, &resolved.relative)?;
    write_new(&resolved.path, &resolved.relative, &bytes)?;
    let hash = sha256(&bytes);
    audit::record(
        &context.facade,
        &Write {
            action: "DAA_CREATE",
            root: &root.id,
            path: &resolved.relative,
            hash_after: Some(&hash),
            ..Write::default()
        },
    );
    let mut out = Parameters::new();
    out.insert("name".into(), Value::string(&name));
    out.insert("path".into(), Value::string(&resolved.relative));
    out.insert("hash".into(), Value::string(&hash));
    Ok(out)
}

/// `remove#HempOutlineImage`: an attached wireframe taken away (git has it), refused when it changed since it was read
/// (`hash`, when given).
fn remove_outline_image(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, name) = image_place(&context, parameters)?;
    let root = context.root(&set.root_id)?;
    let resolved = context.resolve(root, &set.relative(&path))?;
    context.may_write(root, &resolved.relative)?;
    let bytes = std::fs::read(&resolved.path).map_err(|err| LibError::new(format!("{name}: {err}")))?;
    let hash = sha256(&bytes);
    let asked = text(parameters, "hash");
    if !asked.trim().is_empty() && asked.trim() != hash {
        return Err(LibError::new(format!("{name} changed since it was read; reload")));
    }
    crate::workspace::unfenced(moqui_core::entity::fence::Effect::Resource, &resolved.relative)?;
    crate::workspace::delete_entry(&resolved).map_err(|err| LibError::new(format!("{name}: {err}")))?;
    audit::record(
        &context.facade,
        &Write {
            action: "DAA_DELETE",
            root: &root.id,
            path: &resolved.relative,
            hash_before: Some(&hash),
            ..Write::default()
        },
    );
    let mut out = Parameters::new();
    out.insert("name".into(), Value::string(&name));
    Ok(out)
}

#[cfg(test)]
#[path = "images_tests.rs"]
mod tests;
