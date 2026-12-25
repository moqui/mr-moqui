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

//! The sync's plan against an in-memory server.

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde_json::json;

use super::*;

const MINE: &str = "/dav/addressbooks/joe/BOOK1/";
const SHARED: &str = "/dav/addressbooks/joe/SHARED/";

/// A PNG of one pixel, as base64.
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

/// A server of books, each a ctag and cards by href (etag, vCard text), with the requests it was asked.
#[derive(Default)]
struct Fake {
    books: RefCell<Vec<Book>>,
    cards: RefCell<BTreeMap<String, (String, String)>>,
    /// The status a PUT or DELETE of an href answers instead of doing it.
    refuse: RefCell<BTreeMap<String, u16>>,
    unauthorized: bool,
    asked: RefCell<Vec<String>>,
    puts: RefCell<Vec<(String, String)>>,
    tick: RefCell<u32>,
    /// The id a PUT's photo is kept under (`X-MOQUI-ID`), as Mantle gives a new photo one.
    photo_id: RefCell<Option<String>>,
    /// Books that are there though the home does not list them.
    unlisted: RefCell<Vec<String>>,
    /// A PUT answers no `ETag`, as a server does when it stored the card otherwise than sent.
    no_etag: RefCell<bool>,
}

impl Fake {
    fn new() -> Self {
        let fake = Self::default();
        fake.add_book(MINE, "Contacts", "c1", false);
        fake.add_book(SHARED, "Team", "s1", true);
        fake
    }

    fn add_book(&self, href: &str, name: &str, ctag: &str, read_only: bool) {
        self.books.borrow_mut().push(Book {
            href: href.to_string(),
            name: name.to_string(),
            ctag: ctag.to_string(),
            read_only,
        });
    }

    fn card(&self, href: &str, etag: &str, name: &str) {
        let text = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{href}\r\nFN:{name}\r\nN:{name};;;;\r\nTEL;TYPE=CELL:555-0100\r\nEND:VCARD\r\n");
        self.cards
            .borrow_mut()
            .insert(href.to_string(), (etag.to_string(), text));
    }

    fn card_text(&self, href: &str, etag: &str, text: &str) {
        self.cards
            .borrow_mut()
            .insert(href.to_string(), (etag.to_string(), text.to_string()));
    }

    fn bump(&self, book: &str) {
        *self.tick.borrow_mut() += 1;
        let tick = *self.tick.borrow();
        for known in self.books.borrow_mut().iter_mut().filter(|known| known.href == book) {
            known.ctag = format!("{}-{tick}", known.ctag);
        }
    }

    fn asked(&self, what: &str) -> bool {
        self.asked.borrow().iter().any(|asked| asked == what)
    }
}

impl Dav for Fake {
    fn books(&self) -> Result<Vec<Book>, DavError> {
        if self.unauthorized {
            return Err(DavError::Unauthorized);
        }
        self.asked.borrow_mut().push("books".into());
        Ok(self.books.borrow().clone())
    }

    fn list(&self, book: &str) -> Result<Listing, DavError> {
        self.asked.borrow_mut().push(format!("list {book}"));
        let ctag = self
            .books
            .borrow()
            .iter()
            .find(|known| known.href == book)
            .map(|known| known.ctag.clone());
        Ok(Listing {
            ctag,
            etags: self
                .cards
                .borrow()
                .iter()
                .filter(|(href, _)| parent_of(href) == book)
                .map(|(href, (etag, _))| (href.clone(), etag.clone()))
                .collect(),
        })
    }

    fn has_book(&self, book: &str) -> Result<bool, DavError> {
        self.asked.borrow_mut().push(format!("has {book}"));
        Ok(self.books.borrow().iter().any(|known| known.href == book)
            || self.unlisted.borrow().iter().any(|known| known == book))
    }

    fn multiget(&self, book: &str, hrefs: &[String]) -> Result<Vec<Fetched>, DavError> {
        self.asked
            .borrow_mut()
            .push(format!("multiget {book} {}", hrefs.join(" ")));
        Ok(hrefs
            .iter()
            .map(|href| match self.cards.borrow().get(href) {
                Some((etag, text)) => Fetched {
                    href: href.clone(),
                    etag: etag.clone(),
                    data: Some(text.clone()),
                },
                None => Fetched {
                    href: href.clone(),
                    etag: String::new(),
                    data: None,
                },
            })
            .collect())
    }

