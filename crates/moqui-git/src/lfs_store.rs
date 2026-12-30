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

//! Where the content of a repository's Git LFS objects is: a repository in the database has it in content blobs
//! (`moqui_core::resource::blob`), one on disk in files beside its git objects, `lfs/objects/aa/bb/<oid>` of its
//! directory ([`ObjectFiles`]), as git-lfs keeps them. Everything that stores or reads such content goes through here:
//! the LFS endpoint (`server/lfs.rs`), the files of `git://` locations (`lfs_files.rs`), forks (`fork.rs`), the
//! collection (`gc/lfs.rs`), the check and the move (`lfs_care.rs`).
//!
//! **The row says it.** A repository has an object by its `GitLfsObject` row, whose `storageKind` is `disk` for a file and
//! empty for a content blob. Not the repository's kind alone: the objects a repository on disk had before its files were
//! on the disk are in the database until they are moved, one at a time, and `gc#ContentBlobs` must know which rows still
//! need a blob.
//!
//! **Writers take the repository's turn** ([`GitProvider::lfs_turn`]: its lease on shared storage, then this process's
//! lock) to put a file in its place and make its row, and a collection takes it to remove both, so neither sees the
//! other halfway. What takes long, the content on its way in, needs no turn: it goes to a name nobody looks for.

use std::io;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use moqui_core::context::{Error, ErrorKind};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::resource::blob::{BlobInfo, BlobStore, BlobWriter, Expected};
use moqui_core::resource::disk::objects::{is_full, words, Arrived, ObjectFiles, ObjectWriter};
use moqui_core::resource::source::ByteSource;
use moqui_core::transaction::TransactionAttribute;
use moqui_lib::object::Value;

use super::server::lfs::{check_upload, Asked, GIT_LFS_OBJECT};
use super::{lease, long, rows_guard, text, Definition, GitProvider, RepositoryKind};

/// `GitLfsObject.storageKind` of an object whose content is a file of the repository's directory.
const ON_DISK: &str = "disk";

/// How long the drop of the key an older database has waits for the tables.
const KEY_WAIT: &str = "SET lock_timeout = '5s'";

/// Large content that was not stored, with the status git-lfs is answered.
#[derive(Debug)]
pub(crate) struct NotStored {
    pub status: u16,
    pub error: Error,
}

impl NotStored {
    fn new(status: u16, error: Error) -> Self {
        Self { status, error }
    }

    fn fault(err: impl Into<Error>) -> Self {
        Self::new(500, err.into())
    }

    /// An error of the disk of repository `id`: said without its path, which the log has. A client's own (too much,
    /// other content than its oid says) is not logged.
    fn disk(id: &str, files: &ObjectFiles, err: &io::Error) -> Self {
        match err.kind() {
            io::ErrorKind::FileTooLarge => return Self::new(413, Error::new(err.to_string())),
            io::ErrorKind::InvalidData => return Self::new(422, Error::new(err.to_string())),
            _ => {}
        }
        tracing::error!(repository = %id, "a large file was not stored in {}: {err}", files.path("").display());
        let status = if is_full(err) { 507 } else { 500 };
        Self::new(
            status,
            Error::new(format!(
                "the large files of repository {id} could not be written on the server: {}",
                words(err)
            )),
        )
    }
}

impl From<NotStored> for Error {
    fn from(not_stored: NotStored) -> Self {
        not_stored.error
    }
}

/// An LFS object a repository has.
pub(crate) struct LfsObject {
    /// Its oid: the SHA-256 of the content.
    pub id: String,
    pub size: u64,
    content: Content,
}

enum Content {
    Database(BlobInfo),
    Disk(ObjectFiles, String),
}

/// What a row says of an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Recorded {
    pub size: u64,
    pub on_disk: bool,
}

impl Recorded {
    pub(crate) fn of(row: &EntityValue) -> Self {
        Self {
            size: long(row.get("objectSize"))
                .and_then(|size| u64::try_from(size).ok())
                .unwrap_or(0),
            on_disk: text(row.get("storageKind")).as_deref() == Some(ON_DISK),
        }
    }
}

/// Content on its way into a repository.
pub(crate) enum Receiving {
    Database(BlobWriter),
    Disk(ObjectWriter, String, ObjectFiles),
}

impl Receiving {
    pub(crate) fn write(&mut self, bytes: &[u8]) -> Result<(), NotStored> {
        match self {
            Self::Database(writer) => writer.write(bytes).map_err(|err| NotStored::new(413, Error::from(err))),
            Self::Disk(writer, id, files) => writer.write(bytes).map_err(|err| NotStored::disk(id, files, &err)),
        }
    }

