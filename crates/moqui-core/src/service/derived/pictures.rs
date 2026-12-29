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

//! A picture found in the store, or made and put there.
//!
//! **Names.** Pictures are kept under the SHA-256 of the bytes they were made of. A name leads to it without the file being
//! read ([`Name`]): what the storage answers that the file's present content is, by [`ContentKind`]. A true content address
//! holds wherever the file is. The size and time of a file on a disk, which two files may share, and whatever is not known to
//! be an address, hold only together with the location: else somebody could be shown the picture of another's file. A file
//! that was moved on a disk is read once more, found by its hash, and not decoded. A caller's tag names nothing, but for what is
//! to be removed after its file went.

use std::time::Instant;

use moqui_lib::object::{to_plain_string, Value};
use sha2::{Digest, Sha256};

use super::store::{Entry, Picture, Store};
use super::turns::{Busy, Turns, Who};
use super::{Asked, Out, Why, SIZES};
use crate::context::{split_version, ContentKind, Error, ErrorKind, ExecutionContext, Opened, ResourceFacade};
use crate::service::images::{self, scaled};
use crate::service::photo::values;

static TURNS: Turns = Turns::new();

/// How much of a file is read to see what it is.
const HEAD: usize = 1024;
/// The side of the poster that is asked of the media helper: every size is made of it.
const POSTER_SIDE: i32 = 2048;

fn busy() -> Why {
    Why::new("busy", "The server is making other pictures; try again in a moment")
}

fn unsupported() -> Why {
    Why::new("unsupported", "The file is not of a kind that a picture is made of")
}

fn not_found() -> Why {
    Why::new("notFound", "File not found")
}

fn failed(why: impl std::fmt::Display) -> Why {
    tracing::warn!("A derived picture was not made: {why}");
    Why::new("failed", "The picture could not be made")
}

/// A storage's answer that is no file: not there, or a storage that this server does not reach now.
fn unread(err: &Error) -> Why {
    match err.kind() {
        ErrorKind::NotFound => not_found(),
        ErrorKind::Unavailable => Why::new("notAvailable", err.message()),
        _ => failed(err.message()),
    }
}

impl From<Busy> for Why {
    fn from(_: Busy) -> Self {
        busy()
    }
}

/// Whether another try soon would fail again.
fn lasting(why: &Why) -> bool {
    ["badInput", "unsupported", "refused"].contains(&why.code.as_str())
}

/// What leads to a content without its file being read.
struct Name {
    key: String,
    /// The storage's tag of the present content, or its size and time; none where it says neither, and the file is read
    /// each time.
    tag: Option<String>,
}

impl Name {
    fn of(asked: &Asked, resources: &ResourceFacade, store: &Store) -> Result<Self, Why> {
        let location = &asked.location;
        let address = resources.content_address(location).map_err(|err| unread(&err))?;
        let (key, tag) = match address {
            Some(address) => {
                let key = match address.kind {
                    ContentKind::ContentBlob | ContentKind::Digest | ContentKind::GitLfs => {
                        content_key(store, &address.id)
                    }
                    ContentKind::GitObject => store.key(&format!("git\n{}", address.id)),
                    ContentKind::FileTime => file_key(store, location, &address.tag),
                };
                (key, Some(address.tag))
            }
            None => {
                let tag = tag_of(&open(resources, location)?);
                (file_key(store, location, tag.as_deref().unwrap_or_default()), tag)
            }
        };
        Ok(Self { key, tag })
    }

    /// Whether `opened` is the tag of what this names: the file may have changed since.
    fn is_of(&self, opened: Option<&str>) -> bool {
        self.tag.is_some() && self.tag.as_deref() == opened
    }
}

/// The key of a file by a tag that is no address of its content.
fn file_key(store: &Store, location: &str, tag: &str) -> String {
    store.key(&format!("file\n{location}\n{tag}"))
}

fn content_key(store: &Store, digest: &str) -> String {
    store.key(&format!("sha256\n{digest}"))
}

/// The tag of an opened file: its storage's, else its size and time.
fn tag_of(opened: &Opened) -> Option<String> {
    let of_time = || Some(format!("{}-{}", opened.stat.size, opened.stat.last_modified?));
    opened.source.tag().or_else(of_time)
}

