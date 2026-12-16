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

//! A picture of a page as its user (docs/ai/Assist.md, "Screenshots"): what the `page` tool asks for
//! ([`crate::tools::page`]) and the [`PagePictures`] provider the host installs, which opens the page in a Chromium of the
//! server's, signed in as the user by a key good once, under the read fence. The provider hides what may not go to AI
//! before it takes the picture, and gives none when it could not tell.

use std::sync::Arc;

use moqui_lib::sync::InstallSlot;
use serde_json::Value as Json;

use crate::browser::BrowserSize;

/// A page to picture.
#[derive(Clone, Debug)]
pub struct PageRequest {
    /// Whose page: the browser is signed in as them and no one else.
    pub user_id: String,
    /// A screen path and its query (`/apps/…?…`), checked already as one the user lets agents see.
    pub path: String,
    pub size: BrowserSize,
    /// The long side of the picture at most, in pixels.
    pub side: u32,
    /// What the user's tab said of their page: `{dark, locale, timeZone, right, scroll, dialogs, forms, target}`
    /// (`moqui-host`'s `browser_worker/picture.rs` reads it).
    pub view: Json,
}

/// The picture, and what it shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PagePicture {
    /// A PNG.
    pub bytes: Vec<u8>,
    pub path: String,
    pub title: String,
    /// The screens loaded in what it shows, beside the page's own; an empty one is not known.
    pub screens: Vec<String>,
    /// What its gray blocks are.
    pub left: Vec<String>,
    /// The fields with the user's unsaved input put back, and what could not be.
    pub fields: Vec<String>,
    pub missing: Vec<String>,
    /// The element asked for is on the page.
    pub found: bool,
}

/// Why there is no picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PictureError {
    /// The page is kept from agents.
    Kept(String),
    /// What may be shown of it could not be told.
    Unproved(String),
    /// This server has no browser for it.
    NoBrowser(String),
    /// Others are being taken.
    Busy,
    Failed(String),
}

/// The server's browser for pictures of pages (the host's `presenter/picture.rs`).
pub trait PagePictures: Send + Sync {
    /// Take the picture; blocks until it is there, for less than a minute.
    ///
    /// # Errors
    ///
    /// [`PictureError`]. The browser and its sign-in are gone then, as after a picture.
    fn take(&self, request: &PageRequest) -> Result<PagePicture, PictureError>;
}

static PICTURES: InstallSlot<dyn PagePictures> = InstallSlot::new();

/// Use `pictures` for the `page` tool in this process.
pub fn install_page_pictures(pictures: Arc<dyn PagePictures>) {
    PICTURES.install(pictures);
}

/// Remove the installed provider.
pub fn clear_page_pictures() {
    PICTURES.clear();
}

/// The installed provider.
pub fn pictures() -> Option<Arc<dyn PagePictures>> {
    PICTURES.get()
}