    fn put(&self, href: &str, card: &str, condition: Condition<'_>) -> Result<Answer, DavError> {
        self.puts.borrow_mut().push((href.to_string(), card.to_string()));
        if let Some(status) = self.refuse.borrow().get(href) {
            return Ok(Answer {
                status: *status,
                etag: None,
            });
        }
        let current = self.cards.borrow().get(href).map(|(etag, _)| etag.clone());
        match (condition, current.as_deref()) {
            (Condition::IfMatch(want), Some(have)) if want != have => {
                return Ok(Answer {
                    status: 412,
                    etag: None,
                })
            }
            (Condition::IfMatch(_), None) => {
                return Ok(Answer {
                    status: 404,
                    etag: None,
                })
            }
            (Condition::IfNoneMatch, Some(_)) => {
                return Ok(Answer {
                    status: 412,
                    etag: None,
                })
            }
            _ => {}
        }
        let etag = format!("\"e-{}\"", self.puts.borrow().len());
        let card = match self.photo_id.borrow().as_deref() {
            Some(id) => card.replacen("PHOTO;", &format!("PHOTO;X-MOQUI-ID={id};"), 1),
            None => card.to_string(),
        };
        self.card_text(href, &etag, &card);
        self.bump(&parent_of(href));
        Ok(Answer {
            status: if current.is_some() { 204 } else { 201 },
            etag: (!*self.no_etag.borrow()).then_some(etag),
        })
    }

    fn delete(&self, href: &str, etag: Option<&str>) -> Result<Answer, DavError> {
        self.asked.borrow_mut().push(format!("delete {href}"));
        if let Some(status) = self.refuse.borrow().get(href) {
            return Ok(Answer {
                status: *status,
                etag: None,
            });
        }
        let current = self.cards.borrow().get(href).map(|(etag, _)| etag.clone());
        let status = match current {
            None => 404,
            Some(have) if etag.is_some_and(|want| want != have) => 412,
            Some(_) => {
                self.cards.borrow_mut().remove(href);
                self.bump(&parent_of(href));
                204
            }
        };
        Ok(Answer { status, etag: None })
    }
}

fn group(id: i64, href: &str, ctag: &str, read_only: bool, title: &str) -> LocalGroup {
    LocalGroup {
        id,
        source_id: Some(href.to_string()),
        ctag: Some(ctag.to_string()),
        read_only,
        title: Some(title.to_string()),
    }
}

/// The phone in step with the fake: its groups at their ctags, a raw contact for each card.
fn synced(fake: &Fake) -> LocalState {
    let groups = fake
        .books
        .borrow()
        .iter()
        .enumerate()
        .map(|(index, book)| group(index as i64 + 1, &book.href, &book.ctag, book.read_only, &book.name))
        .collect();
    let contacts = fake
        .cards
        .borrow()
        .iter()
        .enumerate()
        .map(|(index, (href, (etag, _)))| LocalContact {
            id: 100 + index as i64,
            version: 1,
            source_id: Some(href.clone()),
            etag: Some(etag.clone()),
            book: Some(parent_of(href)),
            ..LocalContact::default()
        })
        .collect();
    LocalState {
        groups,
        contacts,
        ..LocalState::default()
    }
}

fn contact_mut<'a>(local: &'a mut LocalState, href: &str) -> &'a mut LocalContact {
    local
        .contacts
        .iter_mut()
        .find(|contact| contact.source_id.as_deref() == Some(href))
        .unwrap()
}

fn rows(value: serde_json::Value) -> Vec<Row> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row.as_object().unwrap().clone())
        .collect()
}

fn name_rows(name: &str) -> Vec<Row> {
    rows(json!([
        {"mimetype": rows::NAME, "data1": name, "data3": name},
        {"mimetype": rows::PHONE, "data1": "555-0199", "data2": "2"}
    ]))
}

fn written<'a>(plan: &'a Plan, href: &str) -> &'a CardWrite {
    plan.cards
        .iter()
        .find(|card| card.source_id == href)
        .unwrap_or_else(|| panic!("{href} written in {plan:#?}"))
}

#[test]
fn a_first_sync_adds_the_groups_and_fetches_every_card() {
    let fake = Fake::new();
    fake.card(&format!("{MINE}a.vcf"), "\"1\"", "Ann");
    fake.card(&format!("{SHARED}t.vcf"), "\"1\"", "Tom");
    let plan = super::plan(&fake, &LocalState::default()).unwrap();
    assert_eq!(plan.groups_add.len(), 2);
    let shared = plan.groups_add.iter().find(|group| group.source_id == SHARED).unwrap();
    assert!(shared.read_only && shared.title == "Team" && shared.ctag == "s1");
    let ann = written(&plan, &format!("{MINE}a.vcf"));
    assert_eq!((ann.id, ann.book.as_str(), ann.read_only), (None, MINE, false));
    assert_eq!(ann.etag, "\"1\"");
    assert!(ann
        .rows
        .iter()
        .any(|row| rows::column(row, "mimetype") == rows::GROUP_MEMBERSHIP
            && rows::column(row, "group_sourceid") == MINE));
    assert!(written(&plan, &format!("{SHARED}t.vcf")).read_only);
    assert_eq!(plan.stats.fetched, 2);
}