    /// The content is all there: checked against its oid and size.
    pub(crate) fn finish(self, oid: &str, size: Option<u64>) -> Result<Incoming, NotStored> {
        match self {
            Self::Database(writer) => {
                let expected = Expected {
                    id: Some(oid.to_string()),
                    size,
                };
                writer
                    .finish(&expected)
                    .map(Incoming::Database)
                    .map_err(|err| NotStored::new(422, Error::from(err)))
            }
            Self::Disk(writer, id, files) => writer
                .finish(Some(oid), size)
                .map(Incoming::Disk)
                .map_err(|err| NotStored::disk(&id, &files, &err)),
        }
    }
}

/// Whole content that is to be an object of a repository.
pub(crate) enum Incoming {
    /// A content blob.
    Database(BlobInfo),
    /// A file with no name yet.
    Disk(Arrived),
    /// What another repository on disk has: its files, and the object's oid and size.
    Of(ObjectFiles, String, u64),
}

impl Incoming {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Database(info) => &info.id,
            Self::Disk(arrived) => &arrived.id,
            Self::Of(_, id, _) => id,
        }
    }

    pub(crate) fn size(&self) -> u64 {
        match self {
            Self::Database(info) => info.size,
            Self::Disk(arrived) => arrived.size,
            Self::Of(_, _, size) => *size,
        }
    }
}

impl GitProvider {
    /// The large files in the directory of a repository.
    pub(crate) fn lfs_files(definition: &Definition) -> ObjectFiles {
        ObjectFiles::new(&definition.path)
    }

    /// Whether new LFS content of the repository is written to its directory: for one on disk, unless the conf says
    /// otherwise (`git-server` `lfs-local-storage`), and once the database takes a row with no blob
    /// ([`GitProvider::lfs_rows_free`]).
    pub(crate) fn lfs_to_disk(&self, definition: &Definition) -> bool {
        definition.kind != RepositoryKind::Db
            && super::setting("lfs-local-storage").trim() != "db"
            && self.lfs_rows_free()
    }

    /// The row of the object `oid` of a repository.
    pub(crate) fn lfs_row(&self, repository_id: &str, oid: &str) -> Result<Option<EntityValue>, Error> {
        let _rows = rows_guard();
        Ok(self
            .entity()?
            .find(GIT_LFS_OBJECT)?
            .eq("repositoryId", Value::string(repository_id))
            .eq("oid", Value::string(oid))
            .one()?)
    }

    /// [`GitProvider::lfs_recorded`] for a writer to the disk, in a transaction of its own: a caller's transaction that
    /// keeps what it read would not see the row that is made next.
    pub(crate) fn lfs_recorded_now(&self, repository_id: &str, oid: &str) -> Result<Option<Recorded>, Error> {
        Self::lfs_own_tx(&self.entity()?, || self.lfs_recorded(repository_id, oid))
    }

    /// What is recorded of the object `oid` of a repository; `None` when it has none.
    pub(crate) fn lfs_recorded(&self, repository_id: &str, oid: &str) -> Result<Option<Recorded>, Error> {
        Ok(self.lfs_row(repository_id, oid)?.as_ref().map(Recorded::of))
    }

    /// The object `oid`, when the repository has it. For a file only the row is read: one that is gone from the disk is
    /// still the repository's, listed with its size, and an error when it is opened.
    pub(crate) fn lfs_object(&self, definition: &Definition, oid: &str) -> Result<Option<LfsObject>, Error> {
        let Some(recorded) = self.lfs_recorded(&definition.id, oid)? else {
            return Ok(None);
        };
        if recorded.on_disk {
            return Ok(Some(LfsObject {
                id: oid.to_string(),
                size: recorded.size,
                content: Content::Disk(Self::lfs_files(definition), definition.id.clone()),
            }));
        }
        let _rows = rows_guard();
        Ok(BlobStore::new(self.entity()?).stat(oid)?.map(|info| LfsObject {
            id: info.id.clone(),
            size: info.size,
            content: Content::Database(info),
        }))
    }

