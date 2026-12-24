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

//! The malware scan (`moqui_core::resource::malware`) of the files that git objects bring: a push's or a fetch's pack in
//! quarantine, and what a mirror's or an import's fetch wrote beside the refs. One file is in memory at a time.

use std::collections::HashSet;

use gix::objs::Kind;
use gix::ObjectId;

use crate::ops;
use crate::store::GitStore;
use moqui_core::context::Error;
use moqui_core::resource::malware;

/// How an object is read, by its id.
type Find<'a> = &'a dyn Fn(&ObjectId) -> Result<Option<(Kind, Vec<u8>)>, Error>;

/// Scan the files that `tips` bring to refs that were at `haves`, in the store they were fetched into; nothing with no
/// scanner set. `place` says where they were to go.
///
/// # Errors
///
/// What the fetch says of the first file refused; no ref is to name any of it then.
pub(crate) fn scan_new(store: &dyn GitStore, tips: &[ObjectId], haves: &[ObjectId], place: &str) -> Result<(), Error> {
    if !malware::is_on() {
        return Ok(());
    }
    let brought = super::plan::plan(store, tips, haves, &[], &HashSet::new(), &[])?;
    scan_files(&brought.objects, &|id| store.find(id), place)
}

/// Scan the files among `objects`.
///
/// # Errors
///
/// As [`scan_new`].
pub(super) fn scan_files(objects: &[ObjectId], find: Find<'_>, place: &str) -> Result<(), Error> {
    let Some(mut round) = malware::Round::of(malware::Giver::Caller) else {
        return Ok(());
    };
    // the git worker's place goes to others for as long as it takes, not for each file
    let refused = moqui_core::service::outside(|| {
        for id in objects {
            let Some((Kind::Blob, content)) = find(id)? else {
                continue;
            };
            round.renew();
            if let Err(refusal) = round.scan(&id.to_string(), content.len() as u64, &mut content.as_slice()) {
                let name = match name_of(id, objects, find) {
                    Some(name) => format!("{name} ({id})"),
                    None => id.to_string(),
                };
                return Ok(Some((name, refusal)));
            }
        }
        Ok::<_, Error>(None)
    });
    let refused = refused.unwrap_or_else(|| {
        let why = "as many pushes as may be are waiting for the scanner".to_string();
        Ok(Some((place.to_string(), malware::Refusal::Unavailable(why))))
    })?;
    match refused {
        None => Ok(()),
        Some((name, refusal)) => {
            let file = malware::Incoming {
                name: &name,
                place,
                giver: malware::Giver::Caller,
            };
            Err(malware::refuse(&file, &refusal))
        }
    }
}

/// The name a tree among `objects` gives the file `id`.
fn name_of(id: &ObjectId, objects: &[ObjectId], find: Find<'_>) -> Option<String> {
    objects.iter().find_map(|tree| {
        let Some((Kind::Tree, data)) = find(tree).ok()? else {
            return None;
        };
        let tree = gix::objs::TreeRef::from_bytes(&data, ops::HASH).ok()?;
        let entry = tree.entries.iter().find(|entry| *entry.oid == **id)?;
        Some(entry.filename.to_string())
    })
}