#[test]
fn new_changed_and_gone_server_cards_and_an_unchanged_book_skipped() {
    let fake = Fake::new();
    fake.card(&format!("{MINE}a.vcf"), "\"1\"", "Ann");
    fake.card(&format!("{MINE}b.vcf"), "\"1\"", "Bob");
    fake.card(&format!("{SHARED}t.vcf"), "\"1\"", "Tom");
    let local = synced(&fake);
    // nothing changed: both books skipped by their ctags, nothing written
    let plan = super::plan(&fake, &local).unwrap();
    assert_eq!(plan.stats.books_skipped, 2);
    assert!(plan.cards.is_empty() && plan.deletes.is_empty() && plan.groups_update.is_empty());
    assert!(!fake.asked(&format!("list {MINE}")));
    // on the server: Ann changed, Bob gone, Cid new
    fake.card(&format!("{MINE}a.vcf"), "\"2\"", "Ann Two");
    fake.cards.borrow_mut().remove(&format!("{MINE}b.vcf"));
    fake.card(&format!("{MINE}c.vcf"), "\"1\"", "Cid");
    fake.bump(MINE);
    let plan = super::plan(&fake, &local).unwrap();
    let bob = local
        .contacts
        .iter()
        .find(|c| c.source_id.as_deref() == Some(&format!("{MINE}b.vcf")));
    assert_eq!(plan.deletes, vec![bob.unwrap().id]);
    let ann = written(&plan, &format!("{MINE}a.vcf"));
    assert!(ann.id.is_some() && ann.etag == "\"2\"");
    assert_eq!(written(&plan, &format!("{MINE}c.vcf")).id, None);
    assert_eq!(plan.cards.len(), 2);
    assert_eq!(plan.stats.books_skipped, 1, "the shared book is unchanged");
    let update = &plan.groups_update[0];
    assert_eq!(
        (update.id, update.ctag.as_str()),
        (1, fake.books.borrow()[0].ctag.as_str())
    );
}

#[test]
fn a_phone_edit_add_and_delete_go_up() {
    let fake = Fake::new();
    fake.card(&format!("{MINE}a.vcf"), "\"1\"", "Ann");
    fake.card(&format!("{MINE}b.vcf"), "\"1\"", "Bob");
    let mut local = synced(&fake);
    let ann = contact_mut(&mut local, &format!("{MINE}a.vcf"));
    ann.dirty = true;
    ann.version = 3;
    ann.rows = name_rows("Annie");
    let bob_id = {
        let bob = contact_mut(&mut local, &format!("{MINE}b.vcf"));
        bob.deleted = true;
        bob.id
    };
    // made on the phone in no group: the default book, the first writable one
    local.contacts.push(LocalContact {
        id: 7,
        version: 1,
        dirty: true,
        rows: name_rows("Neo"),
        ..LocalContact::default()
    });
    let plan = super::plan(&fake, &local).unwrap();
    assert_eq!(plan.stats.uploaded, 2);
    assert_eq!(plan.stats.deleted_on_server, 1);
    assert_eq!(plan.deletes, vec![bob_id]);
    assert!(!fake.cards.borrow().contains_key(&format!("{MINE}b.vcf")));
    let clean_ann = plan
        .clean
        .iter()
        .find(|clean| clean.source_id.ends_with("a.vcf"))
        .unwrap();
    assert_eq!(clean_ann.version, 3);
    assert!(fake.cards.borrow()[&format!("{MINE}a.vcf")].1.contains("FN:Annie"));
    let new = plan.clean.iter().find(|clean| clean.id == 7).unwrap();
    assert!(
        new.source_id.starts_with(MINE) && new.source_id.ends_with(".vcf"),
        "{new:?}"
    );
    assert_eq!(new.book, MINE);
    let uid = new.source_id.trim_start_matches(MINE).trim_end_matches(".vcf");
    assert!(
        fake.cards.borrow()[&new.source_id].1.contains(&format!("UID:{uid}")),
        "a new card's UID is its name"
    );
    // the uploads' own etags are not fetched back
    assert!(plan.cards.is_empty(), "{:#?}", plan.cards);
    assert_eq!(plan.groups_update[0].ctag, fake.books.borrow()[0].ctag);
}

/// A PUT answered with no `ETag` (Mantle stored the card otherwise than sent: its company the person's next one), of a
/// changed card and of a new one: each is fetched back in the same sync over its raw contact, guarded by its `VERSION`
/// (an edit made during the sync wins there), and keeps [`super::NO_ETAG`] until then, so when that fetch does not
/// land the next PUT is refused (412) and the server's card wins.
#[test]
fn a_put_answered_with_no_etag_is_fetched_back_guarded_by_its_version() {
    let fake = Fake::new();
    let ann_href = format!("{MINE}a.vcf");
    fake.card(&ann_href, "\"1\"", "Ann");
    let mut local = synced(&fake);
    let ann = contact_mut(&mut local, &ann_href);
    ann.dirty = true;
    ann.version = 4;
    ann.rows = name_rows("Annie");
    let ann_id = ann.id;
    local.contacts.push(LocalContact {
        id: 7,
        version: 2,
        dirty: true,
        rows: name_rows("Neo"),
        ..LocalContact::default()
    });
    *fake.no_etag.borrow_mut() = true;
    let plan = super::plan(&fake, &local).unwrap();
    assert_eq!(plan.stats.uploaded, 2);
    for (id, version) in [(ann_id, 4), (7, 2)] {
        let clean = plan.clean.iter().find(|clean| clean.id == id).unwrap();
        assert_eq!(clean.etag, super::NO_ETAG);
        let card = written(&plan, &clean.source_id);
        assert_eq!(
            (card.id, card.version, card.clear_dirty),
            (Some(id), Some(version), false),
            "{card:#?}"
        );
        assert_eq!(card.etag, fake.cards.borrow()[&clean.source_id].0);
    }
    // the fetch did not land (an edit during the sync won): the next PUT is refused and the server's card wins
    *fake.no_etag.borrow_mut() = false;
    let ann = contact_mut(&mut local, &ann_href);
    ann.etag = Some(super::NO_ETAG.to_string());
    ann.rows = name_rows("Annie again");
    let again = super::plan(&fake, &local).unwrap();
    assert_eq!(again.stats.conflicts, 1, "{:#?}", again.stats);
    assert!(fake.cards.borrow()[&ann_href].1.contains("FN:Annie\r\n"));
    assert!(written(&again, &ann_href).clear_dirty);
}