    /// The content of an object, by range.
    ///
    /// # Errors
    ///
    /// Its file is not there, has another size, or cannot be read.
    pub(crate) fn lfs_source(&self, object: &LfsObject) -> Result<Arc<dyn ByteSource>, Error> {
        let (files, repository_id) = match &object.content {
            Content::Database(info) => return Ok(BlobStore::new(self.entity()?).source(info)),
            Content::Disk(files, repository_id) => (files, repository_id),
        };
        let why = match files.open(&object.id, object.size) {
            Ok(Some(source)) => return Ok(source),
            Ok(None) => "is missing on the server's disk".to_string(),
            Err(err) if err.kind() == io::ErrorKind::InvalidData => "is damaged on the server's disk".to_string(),
            Err(err) => format!("could not be read: {}", words(&err)),
        };
        tracing::error!(
            repository = %repository_id,
            "the large file {} {why} (moqui operator git-lfs check)",
            files.path(&object.id).display()
        );
        Err(Error::of_kind(
            ErrorKind::Unavailable,
            format!("the content of this large file {why}: {}", object.id),
        ))
    }

    /// Whether a writer need not send the object again, which a collection then keeps for a while: a file is there with
    /// its size. Content in the database is taken as there, as its row says.
    pub(crate) fn lfs_is_there(&self, definition: &Definition, oid: &str, recorded: Recorded) -> bool {
        !recorded.on_disk
            || Self::lfs_files(definition)
                .freshen(oid, recorded.size)
                .unwrap_or_else(|err| {
                    tracing::error!(repository = %definition.id, "the large file {oid} was not looked at: {err}");
                    false
                })
    }

    /// Whether the content of an object is there to be read, by its size: a file on disk as [`GitProvider::lfs_source`]
    /// opens it. A reader leaves its time as it is.
    pub(crate) fn lfs_is_readable(&self, definition: &Definition, oid: &str, recorded: Recorded) -> bool {
        !recorded.on_disk
            || match Self::lfs_files(definition).stat(oid) {
                Ok(file) => file.is_some_and(|file| file.size == recorded.size),
                Err(err) => {
                    tracing::error!(repository = %definition.id, "the large file {oid} was not looked at: {err}");
                    false
                }
            }
    }

    /// Begin to take content of at most `max` bytes, of `size` where that is known.
    pub(crate) fn receive_lfs(
        &self,
        definition: &Definition,
        size: Option<u64>,
        max: u64,
    ) -> Result<Receiving, NotStored> {
        if !self.lfs_to_disk(definition) {
            let writer = BlobStore::new(self.entity().map_err(NotStored::fault)?)
                .begin()
                .map_err(NotStored::fault)?;
            return Ok(Receiving::Database(writer.limit(max)));
        }
        let files = Self::lfs_files(definition);
        files
            .room_for(size.unwrap_or(0), Self::lfs_reserve())
            .and_then(|()| files.begin(max))
            .map(|writer| Receiving::Disk(writer, definition.id.clone(), files.clone()))
            .map_err(|err| NotStored::disk(&definition.id, &files, &err))
    }

    /// Take whole content from `source` for a repository whose large files are on disk.
    pub(crate) fn lfs_to_file(
        &self,
        definition: &Definition,
        input: &mut dyn io::Read,
        id: Option<&str>,
        size: u64,
    ) -> Result<Arrived, NotStored> {
        let files = Self::lfs_files(definition);
        files
            .room_for(size, Self::lfs_reserve())
            .and_then(|()| files.receive(input, id, Some(size)))
            .map_err(|err| NotStored::disk(&definition.id, &files, &err))
    }

    /// The bytes an LFS object leaves free on its disk: `git-server` `lfs-disk-reserve-bytes`.
    pub(crate) fn lfs_reserve() -> u64 {
        super::number_setting("lfs-disk-reserve-bytes", 1024 * 1024 * 1024)
    }

    /// `body` with the repository's writers: its lease on shared storage before this process's lock, and the
    /// repository's row read again under both, so one archived or deleted meanwhile takes nothing.
    pub(crate) fn lfs_turn<T, E: From<NotStored>>(
        &self,
        definition: &Definition,
        body: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        self.lfs_turn_of_care(definition, || {
            self.still_writable(&definition.id)
                .map_err(|err| NotStored::new(403, err))?;
            body()
        })
    }

    /// [`GitProvider::lfs_turn`] for the server's own care of an archived repository too: a move changes no content.
    pub(crate) fn lfs_turn_of_care<T, E: From<NotStored>>(
        &self,
        definition: &Definition,
        body: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        let shared = self
            .shared_turn(&definition.id, definition.kind)
            .map_err(|err| NotStored::new(503, err))?;
        let lock = self.lock_of(&definition.id);
        let _turn = moqui_lib::sync::lock(&lock);
        lease::check(shared.as_ref()).map_err(|err| NotStored::new(503, err))?;
        body()
    }

