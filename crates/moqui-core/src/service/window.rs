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

//! A file that is looked through by its own table of parts, read a window at a time: the readers of a photo's
//! ([`super::photo`]) and of a sound file's metadata ([`super::sound`]) find their blocks by it.

use moqui_lib::error::Error;

use crate::resource::source::ByteSource;

/// The bytes read at a time where little is asked for: many small parts take few reads of a far storage.
const WINDOW: usize = 16 * 1024;

pub(in crate::service) struct Window<'a> {
    content: &'a dyn ByteSource,
    at: u64,
    held: Vec<u8>,
}

impl<'a> Window<'a> {
    pub(in crate::service) fn new(content: &'a dyn ByteSource) -> Self {
        Self {
            content,
            at: 0,
            held: Vec::new(),
        }
    }

    /// The size of the file.
    pub(in crate::service) fn len(&self) -> u64 {
        self.content.len()
    }

    /// The `size` bytes at `at`; none when the file ends before their end.
    pub(in crate::service) fn get(&mut self, at: u64, size: usize) -> Result<Option<&[u8]>, Error> {
        let inside = |window: &Self| {
            let from = usize::try_from(at.checked_sub(window.at)?).ok()?;
            let to = from.checked_add(size)?;
            (to <= window.held.len()).then_some(from..to)
        };
        if inside(self).is_none() {
            if at.checked_add(size as u64).is_none_or(|end| end > self.content.len()) {
                return Ok(None);
            }
            self.held = self.content.read_at(at, size.max(WINDOW))?;
            self.at = at;
        }
        Ok(inside(self).and_then(|range| self.held.get(range)))
    }

    /// The `N` bytes at `at`, to be read as a number.
    pub(in crate::service) fn array<const N: usize>(&mut self, at: u64) -> Result<Option<[u8; N]>, Error> {
        Ok(self.get(at, N)?.and_then(|bytes| bytes.try_into().ok()))
    }
}
