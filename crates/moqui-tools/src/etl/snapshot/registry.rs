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

//! The reviewed mapping sets: one entry each, which the command, its option check, its help and the tests read.

use moqui_core::entity::{crypto::CryptConfig, EntityFacade};
use moqui_lib::error::Error;
use std::path::Path;

use super::{
    agents, approvals, audit, boms, classifications, contact_consent, content, copy, dimensions, events, files,
    gateways, grants, held, identifications, invoices, ledger, ledger_config, marketing, notes, orders, owners,
    party_points, payments, people, periods, preferences, prices, proof, rates, sequences, shipments,
    source::SnapshotSource, Mapper, Mapping, Set,
};

/// An option of the command that only some sets take.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SetOption {
    /// The frozen source's instant, for a set that asks who owned a row then.
    OwnerAsOf,
    /// The index of the copied files.
    ContentIndex,
    /// The directory of the other sets' journals, for a set that asks where a row went.
    KeyMaps,
}

impl SetOption {
    pub const ALL: [Self; 3] = [Self::OwnerAsOf, Self::ContentIndex, Self::KeyMaps];

    #[must_use]
    pub const fn flag(self) -> &'static str {
        match self {
            Self::OwnerAsOf => "--owner-as-of",
            Self::ContentIndex => "--content-index",
            Self::KeyMaps => "--key-maps",
        }
    }

    /// What the flag takes, as the help writes it.
    #[must_use]
    pub const fn takes(self) -> &'static str {
        match self {
            Self::OwnerAsOf => "UNIX_MILLIS",
            Self::ContentIndex => "FILE",
            Self::KeyMaps => "DIR",
        }
    }

    /// Whether a set that takes it needs it.
    #[must_use]
    pub const fn required(self) -> bool {
        matches!(self, Self::OwnerAsOf | Self::KeyMaps)
    }
}

/// What a set is prepared from. A set reads what it needs and leaves the rest.
pub struct Inputs<'a, 's> {
    pub snapshot: &'s str,
    /// The seeded target.
    pub target: &'a EntityFacade,
    /// The frozen source.
    pub source: &'s mut dyn SnapshotSource,
    pub page_size: usize,
    /// The key of the source's encrypted fields.
    pub crypt: Option<CryptConfig>,
    /// [`SetOption::OwnerAsOf`] in microseconds.
    pub owner_as_of: Option<i64>,
    /// [`SetOption::ContentIndex`]: the directory of the copied files and the index's bytes.
    pub content_index: Option<(&'s Path, &'s [u8])>,
    /// [`SetOption::KeyMaps`].
    pub key_maps: Option<&'s Path>,
}

/// A set's mappings and mapper, with what its inputs add to its revision: a journal belongs to those too.
pub struct Prepared<'a> {
    pub mappings: Vec<Mapping>,
    pub mapper: Box<dyn Mapper + 'a>,
    pub input: Option<String>,
}

impl<'a, M: Mapper + 'a> From<(Vec<Mapping>, M)> for Prepared<'a> {
    fn from((mappings, mapper): (Vec<Mapping>, M)) -> Self {
        Self {
            mappings,
            mapper: Box::new(mapper),
            input: None,
        }
    }
}

type Prepare = for<'a> fn(Inputs<'a, '_>) -> Result<Prepared<'a>, Error>;
type Verify = fn(&EntityFacade) -> Result<(), Error>;

/// One set of reviewed mappings.
pub struct SetDef {
    /// `--set`.
    pub name: &'static str,
    /// What it reads, for the help.
    pub covers: &'static str,
    pub options: &'static [SetOption],
    /// Bound to each journal. Change it with every change of what a row becomes.
    pub revision: &'static str,
    pub prepare: Prepare,
    /// A check of the target after the set is whole.
    pub verify: Option<Verify>,
}