/// The phone's apply of a plan's `clean` when the user edited each contact during the sync (`VERSION` moved on): the
/// href, etag and book are written, `DIRTY` stays (ContactsSync.kt), and the groups take the plan's ctags.
fn applied_with_edits(plan: &Plan, mut local: LocalState, edit: &str) -> LocalState {
    for clean in &plan.clean {
        let contact = local
            .contacts
            .iter_mut()
            .find(|contact| contact.id == clean.id)
            .unwrap();
        contact.source_id = Some(clean.source_id.clone());
        contact.etag = Some(clean.etag.clone());
        contact.book = Some(clean.book.clone());
        contact.version = clean.version + 1;
        contact.rows = name_rows(edit);
    }
    for update in &plan.groups_update {
        let group = local.groups.iter_mut().find(|group| group.id == update.id).unwrap();
        group.ctag = Some(update.ctag.clone());
    }
    local
}

#[test]
fn an_edit_during_the_sync_goes_up_next_time_over_the_same_card_with_its_new_etag() {
    let fake = Fake::new();
    fake.card(&format!("{MINE}a.vcf"), "\"1\"", "Ann");
    let mut local = synced(&fake);
    let ann = contact_mut(&mut local, &format!("{MINE}a.vcf"));
    ann.dirty = true;
    ann.rows = name_rows("Annie");
    local.contacts.push(LocalContact {
        id: 7,
        version: 1,
        dirty: true,
        rows: name_rows("Neo"),
        ..LocalContact::default()
    });
    let plan = super::plan(&fake, &local).unwrap();
    assert_eq!(plan.clean.len(), 2);
    let new_href = plan.clean.iter().find(|clean| clean.id == 7).unwrap().source_id.clone();
    let local = applied_with_edits(&plan, local, "Edited");
    let again = super::plan(&fake, &local).unwrap();
    assert_eq!(again.stats.uploaded, 2, "{:#?}", again.stats);
    assert_eq!(again.stats.conflicts, 0, "the new etag matched: no edit lost");
    let cards = fake.cards.borrow();
    let mine: Vec<&String> = cards.keys().filter(|href| href.starts_with(MINE)).collect();
    assert_eq!(mine.len(), 2, "no card made twice: {mine:?}");
    for href in [format!("{MINE}a.vcf"), new_href.clone()] {
        assert!(cards[&href].1.contains("FN:Edited"), "{href}: {}", cards[&href].1);
    }
    let uid = uid_of(&new_href);
    assert!(
        cards[&new_href].1.contains(&format!("UID:{uid}")),
        "the card made on the phone keeps its UID"
    );
    assert!(again.cards.is_empty(), "nothing fetched back: {:#?}", again.cards);
}

#[test]
fn a_412_the_server_wins_and_a_deleted_card_comes_back() {
    let fake = Fake::new();
    fake.card(&format!("{MINE}a.vcf"), "\"1\"", "Ann");
    fake.card(&format!("{MINE}b.vcf"), "\"1\"", "Bob");
    let mut local = synced(&fake);
    contact_mut(&mut local, &format!("{MINE}a.vcf")).dirty = true;
    contact_mut(&mut local, &format!("{MINE}a.vcf")).rows = name_rows("Annie");
    contact_mut(&mut local, &format!("{MINE}b.vcf")).deleted = true;
    let bob_id = contact_mut(&mut local, &format!("{MINE}b.vcf")).id;
    // both changed on the server since
    fake.card(&format!("{MINE}a.vcf"), "\"9\"", "Ann Server");
    fake.card(&format!("{MINE}b.vcf"), "\"9\"", "Bob Server");
    fake.bump(MINE);
    let plan = super::plan(&fake, &local).unwrap();
    assert_eq!(plan.stats.conflicts, 2);
    assert!(plan.clean.is_empty());
    let ann = written(&plan, &format!("{MINE}a.vcf"));
    assert!(ann.id.is_some() && ann.clear_dirty && ann.etag == "\"9\"");
    assert!(ann.rows.iter().any(|row| rows::column(row, "data1") == "Ann Server"));
    let bob = written(&plan, &format!("{MINE}b.vcf"));
    assert_eq!(
        bob.id, None,
        "the deleted raw contact is removed and the card inserted anew"
    );
    assert_eq!(plan.deletes, vec![bob_id]);
    assert_eq!(plan.cards.len(), 2);
}