    /// Make whole content an object of the repository: its file in its place, then its row; whether the repository had
    /// none. The application's upload check is asked again once a new object is recorded, and its refusal takes the
    /// object back. Content on disk is kept in the repository's turn ([`GitProvider::lfs_turn`]), which the caller has.
    pub(crate) fn keep_lfs(&self, definition: &Definition, incoming: Incoming) -> Result<bool, NotStored> {
        let _rows = rows_guard();
        let id = &definition.id;
        let (oid, size) = (incoming.id().to_string(), incoming.size());
        let files = Self::lfs_files(definition);
        let on_disk = match incoming {
            Incoming::Database(_) => false,
            Incoming::Disk(arrived) => {
                arrived.place().map_err(|err| NotStored::disk(id, &files, &err))?;
                true
            }
            Incoming::Of(other, ..) => {
                let taken = files
                    .take_from(&other, &oid, size)
                    .map_err(|err| NotStored::disk(id, &files, &err))?;
                if !taken {
                    return Err(NotStored::fault(Error::new(format!(
                        "the content of the large file {oid} is missing on the server's disk"
                    ))));
                }
                true
            }
        };
        let entity = self.entity().map_err(NotStored::fault)?;
        // the row of a file is there for all as soon as the turn ends: one that waited for the caller's transaction would
        // hold up another writer of the same content, which has the turn that the caller needs next for its commit
        let recording = |body: &dyn Fn() -> Result<Option<EntityValue>, Error>| {
            if on_disk {
                Self::lfs_own_tx(&entity, body)
            } else {
                body()
            }
            .map_err(NotStored::fault)
        };
        let made = recording(&|| {
            if let Some(mut row) = self.lfs_row(id, &oid)? {
                // content that was in the database until now: its blob goes with gc#ContentBlobs
                if on_disk && !Recorded::of(&row).on_disk {
                    row.set("storageKind", Value::string(ON_DISK));
                    row.update(&entity)?;
                }
                return Ok(None);
            }
            let mut row = EntityValue::make(&entity, GIT_LFS_OBJECT)?;
            row.set("repositoryId", Value::string(id));
            row.set("oid", Value::string(&oid));
            row.set("objectSize", Value::I64(i64::try_from(size).unwrap_or(i64::MAX)));
            if on_disk {
                row.set("storageKind", Value::string(ON_DISK));
            }
            if let Some(user) = moqui_core::user::current_user_id().ok().flatten() {
                row.set("uploadedByUserId", Value::string(user));
            }
            row.set("uploadedDate", moqui_core::user::now_effective_value());
            row.create(&entity)?;
            Ok(Some(row))
        });
        let row = match made {
            Ok(Some(row)) => row,
            Ok(None) => return Ok(false),
            // another upload of the same object at the same time made it first: as good
            Err(err) => {
                return match self.lfs_row(id, &oid) {
                    Ok(Some(_)) => Ok(false),
                    _ => Err(err),
                };
            }
        };
        if let Err(refusal) = check_upload(id, &[(oid.clone(), size)], Asked::After) {
            // within the limit when it asked, past it now with the uploads that ran beside it: taken back. Content in
            // the database is no repository's then, and gc#ContentBlobs lets it go
            let deleted = recording(&|| {
                row.delete(&entity)?;
                Ok(None)
            });
            match deleted {
                Err(err) => {
                    tracing::error!(repository = %id, "the refused LFS object {oid} was not taken back: {}", err.error.message());
                }
                Ok(_) if on_disk => {
                    if let Err(err) = files.remove(&oid) {
                        tracing::error!(repository = %id, "the refused large file {oid} was not removed: {err}");
                    }
                }
                Ok(_) => {}
            }
            return Err(NotStored::new(403, Error::new(refusal)));
        }
        Ok(true)
    }

