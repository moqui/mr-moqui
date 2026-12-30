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

//! Pictures derived of photos, of videos and of covers, for a page of many: `org.moqui.media.MediaServices`
//! `get#DerivedPicture`, `make#DerivedPictures` and `remove#DerivedPictures` (their contract is in MediaServices.xml;
//! docs/interfaces/Media-Helper.md, Derived pictures).
//!
//! - [`pictures`] finds a picture or makes it, [`turns`] says whose turn it is, [`store`] keeps the files within a limit, and
//!   [`crate::service::images`] decodes and scales.
//! - **Access** is checked as the siblings of MediaServices check it, before anything is looked for ([`photo::location`]).
//!   The store checks nothing, and a content has the same key for everybody, so which content a file is of is what its
//!   storage answers, never what a caller says: with the tag of another's file anybody would get its picture.
//! - **In a build without the `image` feature** the access is checked and the answer is `notAvailable`.

pub(super) mod name;
#[cfg(feature = "image")]
mod pictures;
pub(super) mod store;
#[cfg(feature = "image")]
mod turns;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_lib::object::{to_plain_string, Value};

use self::name::{content_key, Name};
use self::store::Store;
use super::photo::{authz_disabled, location, refuse, values, Out, Parameters};
use super::util::param_text;
use crate::context::{ExecutionContext, ResourceFacade};
use crate::entity::EntityFacade;

/// The sizes: the longest side of a picture, in pixels.
const SIZES: [u32; 3] = [320, 960, 2048];
/// The longest that a request waits.
const MOST_SECONDS: u64 = 300;

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, get_derived_picture)?;
    rust_service!(map, make_derived_pictures)?;
    rust_service!(map, remove_derived_pictures)?;
    Ok(())
}

/// Bring the store within its limit and take away what a stopped server left. The files removed. For the daily
/// `expire#MediaVariants`.
#[must_use]
pub fn sweep() -> usize {
    match Store::open() {
        Ok(store) => store.sweep(),
        Err(why) => {
            tracing::error!("There is no store of derived pictures: {why}");
            0
        }
    }
}

/// Of what a picture is asked, its access checked.
struct Asked {
    location: String,
    /// When it is too late for an answer.
    until: Instant,
}

/// Why there is no picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Why {
    pub(super) code: String,
    pub(super) message: String,
}

impl Why {
    pub(super) fn new(code: &str, message: &str) -> Self {
        Self {
            code: code.to_string(),
            message: message.to_string(),
        }
    }

    /// The server could not, and the log says why.
    pub(super) fn failed(why: impl std::fmt::Display) -> Self {
        tracing::warn!("Nothing was made of a file: {why}");
        Self::new("failed", "The picture could not be made")
    }

    #[cfg(not(feature = "image"))]
    fn not_built() -> Self {
        Self::new("notAvailable", "Pictures are not made by this server")
    }

    /// The service's answer: a file that is not there is a refusal of the request, as the siblings have it, and all else
    /// no error, so a page of many goes on.
    pub(super) fn answer(&self) -> Out {
        if self.code == "notFound" {
            return refuse(&self.code, &self.message);
        }
        Ok(values([
            ("reasonCode", Some(Value::string(&self.code))),
            ("message", Some(Value::string(&self.message))),
        ]))
    }
}

fn number(value: &Value) -> Option<u64> {
    let text = to_plain_string(value);
    let text = text.trim();
    text.strip_suffix(".0").unwrap_or(text).parse().ok()
}

fn size_of(value: &Value) -> Option<u32> {
    let size = u32::try_from(number(value)?).ok()?;
    SIZES.contains(&size).then_some(size)
}

fn asked(parameters: &Parameters) -> Result<Asked, Out> {
    let location = location(parameters)?;
    let seconds = parameters.get("queueWaitSeconds").and_then(number).unwrap_or(0);
    Ok(Asked {
        location,
        until: Instant::now() + Duration::from_secs(seconds.min(MOST_SECONDS)),
    })
}

/// `get#DerivedPicture`: where the picture of a size is, made now when it was not there.
fn get_derived_picture(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let size = match parameters.get("size").map(size_of) {
        Some(Some(size)) => size,
        _ => return refuse("badRequest", "size is 320, 960 or 2048"),
    };
    let asked = match asked(parameters) {
        Ok(asked) => asked,
        Err(refused) => return refused,
    };
    #[cfg(feature = "image")]
    return pictures::get(&asked, size);
    #[cfg(not(feature = "image"))]
    {
        let _ = (asked.location, asked.until, size);
        Why::not_built().answer()
    }
}

/// `make#DerivedPictures`: the sizes of one file, made ahead by a job.
fn make_derived_pictures(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let mut sizes = match parameters.get("sizeList") {
        Some(Value::List(list)) if !list.is_empty() => match list.iter().map(size_of).collect::<Option<Vec<_>>>() {
            Some(sizes) => sizes,
            None => return refuse("badRequest", "sizeList has 320, 960 and 2048"),
        },
        _ => vec![SIZES[0]],
    };
    sizes.sort_unstable();
    sizes.dedup();
    let asked = match asked(parameters) {
        Ok(asked) => asked,
        Err(refused) => return refused,
    };
    #[cfg(feature = "image")]
    return pictures::make(&asked, &sizes);
    #[cfg(not(feature = "image"))]
    {
        let _ = asked;
        Why::not_built().answer()
    }
}

/// `work` with the store and the storages.
pub(super) fn with_store<T>(work: impl FnOnce(&Store, &ResourceFacade) -> Result<T, Why>) -> Result<T, Why> {
    let store = Store::open().map_err(|why| {
        tracing::error!("There is no store of derived pictures: {why}");
        Why::new("notAvailable", "Pictures are not kept by this server")
    })?;
    ExecutionContext::with_current(|ctx| Arc::clone(ctx.factory()))
        .ok_or_else(|| Why::failed("no execution context is entered"))
        .and_then(|factory| work(&store, factory.resource()))
}

/// Take away what is kept of the file, or of the content that had the `tag`. The files removed.
fn remove(asked: &Asked, tag: &str) -> Result<usize, Why> {
    with_store(|store, resources| {
        let key = match Name::of(&asked.location, resources, store) {
            Ok(name) => name.key,
            // the file went first: its content by the hash that the caller kept
            Err(why) if why.code == "notFound" => match tag.strip_prefix("sha256-") {
                Some(digest) => content_key(store, digest),
                None => return Err(why),
            },
            Err(why) => return Err(why),
        };
        #[cfg(feature = "image")]
        let content = match store.entry(&key) {
            Some(store::Entry::Of(content)) => store.forget(&content),
            _ => 0,
        };
        #[cfg(not(feature = "image"))]
        let content = 0;
        Ok(content + store.forget(&key))
    })
}

/// `remove#DerivedPictures`: what is kept of one content taken away, for a photo that is deleted for good.
fn remove_derived_pictures(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    if !authz_disabled() {
        return refuse(
            "notAllowed",
            "Derived pictures are removed only for a caller that checked its access (authorization disabled)",
        );
    }
    let asked = match asked(parameters) {
        Ok(asked) => asked,
        Err(refused) => return refused,
    };
    let tag = param_text(parameters, "contentTag");
    let removed = match remove(&asked, tag.trim()) {
        Ok(removed) => removed,
        Err(why) => return why.answer(),
    };
    Ok(values([(
        "removedCount",
        Some(Value::I32(i32::try_from(removed).unwrap_or(i32::MAX))),
    )]))
}

#[cfg(all(test, feature = "image"))]
mod tests;