#[test]
fn a_read_only_edit_and_delete_are_put_back() {
    let fake = Fake::new();
    fake.card(&format!("{SHARED}t.vcf"), "\"1\"", "Tom");
    fake.card(&format!("{SHARED}u.vcf"), "\"1\"", "Uma");
    fake.card(&format!("{MINE}a.vcf"), "\"1\"", "Ann");
    let mut local = synced(&fake);
    contact_mut(&mut local, &format!("{SHARED}t.vcf")).dirty = true;
    contact_mut(&mut local, &format!("{SHARED}t.vcf")).rows = name_rows("Tommy");
    contact_mut(&mut local, &format!("{SHARED}u.vcf")).deleted = true;
    let uma_id = contact_mut(&mut local, &format!("{SHARED}u.vcf")).id;
    // a book that went read only: the PUT is refused
    contact_mut(&mut local, &format!("{MINE}a.vcf")).dirty = true;
    contact_mut(&mut local, &format!("{MINE}a.vcf")).rows = name_rows("Annie");
    fake.refuse.borrow_mut().insert(format!("{MINE}a.vcf"), 403);
    let plan = super::plan(&fake, &local).unwrap();
    assert!(
        fake.puts.borrow().iter().all(|(href, _)| !href.starts_with(SHARED)),
        "nothing is sent to a read-only book"
    );
    assert_eq!(plan.stats.put_back, 3);
    let tom = written(&plan, &format!("{SHARED}t.vcf"));
    assert!(tom.id.is_some() && tom.read_only && tom.clear_dirty);
    assert!(tom.rows.iter().any(|row| rows::column(row, "data1") == "Tom"));
    assert_eq!(written(&plan, &format!("{SHARED}u.vcf")).id, None);
    assert_eq!(plan.deletes, vec![uma_id]);
    assert!(written(&plan, &format!("{MINE}a.vcf")).clear_dirty);
}

#[test]
fn a_gone_book_takes_its_group_and_contacts_and_a_401_stops_the_sync() {
    let fake = Fake::new();
    fake.card(&format!("{SHARED}t.vcf"), "\"1\"", "Tom");
    let local = synced(&fake);
    fake.books.borrow_mut().retain(|book| book.href != SHARED);
    let plan = super::plan(&fake, &local).unwrap();
    assert_eq!(plan.groups_remove, vec![2]);
    assert_eq!(plan.deletes, vec![local.contacts[0].id]);
    let refused = Fake {
        unauthorized: true,
        ..Fake::new()
    };
    assert_eq!(super::plan(&refused, &local), Err(DavError::Unauthorized));
}

#[test]
fn a_book_left_out_of_the_list_but_still_there_keeps_its_contacts_and_edits() {
    let fake = Fake::new();
    fake.card(&format!("{MINE}a.vcf"), "\"1\"", "Ann");
    fake.card(&format!("{MINE}b.vcf"), "\"1\"", "Bob");
    let mut local = synced(&fake);
    let ann = contact_mut(&mut local, &format!("{MINE}a.vcf"));
    ann.dirty = true;
    ann.rows = name_rows("Ann Edited");
    fake.books.borrow_mut().retain(|book| book.href != MINE);
    fake.unlisted.borrow_mut().push(MINE.to_string());
    let plan = super::plan(&fake, &local).unwrap();
    assert!(plan.deletes.is_empty() && plan.groups_remove.is_empty() && plan.clean.is_empty());
    assert!(fake.puts.borrow().is_empty());
    assert_eq!(plan.stats.failed, 1);
    // listed again: the edit goes up
    fake.add_book(MINE, "Contacts", "c1", false);
    let plan = super::plan(&fake, &local).unwrap();
    assert_eq!((plan.stats.uploaded, plan.stats.failed), (1, 0));
    assert_eq!(plan.clean[0].source_id, format!("{MINE}a.vcf"));
}