fn open(resources: &ResourceFacade, location: &str) -> Result<Opened, Why> {
    resources
        .open(location)
        .map_err(|err| unread(&err))?
        .filter(|opened| opened.stat.is_file)
        .ok_or_else(not_found)
}

/// The size that `side` is kept as for a picture of those sides: larger sizes of a small one are the same picture.
fn kept_as(picture: &Picture, side: u32) -> u32 {
    let longest = picture.width.max(picture.height);
    SIZES
        .into_iter()
        .find(|size| *size >= longest)
        .map_or(side, |size| size.min(side))
}

/// Pictures that are there.
pub(super) struct Found {
    picture: Picture,
    /// Where each size asked for is.
    pub(super) locations: Vec<String>,
    pub(super) made: bool,
}

/// What the store has under `key`: every one of `sides`, or none; or the failure that is kept.
fn look(store: &Store, key: &str, sides: &[u32]) -> Result<Option<Found>, Why> {
    let Some((content, picture)) = known(store, key)? else {
        return Ok(None);
    };
    let locations = sides
        .iter()
        .map(|side| store.picture(&content, kept_as(&picture, *side), &picture.suffix))
        .collect::<Option<Vec<_>>>();
    Ok(locations.map(|locations| Found {
        picture,
        locations,
        made: false,
    }))
}

/// The content that `key` leads to, and what is known of it.
fn known(store: &Store, key: &str) -> Result<Option<(String, Picture)>, Why> {
    let (content, entry) = match store.entry(key) {
        Some(Entry::Of(content)) => {
            let entry = store.entry(&content);
            (content, entry)
        }
        entry => (key.to_string(), entry),
    };
    match entry {
        Some(Entry::Picture(picture)) => Ok(Some((content, picture))),
        Some(Entry::Failed { code, message }) => Err(Why { code, message }),
        _ => Ok(None),
    }
}

/// Every one of `need`, found or made; what is made is each of `make` that is not there.
pub(super) fn obtain(
    turns: &Turns,
    store: &Store,
    resources: &ResourceFacade,
    asked: &Asked,
    who: Who,
    need: &[u32],
    make: &[u32],
) -> Result<Found, Why> {
    let name = Name::of(asked, resources, store)?;
    let work = Work {
        turns,
        store,
        resources,
        asked,
        name: &name,
        who,
    };
    loop {
        if let Some(found) = look(store, &name.key, need)? {
            return Ok(found);
        }
        let Some(_making) = turns.begin(&name.key, who, asked.until)? else {
            continue;
        };
        // one that was made between the look and the turn
        if let Some(found) = look(store, &name.key, need)? {
            return Ok(found);
        }
        let (content, made) = work.pictures(make)?;
        let found = look(store, &content, need)?.ok_or_else(|| failed("the store did not keep it"))?;
        return Ok(Found { made, ..found });
    }
}

struct Work<'a> {
    turns: &'a Turns,
    store: &'a Store,
    resources: &'a ResourceFacade,
    asked: &'a Asked,
    name: &'a Name,
    who: Who,
}

