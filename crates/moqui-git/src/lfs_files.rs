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

//! LFS files through `git://` locations, as git-lfs's filters make them in a working copy: a file the
//! `.gitattributes` of the branch head keep in LFS (`filter=lfs`) is written as an LFS object of the repository
//! (`lfs_store.rs`: a content blob of the database, or a file of a repository on disk), and committed as an LFS pointer;
//! reading it gives the content (streamed for a response), and its size is the content's. A pointer whose content this
//! repository does not have (a mirror's, or one pushed with no upload) reads as the pointer.

use std::io::Read;
use std::sync::Arc;

use gix::objs::Kind;
use gix::ObjectId;

use super::lfs_store::{Incoming, LfsObject, NotStored, Recorded};
use super::server::lfs::{check_upload, pointer, pointer_text, Asked, MAX_POINTER};
use super::{attributes, ops, Definition, GitProvider, Repo};
use moqui_core::context::{ContentAddress, ContentKind, Error, ResourceStat};
use moqui_core::resource::blob::{is_blob_id, BlobStore, Expected};
use moqui_core::resource::source::{ByteSource, LazySource, SourceReader};

/// A file's content to store.
pub(super) enum FileContent<'a> {
    Bytes(&'a [u8]),
    /// `size` bytes to read.
    Stream(&'a mut dyn Read, u64),
    /// Read as it is stored, or taken as it is where the database has it already ([`ByteSource::stored_blob`]).
    Source(Arc<dyn ByteSource>),
}

impl GitProvider {
    /// Whether the file at `path` is an LFS file by the attributes at the branch head.
    pub(super) fn lfs_tracked(&self, repo: &Repo, path: &[String]) -> Result<bool, Error> {
        let Some(head) = Self::head(repo)? else {
            return Ok(false);
        };
        attributes::is_lfs(repo.store.as_ref(), &self.inner.attributes, &head.tree, path)
    }

    /// Store the content of the file at `path`: an LFS file's as an LFS object of the repository, and its pointer as the
    /// git object; any other's as the object. The object to commit.
    pub(super) fn store_file(&self, repo: &Repo, path: &[String], content: FileContent<'_>) -> Result<ObjectId, Error> {
        if !self.lfs_tracked(repo, path)? {
            return match content {
                FileContent::Bytes(bytes) => repo.store.write(Kind::Blob, bytes),
                FileContent::Stream(input, size) => repo.store.write_stream(Kind::Blob, size, input),
                FileContent::Source(source) => repo.store.write_source(Kind::Blob, source),
            };
        }
        let definition = &repo.definition;
        let (oid, size) = if self.lfs_to_disk(definition) {
            self.store_large_on_disk(definition, content)?
        } else {
            let incoming = self.large_in_database(content)?;
            let object = (incoming.id().to_string(), incoming.size());
            self.link_lfs(definition, incoming)?;
            object
        };
        repo.store.write(Kind::Blob, pointer_text(&oid, size).as_bytes())
    }

    /// The content as a content blob, taken as it is where it is one.
    fn large_in_database(&self, content: FileContent<'_>) -> Result<Incoming, Error> {
        let blobs = BlobStore::new(self.entity()?);
        let put = |input: &mut dyn Read, size: u64| {
            let expected = Expected {
                id: None,
                size: Some(size),
            };
            blobs.put(input, &expected, u64::MAX)
        };
        Ok(Incoming::Database(match content {
            FileContent::Bytes(bytes) => blobs.put_bytes(bytes)?,
            FileContent::Stream(input, size) => put(input, size)?,
            FileContent::Source(source) => match source.stored_blob()? {
                Some(info) => info,
                None => {
                    let size = source.len();
                    put(&mut SourceReader::new(source), size)?
                }
            },
        }))
    }

    /// The content as a file of the repository's directory, its oid and size. What the repository has already (a file
    /// copied in it) is not written again.
    fn store_large_on_disk(&self, definition: &Definition, content: FileContent<'_>) -> Result<(String, u64), Error> {
        let arrived = match content {
            FileContent::Bytes(mut bytes) => {
                let size = bytes.len() as u64;
                self.lfs_to_file(definition, &mut bytes, None, size)?
            }
            FileContent::Stream(input, size) => self.lfs_to_file(definition, input, None, size)?,
            FileContent::Source(source) => {
                let size = source.len();
                // the tag of a source that is stored by its hash says it
                let tag = source.tag().unwrap_or_default();
                if let Some(oid) = tag.strip_prefix("sha256-").filter(|oid| is_blob_id(oid)) {
                    let has = |recorded: Option<Recorded>| {
                        recorded.is_some_and(|recorded| recorded.on_disk && recorded.size == size)
                    };
                    if has(self.lfs_recorded_now(&definition.id, oid)?) {
                        let (recorded, there) = self.lfs_turn(definition, || self.lfs_asked_for(definition, oid))?;
                        if there && has(recorded) {
                            return Ok((oid.to_string(), size));
                        }
                    }
                }
                self.lfs_to_file(definition, &mut SourceReader::new(source), None, size)?
            }
        };
        let object = (arrived.id.clone(), arrived.size);
        self.link_lfs(definition, Incoming::Disk(arrived))?;
        Ok(object)
    }

    /// Make whole content an LFS object of the repository, when it is not one yet (whether it was not): the
    /// application's upload check is asked as for an upload by git-lfs, before and after, and its refusal is the error.
    pub(super) fn link_lfs(&self, definition: &Definition, incoming: Incoming) -> Result<bool, NotStored> {
        let object = [(incoming.id().to_string(), incoming.size())];
        let in_database = matches!(incoming, Incoming::Database(_));
        let recorded = if in_database {
            self.lfs_recorded(&definition.id, &object[0].0)
        } else {
            self.lfs_recorded_now(&definition.id, &object[0].0)
        };
        if recorded.map_err(NotStored::fault)?.is_none() {
            check_upload(&definition.id, &object, Asked::Before)
                .map_err(|refusal| NotStored::new(403, Error::new(refusal)))?;
        }
        if in_database {
            self.keep_lfs(definition, incoming)
        } else {
            self.lfs_turn(definition, || self.keep_lfs(definition, incoming))
        }
    }

    /// The LFS content the git object `blob` names, when it is a pointer whose content the repository has.
    pub(super) fn lfs_content(&self, repo: &Repo, blob: &ObjectId) -> Result<Option<LfsObject>, Error> {
        if repo.store.object_size(blob)?.is_none_or(|size| size > MAX_POINTER) {
            return Ok(None);
        }
        let data = ops::object(repo.store.as_ref(), blob, Kind::Blob)?;
        match pointer(&data) {
            Some((oid, _)) => self.lfs_object(&repo.definition, &oid),
            None => Ok(None),
        }
    }

    /// The content of the file whose object is `blob`: an LFS pointer's content, when the repository has it.
    pub(super) fn file_content(&self, repo: &Repo, blob: &ObjectId) -> Result<Vec<u8>, Error> {
        match self.lfs_content(repo, blob)? {
            Some(info) => Ok(moqui_core::resource::source::read_all(
                self.lfs_source(&info)?.as_ref(),
            )?),
            None => ops::object(repo.store.as_ref(), blob, Kind::Blob),
        }
    }

    /// The size of the file whose object is `blob`: an LFS pointer's content's, when the repository has it.
    pub(super) fn file_size(&self, repo: &Repo, blob: &ObjectId) -> Result<u64, Error> {
        match self.lfs_content(repo, blob)? {
            Some(info) => Ok(info.size),
            None => Ok(repo.store.object_size(blob)?.unwrap_or(0)),
        }
    }

    /// The file whose object is `blob` to read a window at a time, as it is in `repo`: an LFS object's content
    /// or a `db` repository's large object by range, with its SHA-256 as the tag; any other object (a deflated object
    /// of the filesystem store, a small row) read whole on the first read, tagged by its blob id. `size` is the
    /// object's when the caller knows it. An object the store does not have is an error.
    pub(super) fn open_blob(
        &self,
        repo: Arc<Repo>,
        blob: ObjectId,
        size: Option<u64>,
        last_modified: Option<i64>,
    ) -> Result<(ResourceStat, Arc<dyn ByteSource>), Error> {
        let stat = |size| ResourceStat {
            is_file: true,
            size,
            last_modified,
        };
        if let Some(info) = self.lfs_content(&repo, &blob)? {
            return Ok((stat(info.size), self.lfs_source(&info)?));
        }
        if let Some(source) = repo.store.content_source(&blob)? {
            return Ok((stat(source.len()), source));
        }
        let size = match size {
            Some(size) => size,
            None => object_size(&repo, &blob)?,
        };
        let source = LazySource::new(size, true, move || {
            Ok(ops::object(repo.store.as_ref(), &blob, Kind::Blob)?)
        })
        .with_tag(format!("git-{blob}"));
        Ok((stat(size), Arc::new(source)))
    }

    /// What a reader pins the file whose object is `blob` by: its LFS object, when the repository has the content,
    /// else the git object; with the tag [`GitProvider::open_blob`] gives its source. An object the store does not
    /// have is an error.
    pub(super) fn blob_address(&self, repo: &Repo, blob: &ObjectId) -> Result<ContentAddress, Error> {
        if let Some(info) = self.lfs_content(repo, blob)? {
            return Ok(ContentAddress {
                kind: ContentKind::GitLfs,
                tag: format!("sha256-{}", info.id),
                id: info.id,
                size: info.size,
            });
        }
        let (size, tag) = match repo.store.content_source(blob)? {
            Some(source) => (source.len(), source.tag()),
            None => (object_size(repo, blob)?, None),
        };
        Ok(ContentAddress {
            kind: ContentKind::GitObject,
            id: blob.to_string(),
            size,
            tag: tag.unwrap_or_else(|| format!("git-{blob}")),
        })
    }

    /// `setup#GitLfs`: a commit of the repository's `.gitattributes` with `filter=lfs` for each of `patterns` it does
    /// not have yet. The commit, `None` when it has them all.
    ///
    /// # Errors
    ///
    /// An error when the file would be larger than one that is read ([`attributes::over_limit`]), or the commit's.
    pub fn setup_lfs(&self, repository_id: &str, patterns: &[&str]) -> Result<Option<ObjectId>, Error> {
        let repo = self.repo(repository_id)?;
        let path = vec![attributes::FILE.to_string()];
        let existing = match Self::head(&repo)? {
            Some(head) => match ops::resolve(repo.store.as_ref(), &head.tree, &path)? {
                Some((mode, blob)) if !mode.is_tree() => {
                    if object_size(&repo, &blob)? > attributes::MAX_BYTES {
                        return Err(Error::new(format!(
                            "the {} of {repository_id} is over {} bytes, more than is read: make it smaller first",
                            attributes::FILE,
                            attributes::MAX_BYTES
                        )));
                    }
                    String::from_utf8_lossy(&ops::object(repo.store.as_ref(), &blob, Kind::Blob)?).into_owned()
                }
                _ => String::new(),
            },
            None => String::new(),
        };
        let text = attributes::with_lfs_patterns(&existing, patterns);
        // never a file that is then not read, nor one that is there and is not read called set up
        if let Some(limit) = attributes::over_limit(&text) {
            return Err(Error::new(format!(
                "the {} of {repository_id} would be over {limit} with these patterns, more than is read: make it smaller first",
                attributes::FILE
            )));
        }
        if text == existing {
            return Ok(None);
        }
        self.commit_files(
            repository_id,
            "Keep large files in Git LFS",
            &[(path, text.into_bytes())],
            &[],
        )
    }
}

/// The size of the object `blob` of `repo`; one the store does not have is an error (a tree names it, so the
/// repository is missing an object).
fn object_size(repo: &Repo, blob: &ObjectId) -> Result<u64, Error> {
    repo.store
        .object_size(blob)?
        .ok_or_else(|| Error::new(format!("the object {blob} of {} is missing", repo.definition.id)))
}