#[test]
fn an_edit_not_sent_when_its_book_went_goes_up_to_the_default_book() {
    const OLD: &str = "/dav/addressbooks/joe/OLD/";
    let fake = Fake::new();
    fake.add_book(OLD, "Old", "o1", false);
    fake.card(&format!("{OLD}a.vcf"), "\"1\"", "Ann");
    fake.card(&format!("{OLD}b.vcf"), "\"1\"", "Bob");
    let mut local = synced(&fake);
    let ann = contact_mut(&mut local, &format!("{OLD}a.vcf"));
    ann.dirty = true;
    ann.rows = name_rows("Ann Edited");
    let (ann, bob) = (local.contacts[0].id, local.contacts[1].id);
    fake.books.borrow_mut().retain(|book| book.href != OLD);
    fake.cards.borrow_mut().clear();
    let plan = super::plan(&fake, &local).unwrap();
    assert_eq!(plan.groups_remove, vec![3]);
    assert_eq!(plan.deletes, vec![bob]);
    assert_eq!((plan.clean[0].id, plan.clean[0].book.as_str()), (ann, MINE));
    assert!(fake.puts.borrow()[0].1.contains("Ann Edited"));
    let card = written(&plan, &plan.clean[0].source_id);
    assert_eq!((card.id, card.version), (Some(ann), Some(1)));
    assert!(card.rows.iter().any(|row| rows::column(row, "group_sourceid") == MINE));
}

#[test]
fn a_failed_upload_is_counted_and_the_rest_go_on() {
    let fake = Fake::new();
    fake.card(&format!("{MINE}a.vcf"), "\"1\"", "Ann");
    fake.card(&format!("{MINE}b.vcf"), "\"1\"", "Bob");
    let mut local = synced(&fake);
    for href in ["a.vcf", "b.vcf"] {
        let contact = contact_mut(&mut local, &format!("{MINE}{href}"));
        contact.dirty = true;
        contact.rows = name_rows(href);
    }
    fake.refuse.borrow_mut().insert(format!("{MINE}a.vcf"), 500);
    let plan = super::plan(&fake, &local).unwrap();
    assert_eq!(plan.stats.failed, 1);
    assert_eq!(plan.stats.uploaded, 1);
    assert_eq!(plan.clean.len(), 1);
    assert!(plan.stats.errors[0].contains("a.vcf"));
}

fn hash_of(base64: &str) -> String {
    photo_hash(&base64::engine::general_purpose::STANDARD.decode(base64).unwrap())
}

#[test]
fn a_photo_is_kept_changed_and_removed() {
    let fake = Fake::new();
    let with_photo = |name: &str, id: &str| {
        format!(
            "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:{name}\r\nN:{name};;;;\r\nPHOTO;ENCODING=b;TYPE=PNG;X-MOQUI-ID={id}:{PIXEL}\r\nEND:VCARD\r\n"
        )
    };
    let href = format!("{MINE}p.vcf");
    fake.card_text(&href, "\"1\"", &with_photo("Pia", "PC1"));
    // first sync: the photo is written with its id
    let plan = super::plan(&fake, &LocalState::default()).unwrap();
    let photo = written(&plan, &href).photo.clone().unwrap();
    assert_eq!(
        (photo.keep, photo.data.as_deref(), photo.id.as_deref()),
        (false, Some(PIXEL), Some("PC1"))
    );

    // the card's name changes on the server, its photo does not: the phone's photo is kept
    let mut local = synced(&fake);
    {
        let pia = contact_mut(&mut local, &href);
        pia.photo_id = Some("PC1".into());
        pia.photo_hash = Some("aa11".into());
    }
    fake.card_text(&href, "\"2\"", &with_photo("Pia Two", "PC1"));
    fake.bump(MINE);
    let plan = super::plan(&fake, &local).unwrap();
    assert!(written(&plan, &href).photo.as_ref().unwrap().keep);
    // a new photo on the server is written
    fake.card_text(&href, "\"3\"", &with_photo("Pia Two", "PC2"));
    fake.bump(MINE);
    let plan = super::plan(&fake, &local).unwrap();
    let photo = written(&plan, &href).photo.clone().unwrap();
    assert!(!photo.keep && photo.id.as_deref() == Some("PC2"));
    // the photo removed on the server is removed on the phone
    fake.card(&href, "\"4\"", "Pia Two");
    fake.bump(MINE);
    let plan = super::plan(&fake, &local).unwrap();
    assert_eq!(written(&plan, &href).photo, None);
}