impl SetDef {
    /// The set of this source with its mapper.
    ///
    /// # Errors
    ///
    /// Returns an error when an input the set needs is missing or a source table cannot be read.
    pub fn prepare<'a>(&self, inputs: Inputs<'a, '_>) -> Result<(Set, Box<dyn Mapper + 'a>), Error> {
        let snapshot = inputs.snapshot.to_string();
        let prepared = (self.prepare)(inputs)?;
        let revision = match prepared.input {
            Some(input) => format!("{}-{input}", self.revision),
            None => self.revision.into(),
        };
        Ok((
            Set {
                snapshot,
                revision,
                mappings: prepared.mappings,
            },
            prepared.mapper,
        ))
    }
}

/// A set with no options and no check after it.
const fn set(name: &'static str, revision: &'static str, covers: &'static str, prepare: Prepare) -> SetDef {
    SetDef {
        name,
        covers,
        options: &[],
        revision,
        prepare,
        verify: None,
    }
}

/// In the order to run them: each refers to what the target or a set above it holds.
pub static SETS: [SetDef; 45] = [
    SetDef {
        verify: Some(proof::verify),
        ..set(
            "java-proof",
            "java-proof-1",
            "the disposable rehearsal source only",
            |i| {
                let prepared = proof::prepare(i.target, i.crypt)?;
                proof::check_reservations(i.target)?;
                Ok(prepared.into())
            },
        )
    },
    set(
        "java-sequences",
        "java-sequences-1",
        "the last id of each sequence, before anything else writes",
        |i| Ok(sequences::prepare(i.target).into()),
    ),
    set(
        "java-copy",
        "java-copy-6",
        "the tables that kept their shape (parties, products, accounts, facilities, users, types and the rest) under \
         their Java keys, before every set that names them",
        |i| Ok(copy::early(i.target, i.target, i.crypt).into()),
    ),
    set(
        "java-logins",
        "java-logins-1",
        "the sign-in history of the accounts, after java-copy",
        |_| Ok(events::logins().into()),
    ),
    set(
        "java-agents",
        "java-agents-1",
        "the agent skills a person wrote and the lessons, as MR's agent skills and lessons",
        |i| Ok(agents::prepare(i.source, i.target)?.into()),
    ),
    set(
        "java-grants",
        "java-grants-1",
        "group members and permissions, with their audit log",
        |i| Ok(grants::prepare(i.target).into()),
    ),
    set(
        "java-events",
        "java-events-3",
        "password, entity sync and system message histories",
        |_| Ok(events::prepare().into()),
    ),
    set("java-aliases", "java-aliases-1", "screen path aliases", |_| {
        Ok(events::aliases().into())
    }),
    set(
        "java-party-facts",
        "java-party-facts-1",
        "badge scans and party dimensions",
        |_| Ok(events::party_facts().into()),
    ),
    set("java-party-points", "java-party-points-1", "party locations", |_| {
        Ok(party_points::prepare().into())
    }),
    set(
        "java-identifications",
        "java-identifications-1",
        "party, asset and product identifications, a product's other ones among them",
        |i| Ok(identifications::prepare(i.crypt).into()),
    ),
    set(
        "java-product-dimensions",
        "java-product-dimensions-1",
        "legacy product dimensions, as product unit dimensions",
        |i| Ok(dimensions::prepare(i.target).into()),
    ),
    set(
        "java-classifications",
        "java-classifications-3",
        "party classifications",
        |i| Ok(classifications::prepare(i.target).into()),
    ),
    set(
        "java-party-contacts",
        "java-party-contacts-3",
        "party contact mechanisms",
        |i| Ok(periods::party_contacts(i.target).into()),
    ),
    set(
        "java-contact-consent",
        "java-contact-consent-2",
        "the consent an address's solicitation flag stands for, after party contact mechanisms",
        |_| Ok(contact_consent::prepare().into()),
    ),
    set(
        "java-facility-links",
        "java-facility-links-2",
        "facility contacts, groups and parties",
        |i| Ok(periods::facilities(i.target).into()),
    ),
    set(
        "java-catalog-links",
        "java-catalog-links-2",
        "category members, rollups and features",
        |i| Ok(periods::catalog(i.target).into()),
    ),
    set(
        "java-store-links",
        "java-store-links-2",
        "store, store group and product parties, features and subscriptions",
        |i| Ok(periods::store_links(i.target).into()),
    ),
    set(
        "java-merchandising",
        "java-merchandising-2",
        "product associations, store categories and store products",
        |i| Ok(periods::merchandising(i.target).into()),
    ),
    SetDef {
        options: &[SetOption::OwnerAsOf],
        ..set(
            "java-boms",
            "java-boms-2",
            "the manufacturing BOMs of product associations in effect at the cutoff, as draft BOMs",
            |i| {
                let as_of = i.owner_as_of.ok_or_else(|| Error::new("Missing owner cutoff"))?;
                Ok(Prepared {
                    input: Some(as_of.to_string()),
                    ..boms::prepare(i.target, as_of).into()
                })
            },
        )
    },
    set(
        "java-store-policies",
        "java-store-policies-2",
        "store settings and email templates",
        |i| Ok(periods::store_policies(i.target).into()),
    ),
    set(
        "java-prices",
        "java-prices-1",
        "product prices and the registered price rules",
        |i| Ok(prices::prepare(i.target).into()),
    ),
    set(
        "java-asset-links",
        "java-asset-links-3",
        "asset assignments, pools and meter readings",
        |i| Ok(periods::asset_links(i.target).into()),
    ),
    set(
        "java-people",
        "java-people-2",
        "positions, employment pay, benefits and leave",
        |i| Ok(people::prepare(i.target).into()),
    ),
    set(
        "java-marketing",
        "java-marketing-4",
        "contact lists and their templates, campaigns with their organization, segments and tracking visits",
        |i| Ok(marketing::prepare(i.target).into()),
    ),
    set(
        "java-acctg-preferences",
        "java-acctg-preferences-2",
        "each organization's accounting preference, an installed one compared",
        |i| Ok(preferences::prepare(i.target).into()),
    ),
    set(
        "java-ledger-config",
        "java-ledger-config-1",
        "the posting match tables of invoice, item, payment, instrument, tax authority and variance accounts",
        |i| Ok(ledger_config::prepare(i.target).into()),
    ),
    set(
        "java-rates",
        "java-rates-1",
        "unit conversions and exchange rates, each factor a decimal of 12 places",
        |i| Ok(rates::prepare(i.target).into()),
    ),
    set(
        "java-gateways",
        "java-gateways-1",
        "payment gateway configurations, their Authorize.Net and PayTrace options and logins (sealed again on a remote)",
        |i| Ok(gateways::prepare(i.source, i.target, i.crypt)?.into()),
    ),
    set(
        "java-invoices",
        "java-invoices-2",
        "invoices, their items and parties, and each side's book",
        |_| {
            let (mappings, mapper) = invoices::prepare();
            Ok((mappings, copy::deferring(mapper)).into())
        },
    ),
    set(
        "java-shipments",
        "java-shipments-1",
        "shipments, their items, route segments, packages and labels, before the orders whose lines they ship",
        |i| Ok(shipments::prepare(i.source, i.page_size)?.into()),
    ),
    set(
        "java-orders",
        "java-orders-9",
        "orders by seller, with their parts, items, billing and shipment lines (a price held for review left empty)",
        |i| {
            let (mappings, mapper) = orders::prepare(i.source, i.page_size)?;
            Ok((mappings, held::holding(copy::deferring(mapper), i.target)).into())
        },
    ),
    SetDef {
        options: &[SetOption::OwnerAsOf],
        ..set(
            "java-owners",
            "java-owners-5-seller-4",
            "the organization of work, requests, returns, budgets, stock and other records",
            |i| {
                let as_of = i.owner_as_of.ok_or_else(|| Error::new("Missing owner cutoff"))?;
                let (mappings, mapper) = orders::routed(owners::prepare(as_of, i.target), i.source, i.page_size)?;
                let prepared = (mappings, held::holding(copy::deferring(mapper), i.target));
                Ok(Prepared {
                    input: Some(as_of.to_string()),
                    ..prepared.into()
                })
            },
        )
    },
    set(
        "java-work-links",
        "java-work-links-2",
        "work effort associations and recurrence exceptions",
        |i| Ok(periods::work_links(i.target).into()),
    ),
    set(
        "java-work-assignments",
        "java-work-assignments-2",
        "work effort parties, products, assets and contacts",
        |i| Ok(periods::work_assignments(i.target).into()),
    ),
    set(
        "java-business-roles",
        "java-business-roles-2",
        "parties of requests, requirements, deals, accounts and tax authorities",
        |i| Ok(periods::business_roles(i.target).into()),
    ),
    set(
        "java-shipment-work",
        "java-shipment-work-1",
        "the work efforts of shipments, after java-owners",
        |_| Ok(shipments::work().into()),
    ),
    set(
        "java-approvals",
        "java-approvals-1",
        "order decisions and budget reviews, each an approval with its decisions",
        |_| Ok(approvals::prepare().into()),
    ),
    set(
        "java-payments",
        "java-payments-4-seller-5",
        "payments, applications, gateway responses, account movements (one for each capture of a shared payment) and \
         settlement postings",
        |i| {
            let (mappings, mapper) = orders::routed(payments::prepare(), i.source, i.page_size)?;
            Ok((mappings, copy::deferring(mapper)).into())
        },
    ),
    set(
        "java-ledger",
        "java-ledger-2",
        "the ledger postings of no settlement, their entries and reversals, with each organization's months reconciled",
        |i| {
            let (mappings, mapper) = ledger::prepare(i.target);
            Ok((mappings, copy::deferring(mapper)).into())
        },
    ),
    set(
        "java-files",
        "java-files-2",
        "the files kept in the database (dbresource), with their versions",
        |i| Ok(files::prepare(i.target).into()),
    ),
    SetDef {
        options: &[SetOption::OwnerAsOf, SetOption::ContentIndex],
        ..set(
            "java-content",
            "java-content-3",
            "the files attached to records, and their evidence",
            |i| {
                let as_of = i.owner_as_of.ok_or_else(|| Error::new("Missing owner cutoff"))?;
                let (mappings, index, mapper) =
                    content::prepare(i.snapshot, i.target, i.target, as_of, i.content_index)?;
                let input = index.into_iter().chain([as_of.to_string()]);
                Ok(Prepared {
                    input: Some(input.collect::<Vec<_>>().join("-")),
                    ..(mappings, mapper).into()
                })
            },
        )
    },
    set(
        "java-notes",
        "java-notes-3",
        "communication events and dated notes, with their audience",
        |_| Ok(notes::prepare().into()),
    ),
    SetDef {
        options: &[SetOption::KeyMaps],
        ..set(
            "java-copy-late",
            "java-copy-late-6",
            "the copied tables that are detail of the records of the sets above, and the references java-copy left \
             to them in the rows its journal (in --key-maps) says it wrote",
            |i| {
                let key_maps = i.key_maps.ok_or_else(|| Error::new("Missing the directory of java-copy's journal"))?;
                Ok(copy::late(i.target, i.target, i.crypt, key_maps).into())
            },
        )
    },
    SetDef {
        options: &[SetOption::KeyMaps],
        ..set(
            "java-audit",
            "java-audit-3",
            "the audit log of every other record, after all the sets above",
            |i| {
                let key_maps = i
                    .key_maps
                    .ok_or_else(|| Error::new("Missing the key maps of the other sets"))?;
                Ok(audit::prepare(i.target, i.crypt, key_maps)?.into())
            },
        )
    },
];
