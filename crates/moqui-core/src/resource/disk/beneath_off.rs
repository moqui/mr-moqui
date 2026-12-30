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

//! No folders: this host has no disk of its own (the browser), so no root is ever there.

use std::fs::File;
use std::io;
use std::path::Path;

use super::{Existing, Meta, Name};

/// There is none, so none of what is asked of one is ever asked.
pub(in super::super) enum Folder {}

pub(super) fn is_link_error(_err: &io::Error) -> bool {
    false
}

pub(in super::super) fn read_at(_file: &File, _buf: &mut [u8], _offset: u64) -> io::Result<usize> {
    Err(io::ErrorKind::Unsupported.into())
}

impl Folder {
    pub(in super::super) fn root(_path: &Path) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub(in super::super) fn folder(&self, _name: &str) -> io::Result<Self> {
        match *self {}
    }
    pub(in super::super) fn meta(&self, _name: &str) -> io::Result<Option<Meta>> {
        match *self {}
    }
    pub(in super::super) fn identity(&self) -> io::Result<(u64, u64)> {
        match *self {}
    }
    pub(in super::super) fn take_mode(&self, _name: &str, _file: &File) {
        match *self {}
    }
    pub(in super::super) fn own_meta(&self) -> io::Result<Meta> {
        match *self {}
    }
    pub(in super::super) fn file(&self, _name: &str) -> io::Result<Option<(File, Meta)>> {
        match *self {}
    }
    pub(in super::super) fn file_meta(_file: &File) -> io::Result<Meta> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub(in super::super) fn create(&self, _name: &str) -> io::Result<File> {
        match *self {}
    }
    pub(in super::super) fn file_to_write(&self, _name: &str) -> io::Result<Option<File>> {
        match *self {}
    }
    pub(in super::super) fn make_folder(&self, _name: &str) -> io::Result<()> {
        match *self {}
    }
    pub(in super::super) fn remove_file(&self, _name: &str) -> io::Result<()> {
        match *self {}
    }
    pub(in super::super) fn remove_folder(&self, _name: &str) -> io::Result<()> {
        match *self {}
    }
    pub(in super::super) fn rename(
        &self,
        _name: &str,
        _to: &Self,
        _new_name: &str,
        _existing: Existing,
    ) -> io::Result<()> {
        match *self {}
    }
    pub(in super::super) fn link(&self, _name: &str, _to: &Self, _new_name: &str) -> io::Result<()> {
        match *self {}
    }
    pub(in super::super) fn sync(&self) {
        match *self {}
    }
    pub(in super::super) fn names(&self, _take: impl FnMut(Name) -> bool) -> io::Result<()> {
        match *self {}
    }
    pub(in super::super) fn clear(&self, _depth: usize) -> io::Result<()> {
        match *self {}
    }
}