#[test]
fn a_phone_photo_goes_up_by_its_uri_when_unchanged_by_its_bytes_when_changed() {
    let fake = Fake::new();
    let href = format!("{MINE}p.vcf");
    fake.card(&href, "\"1\"", "Pia");
    let mut local = synced(&fake);
    {
        let pia = contact_mut(&mut local, &href);
        pia.dirty = true;
        pia.rows = name_rows("Pia");
        pia.photo_id = Some("PC1".into());
        pia.photo_hash = Some(hash_of(PIXEL));
        pia.thumbnail = Some(PIXEL.into());
    }
    let plan = super::plan(&fake, &local).unwrap();
    let sent = fake.puts.borrow().last().unwrap().1.clone();
    assert!(
        sent.contains("PHOTO;VALUE=uri:urn:moqui:mantle.party.PartyContent:PC1"),
        "{sent}"
    );
    assert!(plan.cards.is_empty(), "nothing to fetch back");

    // changed on the phone: the display photo's bytes, and the card fetched back for the server's photo id
    let mut local = synced(&fake);
    let display = base64::engine::general_purpose::STANDARD.encode(b"\xff\xd8\xff\xe0 a bigger photo");
    {
        let pia = contact_mut(&mut local, &href);
        pia.dirty = true;
        pia.rows = name_rows("Pia");
        pia.photo_id = Some("PC1".into());
        pia.photo_hash = Some("not the thumbnail's".into());
        pia.thumbnail = Some(PIXEL.into());
        pia.display_photo = Some(display.clone());
    }
    let plan = super::plan(&fake, &local).unwrap();
    let sent = fake.puts.borrow().last().unwrap().1.clone();
    let read = moqui_lib::pim::vcard::parse(&sent).remove(0);
    assert_eq!(moqui_lib::object::to_plain_string(&read["photo"]), display);
    let back = written(&plan, &href);
    assert!(!back.clear_dirty, "the clean list clears it, by its VERSION");
    assert_eq!(plan.clean.len(), 1);

    // no photo on the phone any more: no PHOTO
    let mut local = synced(&fake);
    {
        let pia = contact_mut(&mut local, &href);
        pia.dirty = true;
        pia.rows = name_rows("Pia");
        pia.photo_id = Some("PC1".into());
        pia.photo_hash = Some(hash_of(PIXEL));
    }
    super::plan(&fake, &local).unwrap();
    assert!(!fake.puts.borrow().last().unwrap().1.contains("PHOTO"));
}

#[test]
fn a_card_fetched_back_for_its_photo_id_is_guarded_by_its_version_and_keeps_the_phones_photo() {
    let fake = Fake::new();
    *fake.photo_id.borrow_mut() = Some("PC2".into());
    let href = format!("{MINE}p.vcf");
    fake.card(&href, "\"1\"", "Pia");
    let mut local = synced(&fake);
    let display = base64::engine::general_purpose::STANDARD.encode(b"\xff\xd8\xff\xe0 a new photo");
    let pia_id = {
        let pia = contact_mut(&mut local, &href);
        pia.dirty = true;
        pia.version = 4;
        pia.rows = name_rows("Pia");
        pia.photo_id = Some("PC1".into());
        pia.photo_hash = Some("not the thumbnail's".into());
        pia.thumbnail = Some(PIXEL.into());
        pia.display_photo = Some(display.clone());
        pia.id
    };
    // made on the phone with a photo: no source id yet
    local.contacts.push(LocalContact {
        id: 7,
        version: 2,
        dirty: true,
        rows: name_rows("Neo"),
        thumbnail: Some(PIXEL.into()),
        ..LocalContact::default()
    });
    let plan = super::plan(&fake, &local).unwrap();
    assert_eq!(plan.stats.uploaded, 2);
    let new_href = plan.clean.iter().find(|clean| clean.id == 7).unwrap().source_id.clone();
    for (href, id, version) in [(&href, pia_id, 4), (&new_href, 7, 2)] {
        let back = written(&plan, href);
        assert_eq!(
            back.id,
            Some(id),
            "over the raw contact it came from, never a second one"
        );
        assert_eq!(back.version, Some(version), "guarded by the VERSION read");
        assert!(!back.clear_dirty);
        assert_eq!(
            back.photo,
            Some(PhotoWrite {
                keep: true,
                data: None,
                id: Some("PC2".into())
            }),
            "the phone's photo stays; the server's id of it is kept"
        );
    }
    assert_eq!(plan.cards.len(), 2);
    // a card fetched for any other reason is not guarded
    fake.card(&href, "\"9\"", "Pia Server");
    fake.bump(MINE);
    let plan = super::plan(&fake, &synced(&fake)).unwrap();
    assert!(
        plan.cards.iter().all(|card| card.version.is_none()),
        "{:#?}",
        plan.cards
    );
}

#[test]
fn hrefs_uids_and_the_plan_json() {
    assert_eq!(parent_of("/dav/addressbooks/joe/B1/a.vcf"), "/dav/addressbooks/joe/B1/");
    assert_eq!(parent_of("/dav/addressbooks/joe/B1/"), "/dav/addressbooks/joe/");
    let uid = new_uid();
    assert_eq!(uid.len(), 36);
    assert_eq!(&uid[14..15], "4");
    assert_ne!(uid, new_uid());
    // the phone's JSON, as Kotlin writes it, reads; the plan writes camel case
    let local: LocalState = serde_json::from_value(json!({
        "groups": [{"id": 1, "sourceId": MINE, "ctag": "c1", "readOnly": false, "title": "Contacts"}],
        "contacts": [{"id": 5, "version": 2, "sourceId": format!("{MINE}a.vcf"), "etag": "\"1\"", "book": MINE,
            "photoId": null, "photoHash": null, "dirty": true, "deleted": false,
            "rows": [{"mimetype": rows::NAME, "data1": "Ann"}], "thumbnail": null}]
    }))
    .unwrap();
    assert_eq!(local.contacts[0].rows.len(), 1);
    let plan_json = serde_json::to_value(Plan {
        groups_add: vec![GroupAdd::default()],
        ..Plan::default()
    })
    .unwrap();
    for key in [
        "clean",
        "groupsAdd",
        "groupsUpdate",
        "groupsRemove",
        "deletes",
        "cards",
        "stats",
    ] {
        assert!(plan_json.get(key).is_some(), "{key} in {plan_json}");
    }
    assert!(plan_json["groupsAdd"][0].get("sourceId").is_some());
}