impl Work<'_> {
    /// Keep under `key` why there is no picture, when it is the file's fault.
    fn failed(&self, key: &str, why: &Why) {
        // what is there stays: a smaller picture is shown though a larger one failed
        if !lasting(why) || matches!(known(self.store, key), Ok(Some(_))) {
            return;
        }
        let entry = Entry::Failed {
            code: why.code.clone(),
            message: why.message.clone(),
        };
        if let Err(err) = self.store.put_entry(key, &entry) {
            tracing::warn!("A failed picture is not remembered: {err}");
        }
    }

    /// Make those of `sides` that are not there. The key of the content that they are of, and whether any was made.
    fn pictures(&self, sides: &[u32]) -> Result<(String, bool), Why> {
        let opened = open(self.resources, &self.asked.location)?;
        // of a file that is no longer what its name says nothing is kept under the name
        let named = self.name.is_of(tag_of(&opened).as_deref());
        self.made_of(opened, sides, named).inspect_err(|why| {
            if named {
                self.failed(&self.name.key, why);
            }
        })
    }

    fn made_of(&self, opened: Opened, sides: &[u32], mut named: bool) -> Result<(String, bool), Why> {
        let head = opened.source.read_at(0, HEAD).map_err(|err| failed(err.message()))?;
        let poster = match scaled::kind(&head) {
            scaled::Kind::Picture => None,
            scaled::Kind::NotBuilt => {
                return Err(Why::new(
                    "notAvailable",
                    "Photos of this kind are not read by this server",
                ))
            }
            scaled::Kind::Other if self.is_video() => {
                let poster = self.poster()?;
                // the helper opened the file again
                named = named && Name::of(self.asked, self.resources, self.store)?.key == self.name.key;
                Some(poster)
            }
            scaled::Kind::Other => return Err(unsupported()),
        };
        self.at_work(|| {
            let bytes = match &poster {
                None => images::read_image(opened, false)
                    .map_err(failed)?
                    .ok_or_else(|| Why::new("refused", "The picture is too large"))?,
                Some(poster) => self
                    .resources
                    .location_bytes(poster)
                    .map_err(|err| failed(err.message()))?
                    .ok_or_else(|| failed(format!("the poster {poster} is not there")))?,
            };
            self.keep(&bytes, sides, named)
        })
    }

    fn is_video(&self) -> bool {
        let location = &self.asked.location;
        let path = split_version(location).map_or(location.as_str(), |(path, _)| path);
        moqui_lib::resource::content_type_for_name(path).is_some_and(|kind| kind.starts_with("video/"))
    }

    /// `work` at one of the places for pictures and in one of the image module's, in turn.
    fn at_work<T>(&self, work: impl FnOnce() -> Result<T, Why>) -> Result<T, Why> {
        let until = self.asked.until;
        let _place = self.turns.place(self.who, images::most_slots() - 1, until)?;
        let _slot = images::image_slot_within(until.saturating_duration_since(Instant::now())).ok_or(Busy)?;
        work()
    }

    /// Keep the pictures of `bytes`, and with `named` that the name leads to them. The key of the content, and whether any
    /// was made.
    fn keep(&self, bytes: &[u8], sides: &[u32], named: bool) -> Result<(String, bool), Why> {
        let store = self.store;
        let content = content_key(store, &digest_of(bytes));
        let missing: Vec<u32> = match known(store, &content)? {
            // the same content was there under another name
            Some((_, picture)) => sides
                .iter()
                .copied()
                .filter(|side| {
                    store
                        .picture(&content, kept_as(&picture, *side), &picture.suffix)
                        .is_none()
                })
                .collect(),
            None => sides.to_vec(),
        };
        if !missing.is_empty() {
            let scaled = scaled::scaled(bytes, &missing).map_err(|refused| match refused {
                scaled::Refused::TooLarge => Why::new("refused", "The picture is too large"),
                scaled::Refused::Damaged => Why::new("badInput", "The picture is damaged and cannot be read"),
                scaled::Refused::NotStarted => failed("no process could be started to read it"),
            });
            let scaled = scaled.inspect_err(|why| self.failed(&content, why))?;
            let picture = Picture {
                width: scaled.source.0,
                height: scaled.source.1,
                placeholder: scaled.placeholder,
                suffix: scaled.suffix.to_string(),
            };
            for (side, bytes) in &scaled.pictures {
                store
                    .put_picture(&content, kept_as(&picture, *side), &picture.suffix, bytes)
                    .map_err(failed)?;
            }
            store.put_entry(&content, &Entry::Picture(picture)).map_err(failed)?;
        }
        if named && self.name.key != content {
            store
                .put_entry(&self.name.key, &Entry::Of(content.clone()))
                .map_err(failed)?;
        }
        store.settle(&content);
        Ok((content, !missing.is_empty()))
    }

    /// Where the media helper's poster of the video is.
    fn poster(&self) -> Result<String, Why> {
        let (location, version) = split_version(&self.asked.location).unwrap_or((&self.asked.location, ""));
        let left = self.asked.until.saturating_duration_since(Instant::now());
        let parameters = [
            ("location", Value::string(location)),
            ("versionName", Value::string(version)),
            ("size", Value::I32(POSTER_SIDE)),
            (
                "queueWaitSeconds",
                Value::I64(i64::try_from(left.as_secs()).unwrap_or(0)),
            ),
        ];
        let options = crate::service::call::CallOptions {
            // the access to the video is checked
            disable_authz: true,
            ..Default::default()
        };
        let made = self.turns.outside(self.who, || {
            crate::service::call::sync_apart(
                "org.moqui.media.MediaServices.make#Thumbnail",
                parameters
                    .into_iter()
                    .map(|(name, value)| (name.to_string(), value))
                    .collect(),
                &options,
            )
        })?;
        let made = made.map_err(|err| failed(err.message()))?;
        let text = |name: &str| made.get(name).map(to_plain_string).unwrap_or_default();
        match (text("thumbnailLocation"), text("reasonCode")) {
            (location, _) if !location.is_empty() => Ok(location),
            (_, code) if code.is_empty() => Err(failed("the media helper gave no poster")),
            (_, code) => Err(Why::new(&code, &text("message"))),
        }
    }
}