    /// Whether the database takes the row of an object that has no content blob. One made before the files of a
    /// repository on disk were there has a foreign key from `GitLfsObject` to `ContentBlob`, which the model has no
    /// more: until it is gone ([`GitProvider::free_lfs_rows`]) content goes on into the database. Asked of the catalog
    /// until the answer is yes, at most once a minute.
    pub(crate) fn lfs_rows_free(&self) -> bool {
        if self.inner.lfs_rows_free.load(Ordering::Acquire) {
            return true;
        }
        let mut asked = moqui_lib::sync::lock(&self.inner.lfs_rows_asked);
        if asked.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(60)) {
            return self.inner.lfs_rows_free.load(Ordering::Acquire);
        }
        let keys = self.entity().and_then(|entity| blob_keys(&entity));
        *asked = Some(std::time::Instant::now());
        match keys {
            Ok(keys) if keys.is_empty() => {
                self.inner.lfs_rows_free.store(true, Ordering::Release);
                true
            }
            Ok(keys) => {
                tracing::warn!(
                    "large files of git repositories on disk are still stored in the database: its foreign key {} is \
                     not dropped yet",
                    keys.join(", ")
                );
                false
            }
            Err(err) => {
                tracing::error!("the foreign keys of GitLfsObject were not read: {}", err.message());
                false
            }
        }
    }

    /// Drop the foreign key an older database has ([`GitProvider::lfs_rows_free`]), on a connection of its own: where
    /// the caller is in no transaction, which would hold the table against it.
    pub(crate) fn free_lfs_rows(&self) -> Result<(), Error> {
        let entity = self.entity()?;
        let keys = blob_keys(&entity)?;
        if !keys.is_empty() {
            let (table, postgres, tx) = entity.with_group(GIT_LFS_OBJECT, |definition, dialect, _, tx| {
                Ok((
                    quoted(dialect, &moqui_db::sql::physical_name(dialect, &definition.table_name)),
                    !moqui_db::sql::is_mysql(dialect),
                    tx.clone(),
                ))
            })?;
            for key in &keys {
                let (table, key) = (
                    &table,
                    entity.with_group(GIT_LFS_OBJECT, |_, dialect, _, _| Ok(quoted(dialect, key)))?,
                );
                tx.with_reserve(|conn| {
                    if postgres {
                        conn.execute(KEY_WAIT, &[])?;
                        let dropped =
                            conn.execute(&format!("ALTER TABLE {table} DROP CONSTRAINT IF EXISTS {key}"), &[]);
                        conn.execute("RESET lock_timeout", &[])?;
                        dropped
                    } else {
                        conn.execute(&format!("ALTER TABLE {table} DROP FOREIGN KEY {key}"), &[])
                    }
                })?;
                tracing::info!(
                    "dropped the foreign key {key} of {table}: a large file of a repository on disk has no blob"
                );
            }
        }
        self.inner.lfs_rows_free.store(true, Ordering::Release);
        Ok(())
    }

    /// In a transaction of its own that ends before a file goes: a row is deleted for good first.
    pub(crate) fn lfs_own_tx<T>(entity: &EntityFacade, body: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        Ok(entity
            .transactions_for(GIT_LFS_OBJECT)?
            .run(TransactionAttribute::ForceNew, None, || {
                body().map_err(|err| moqui_lib::error::Error::new(err.message()))
            })?)
    }

    /// Record that the content of a row is on the disk now.
    pub(crate) fn lfs_now_on_disk(row: &mut EntityValue, entity: &EntityFacade) -> Result<(), Error> {
        row.set("storageKind", Value::string(ON_DISK));
        Ok(row.update(entity)?)
    }
}

fn quoted(dialect: &moqui_db::dialect::Dialect, name: &str) -> String {
    moqui_db::sql::quote_ident(dialect, name)
}

/// The foreign keys the database has from `GitLfsObject` to another table: one before the model had none.
fn blob_keys(entity: &EntityFacade) -> Result<Vec<String>, Error> {
    if !entity.table_ready(GIT_LFS_OBJECT) {
        return Ok(Vec::new());
    }
    let (sql, table, tx) = entity.with_group(GIT_LFS_OBJECT, |definition, dialect, _, tx| {
        Ok((
            moqui_db::sql::catalog::schema_catalog(dialect).map(|catalog| catalog.foreign_keys),
            moqui_db::sql::physical_name(dialect, &definition.table_name),
            tx.clone(),
        ))
    })?;
    let Some(sql) = sql else {
        return Ok(Vec::new());
    };
    let rows = tx.with_reserve(|conn| conn.query(sql, &[]))?;
    let mut keys = Vec::new();
    for row in &rows {
        let of = |name: &str| {
            row.columns
                .iter()
                .find(|(column, _)| column.eq_ignore_ascii_case(name))
                .and_then(|(_, value)| text(Some(value)))
                .unwrap_or_default()
        };
        if of("table_name").eq_ignore_ascii_case(&table) {
            keys.push(of("constraint_name"));
        }
    }
    keys.sort();
    keys.dedup();
    Ok(keys)
}

#[cfg(test)]
#[path = "lfs_store_tests.rs"]
mod tests;