/// A few deletions go to the server at once. Many of one book wait: nothing of them is sent and the phone gets their
/// ids to ask about, while other changes go on; what the person then said is done, the deletions sent or the cards
/// brought back.
#[test]
fn many_deletions_at_once_wait_for_the_persons_word() {
    let fake = Fake::new();
    for n in 0..20 {
        fake.card(&format!("{MINE}c{n:02}.vcf"), "\"1\"", &format!("Name {n}"));
    }
    let mut local = synced(&fake);
    for n in 0..4 {
        contact_mut(&mut local, &format!("{MINE}c{n:02}.vcf")).deleted = true;
    }
    let few = super::plan(&fake, &local).unwrap();
    assert_eq!((few.stats.deleted_on_server, few.held.len()), (4, 0));
    assert_eq!(few.deletes_sent.get(MINE), Some(&4));
    // a few more the same day are asked about, as with the first ones they are many
    let mut more = synced(&fake);
    let next = contact_mut(&mut more, &format!("{MINE}c04.vcf"));
    next.deleted = true;
    let next = next.id;
    more.deletes_sent = [(MINE.to_string(), 5)].into();
    let plan = super::plan(&fake, &more).unwrap();
    assert_eq!((plan.stats.deleted_on_server, plan.held), (0, vec![next]));

    let mut local = synced(&fake);
    let ids: Vec<i64> = (4..12)
        .map(|n| {
            let contact = contact_mut(&mut local, &format!("{MINE}c{n:02}.vcf"));
            contact.deleted = true;
            contact.id
        })
        .collect();
    let edited = contact_mut(&mut local, &format!("{MINE}c15.vcf"));
    edited.dirty = true;
    edited.rows = name_rows("Edited");
    fake.bump(MINE);
    let before = fake.cards.borrow().len();
    let plan = super::plan(&fake, &local).unwrap();
    assert_eq!(plan.held, ids);
    assert_eq!((plan.stats.deleted_on_server, plan.stats.uploaded), (0, 1));
    assert!(
        plan.deletes.is_empty(),
        "they stay deleted on the phone meanwhile: {plan:#?}"
    );
    assert!(plan
        .cards
        .iter()
        .all(|card| card.id.is_none_or(|id| !ids.contains(&id))));
    assert_eq!(fake.cards.borrow().len(), before);

    // two brought back, the others deleted on the server too
    local.deletes_undone = ids[..2].to_vec();
    local.deletes_approved = ids[2..].to_vec();
    let plan = super::plan(&fake, &local).unwrap();
    assert!(plan.held.is_empty());
    assert_eq!(plan.stats.deleted_on_server, 6);
    assert_eq!(fake.cards.borrow().len(), before - 6);
    for n in 4..6 {
        assert_eq!(written(&plan, &format!("{MINE}c{n:02}.vcf")).id, None, "written anew");
    }
}

#[test]
fn how_many_deletions_are_asked_about() {
    for (deletes, cards, asked) in [
        (1, 1, false),
        (5, 5, false),
        (6, 6, true),
        (6, 30, false),
        (7, 30, true),
        (50, 1_000, false),
        (51, 1_000, true),
    ] {
        assert_eq!(too_many(deletes, cards), asked, "{deletes} of {cards}");
    }
}

/// A raw contact goes only to a card right in its own book.
#[test]
fn a_raw_contact_is_sent_only_to_a_card_of_its_book() {
    assert!(in_book(&format!("{MINE}a.vcf"), MINE));
    assert!(in_book(&format!("{MINE}a%20b.c.vcf"), MINE));
    for href in [
        format!("{SHARED}a.vcf"),
        format!("{MINE}x/a.vcf"),
        format!("{MINE}%2E%2e"),
        format!("{MINE}..%2fa.vcf"),
        MINE.to_string(),
    ] {
        assert!(!in_book(&href, MINE), "{href}");
    }
    let fake = Fake::new();
    fake.card(&format!("{MINE}a.vcf"), "\"1\"", "Ann");
    fake.add_book("/dav/addressbooks/joe/OTHER/", "Other", "o1", false);
    fake.card("/dav/addressbooks/joe/OTHER/b.vcf", "\"1\"", "Bob");
    let mut local = synced(&fake);
    let ann = contact_mut(&mut local, &format!("{MINE}a.vcf"));
    ann.source_id = Some("/dav/addressbooks/joe/OTHER/b.vcf".to_string());
    ann.deleted = true;
    let plan = super::plan(&fake, &local).unwrap();
    assert_eq!((plan.stats.deleted_on_server, plan.stats.failed), (0, 1));
    assert_eq!(fake.cards.borrow().len(), 2);
}