fn digest_of(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `work` with the store and the storages.
fn with_store<T>(work: impl FnOnce(&Store, &ResourceFacade) -> Result<T, Why>) -> Result<T, Why> {
    let store = Store::open().map_err(|why| {
        tracing::error!("There is no store of derived pictures: {why}");
        Why::new("notAvailable", "Pictures are not kept by this server")
    })?;
    ExecutionContext::with_current(|ctx| std::sync::Arc::clone(ctx.factory()))
        .ok_or_else(|| failed("no execution context is entered"))
        .and_then(|factory| work(&store, factory.resource()))
}

/// What is known of the source, also where the picture asked for is not there.
fn answer(found: Result<&Picture, &Why>, asked: &Asked) -> Out {
    let known = match found {
        Ok(picture) => Some(picture.clone()),
        Err(why) if why.code == "busy" => with_store(|store, resources| {
            let name = Name::of(asked, resources, store)?;
            Ok(known(store, &name.key)?.map(|(_, picture)| picture))
        })
        .ok()
        .flatten(),
        Err(_) => None,
    };
    let mut out = match found {
        Ok(_) => values([]),
        Err(why) => why.answer()?,
    };
    if let Some(picture) = known {
        out.extend(values([
            ("placeholder", Some(Value::string(&picture.placeholder))),
            ("sourceWidth", side(picture.width)),
            ("sourceHeight", side(picture.height)),
        ]));
    }
    Ok(out)
}

fn side(side: u32) -> Option<Value> {
    i32::try_from(side).ok().map(Value::I32)
}

pub(super) fn get(asked: &Asked, size: u32) -> Out {
    // the smaller ones cost little beside the decoding, and the page asks for them too
    let make: Vec<u32> = SIZES.into_iter().filter(|side| *side <= size).collect();
    let found = with_store(|store, resources| obtain(&TURNS, store, resources, asked, Who::Person, &[size], &make));
    let mut out = answer(found.as_ref().map(|found| &found.picture), asked)?;
    if let Ok(found) = found {
        let (width, height) = scaled::fit((found.picture.width, found.picture.height), size);
        out.extend(values([
            ("pictureLocation", found.locations.first().map(Value::string)),
            (
                "contentType",
                Some(Value::string(scaled::content_type(&found.picture.suffix))),
            ),
            ("width", side(width)),
            ("height", side(height)),
            ("made", Some(Value::Bool(found.made))),
        ]));
    }
    Ok(out)
}

pub(super) fn make(asked: &Asked, sizes: &[u32]) -> Out {
    let found = with_store(|store, resources| obtain(&TURNS, store, resources, asked, Who::Job, sizes, sizes));
    let mut out = answer(found.as_ref().map(|found| &found.picture), asked)?;
    if let Ok(found) = found {
        out.extend(values([("made", Some(Value::Bool(found.made)))]));
    }
    Ok(out)
}

pub(super) fn remove(asked: &Asked, tag: &str) -> Result<usize, Why> {
    with_store(|store, resources| {
        let key = match Name::of(asked, resources, store) {
            Ok(name) => name.key,
            // the file went first: its content by the hash that the caller kept
            Err(why) if why.code == "notFound" => match tag.strip_prefix("sha256-") {
                Some(digest) => content_key(store, digest),
                None => return Err(why),
            },
            Err(why) => return Err(why),
        };
        let content = match store.entry(&key) {
            Some(Entry::Of(content)) => store.forget(&content),
            _ => 0,
        };
        Ok(content + store.forget(&key))
    })
}

pub(super) fn sweep() -> usize {
    match Store::open() {
        Ok(store) => store.sweep(),
        Err(why) => {
            tracing::error!("There is no store of derived pictures: {why}");
            0
        }
    }
}
