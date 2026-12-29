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

//! Validating and loading a Geo data file (plans/archive/Maps.md §6.3, §6.4, steps 3 to 5).
//!
//! - **Validate** ([`read_file`], [`Preparer`]): the whole file read with `moqui_lib::geo`, writing nothing, each row
//!   checked as it is read: its country (the run's, or one the Geo table has), its code's shape and computed IDs (at
//!   most 40 characters), its coordinates, and duplicates; a code's rows grouped, its representative chosen (highest
//!   accuracy, the first in the file among equals). Its finds bypass the entity cache ([`uncached`]).
//! - **Load** ([`Loader::load_batch`]): a batch of items in one transaction, create-or-update by computed ID with each
//!   batch's rows read first, a row that has not changed left alone. A batch that fails is loaded again an item at a
//!   time, so one bad item is rejected and the rest go in.
//! - **Retire** ([`Loader::retire`]), only after a whole load: the codes, place names and points this source key owns
//!   in the run's scope that the new edition no longer has are end-dated (`thruDate`), never deleted, a page of Geo IDs
//!   at a time.
//!
//! An import never changes a row another source key owns (a `GeoPostalCode` of another `sourceKey`, or empty: made by
//! hand), a point of a user's confirmation (`GPP_USER_CONFIRMED`), a record's own location (`GPT_RECORD_LOCATION`),
//! or a Geo whose ID is not of a form it computes (Mantle's `USA_CA`: a state found by lookup is linked to, not
//! renamed). Its own point is the Geo's ID and its source key, so where two sources have a code each writes its own
//! point, and the `priority` of its data set (lower first) makes the active one: in the US the Census point.

use std::collections::{BTreeSet, HashMap, HashSet};

use indexmap::IndexMap;
use moqui_lib::error::Error as LibError;
use moqui_lib::geo::census::ZctaCountyRecord;
use moqui_lib::geo::geonames::{Admin1Record, Admin2Record, CityRecord, CountryRecord};
use moqui_lib::geo::postal::PostalRecord;
use moqui_lib::geo::{self, ids, Format, Granularity, Point, PostalCode, Precision, Record, RowError, RowKey};
use moqui_lib::object::{to_plain_string, Value};

use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;

pub const GEO: &str = "moqui.basic.Geo";
pub const GEO_ASSOC: &str = "moqui.basic.GeoAssoc";
pub const GEO_POINT: &str = "moqui.basic.GeoPoint";
pub const POSTAL_CODE: &str = "moqui.basic.GeoPostalCode";
pub const POSTAL_PLACE: &str = "moqui.basic.GeoPostalCodePlace";
pub const POINT_ASSOC: &str = "moqui.basic.GeoPointAssoc";

const REGIONS: &str = "GAT_REGIONS";
const USER_CONFIRMED: &str = "GPP_USER_CONFIRMED";
const RECORD_LOCATION: &str = "GPT_RECORD_LOCATION";
/// The values of an `In` condition per query.
pub(crate) const IN_CHUNK: usize = 500;
/// The Geo IDs of a page [`Loader::retire`] reads and end-dates in one transaction.
const RETIRE_PAGE: usize = 2000;

/// The data set a run loads.
#[derive(Clone, Debug)]
pub struct DataSet {
    pub data_set_id: String,
    pub source_key: String,
    pub data_source_id: Option<String>,
    pub priority: i64,
    pub format: Format,
    /// Every data set with this source key (a mirror, a later year): the points they wrote are this source's.
    pub owned_set_ids: Vec<String>,
}

/// A country Geo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Country {
    pub geo_id: String,
    pub alpha2: String,
    pub alpha3: String,
}

/// A run's counts, by code (or other record): read is the file's rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub read: u64,
    pub created: u64,
    pub updated: u64,
    pub unchanged: u64,
    pub retired: u64,
    pub rejected: u64,
}

/// What loading one item came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Created,
    Updated,
    Unchanged,
}

impl Change {
    fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::Created, _) | (_, Self::Created) => Self::Created,
            (Self::Updated, _) | (_, Self::Updated) => Self::Updated,
            _ => Self::Unchanged,
        }
    }
}

/// A postal code's rows from the file.
#[derive(Clone, Debug)]
pub struct CodeGroup {
    pub geo_id: String,
    pub country_geo_id: String,
    pub code: PostalCode,
    pub point_id: String,
    pub records: Vec<PostalRecord>,
    pub representative: usize,
}

/// One thing a batch loads.
#[derive(Clone, Debug)]
pub enum Item {
    Code(CodeGroup),
    /// A Census county (`county` true) or place.
    Division {
        geo_id: String,
        point_id: String,
        county: bool,
        record: geo::census::DivisionRecord,
    },
    ZctaCounty {
        county_geo_id: String,
        postal_geo_id: String,
        line: u64,
    },
    Country(CountryRecord),
    Admin1(Admin1Record),
    Admin2(Admin2Record),
    City {
        geo_id: String,
        point_id: String,
        record: CityRecord,
    },
}

impl Item {
    fn line(&self) -> u64 {
        match self {
            Self::Code(group) => group.records.first().map_or(0, |record| record.line),
            Self::Division { record, .. } => record.line,
            Self::ZctaCounty { line, .. } => *line,
            Self::Country(record) => record.line,
            Self::Admin1(record) => record.line,
            Self::Admin2(record) => record.line,
            Self::City { record, .. } => record.line,
        }
    }
}

/// A file read and checked: the items to load, the rows passed over, and what the edition has (for retiring).
#[derive(Debug, Default)]
pub struct Prepared {
    pub items: Vec<Item>,
    pub rejected: Rejections,
    pub rows: u64,
    /// The Geo IDs the file has, with those of rows passed over for another fault whose code (county, place, city)
    /// could still be read ([`RowKey`]): a code is retired only when the new edition does not have it at all.
    pub seen: HashSet<String>,
    /// The (code Geo ID, place name) pairs the file has.
    pub seen_places: HashSet<(String, String)>,
    /// The country Geos the file has.
    pub countries: BTreeSet<String>,
}

/// The rejected rows of a run: every one counted, the first [`super::MAX_KEPT_REJECTIONS`] kept for the error file.
#[derive(Debug, Default)]
pub struct Rejections {
    pub kept: Vec<RowError>,
    pub total: u64,
}

impl Rejections {
    pub fn push(&mut self, error: RowError) {
        self.total += 1;
        if self.kept.len() < super::MAX_KEPT_REJECTIONS {
            self.kept.push(error);
        }
    }

    pub fn extend(&mut self, errors: impl IntoIterator<Item = RowError>) {
        for error in errors {
            self.push(error);
        }
    }
}

/// The country Geo of an ISO alpha-2 or alpha-3 code, as the framework.
fn find_country(facade: &EntityFacade, code: &str) -> Result<Option<Country>, LibError> {
    let code = code.trim().to_ascii_uppercase();
    let field = if code.len() == 2 {
        "geoCodeAlpha2"
    } else {
        "geoCodeAlpha3"
    };
    let found = facade
        .find(GEO)?
        .use_cache(false)
        .eq("geoTypeEnumId", Value::string("GEOT_COUNTRY"))
        .eq(field, Value::string(&code))
        .list()?;
    let country = found.iter().next().map(country_of);
    Ok(country)
}

fn country_of(row: &EntityValue) -> Country {
    Country {
        geo_id: text_of(row, "geoId"),
        alpha2: text_of(row, "geoCodeAlpha2"),
        alpha3: text_of(row, "geoCodeAlpha3"),
    }
}

/// The country Geo of `geo_id`, when it is one.
///
/// # Errors
///
/// A database error.
pub fn country_by_id(facade: &EntityFacade, geo_id: &str) -> Result<Option<Country>, LibError> {
    let row = uncached(facade, GEO)?.eq("geoId", Value::string(geo_id)).one()?;
    Ok(row
        .filter(|row| text_of(row, "geoTypeEnumId") == "GEOT_COUNTRY")
        .map(|row| country_of(&row)))
}

fn text_of(row: &EntityValue, field: &str) -> String {
    row.get(field).map(to_plain_string).unwrap_or_default()
}

/// Why a file could not be prepared: it does not read as a whole, or a lookup failed.
#[derive(Debug)]
pub enum ReadFailure {
    /// Not the member, a missing header column, a decompression limit.
    File(LibError),
    /// A database error while looking a country up.
    Database(LibError),
}

/// Read and check the file at `path` (the zip member `member`, or the file) as the run's set's format, writing nothing,
/// each row checked as it is read: the records are grouped into the items to load as they come, never held twice
/// (plans/archive/Maps.md §6.3, the forced refresh's memory). `country` is the run's: a row of another country is passed over.
///
/// # Errors
///
/// The file as a whole does not read, or a country lookup fails.
pub fn read_file(
    facade: &EntityFacade,
    set: &DataSet,
    country: Option<&Country>,
    path: &std::path::Path,
    member: Option<&str>,
    limits: &geo::text::Limits,
    heartbeat: &mut dyn FnMut(),
) -> Result<Prepared, ReadFailure> {
    let mut preparer = Preparer::new(facade, set, country);
    let mut seen = 0_u64;
    let rows = geo::text::read_file(path, member, limits, |reader| {
        geo::parse(set.format, reader, &mut |row| {
            seen += 1;
            if seen.is_multiple_of(HEARTBEAT_ROWS) {
                heartbeat();
            }
            preparer.add(row);
        })
    })
    .map_err(ReadFailure::File)?;
    preparer.finish(rows).map_err(ReadFailure::Database)
}

/// How often, in rows, a long read calls its heartbeat.
const HEARTBEAT_ROWS: u64 = 50_000;

/// A file's rows checked as they are read ([`read_file`]): each row's country (the run's, or one the Geo table has), its
/// code's shape and computed IDs (at most 40 characters), its coordinates, and duplicates; a code's rows grouped, its
/// representative chosen at the end (highest accuracy, the first in the file among equals).
pub struct Preparer<'a> {
    facade: &'a EntityFacade,
    set: &'a DataSet,
    country: Option<&'a Country>,
    prepared: Prepared,
    countries: HashMap<String, Option<Country>>,
    groups: IndexMap<String, CodeGroup>,
    zcta_counties: Vec<ZctaCountyRecord>,
    /// The first line of each key a valid row had, for duplicates (a rejected row's key never makes one).
    lines: HashMap<String, u64>,
    /// The first database error: the rows after it are not checked, and [`Self::finish`] returns it.
    failed: Option<LibError>,
}

impl<'a> Preparer<'a> {
    #[must_use]
    pub fn new(facade: &'a EntityFacade, set: &'a DataSet, country: Option<&'a Country>) -> Self {
        let mut countries = HashMap::new();
        if let Some(country) = country {
            countries.insert(country.alpha2.clone(), Some(country.clone()));
            countries.insert(country.alpha3.clone(), Some(country.clone()));
        }
        Self {
            facade,
            set,
            country,
            prepared: Prepared::default(),
            countries,
            groups: IndexMap::new(),
            zcta_counties: Vec::new(),
            lines: HashMap::new(),
            failed: None,
        }
    }

    fn lookup(&mut self, code: &str) -> Result<Option<Country>, LibError> {
        let code = code.to_ascii_uppercase();
        if let Some(found) = self.countries.get(&code) {
            return Ok(found.clone());
        }
        let found = find_country(self.facade, &code)?;
        self.countries.insert(code, found.clone());
        Ok(found)
    }

    /// Check one row as read: a record, or a row the parser passed over.
    pub fn add(&mut self, row: Result<Record, RowError>) {
        if self.failed.is_some() {
            return;
        }
        let checked = match row {
            Ok(record) => self.add_record(record),
            Err(mut error) => {
                let key = error.key.take();
                self.prepared.rejected.push(error);
                match key {
                    Some(key) => self.add_key(*key),
                    None => Ok(()),
                }
            }
        };
        if let Err(err) = checked {
            self.failed = Some(err);
        }
    }

    /// A row passed over whose code could be read keeps that code in the edition.
    fn add_key(&mut self, key: RowKey) -> Result<(), LibError> {
        let run = self.country;
        let geo_id = match key {
            RowKey::Postal {
                country: code_country,
                code,
            } => match self.lookup(&code_country)? {
                Some(found) if run.is_none_or(|run| run.geo_id == found.geo_id) => {
                    ids::postal_code_geo_id(&found.geo_id, &code).ok()
                }
                _ => None,
            },
            RowKey::Fips(geoid) if self.set.format == Format::CensusCounties => ids::county_geo_id(&geoid).ok(),
            RowKey::Fips(geoid) if self.set.format == Format::CensusPlaces => ids::place_geo_id(&geoid).ok(),
            RowKey::Fips(_) => None,
            RowKey::City {
                country: city_country,
                geonameid,
            } => match self.lookup(&city_country)? {
                Some(found) => ids::city_geo_id(&found.geo_id, &geonameid).ok(),
                None => None,
            },
        };
        if let Some(geo_id) = geo_id {
            self.prepared.seen.insert(geo_id);
        }
        Ok(())
    }

    /// Whether `key` is new; a duplicate of a valid row before it is rejected.
    fn first(&mut self, key: &str, line: u64, field: &str) -> bool {
        if let Some(first) = self.lines.get(key) {
            self.prepared.rejected.push(duplicate(line, field, Some(first)));
            return false;
        }
        self.lines.insert(key.to_string(), line);
        true
    }

    fn add_record(&mut self, record: Record) -> Result<(), LibError> {
        let set = self.set;
        match record {
            Record::Postal(record) => {
                let run = self.country;
                let row_country = match self.lookup(&record.country)? {
                    Some(found) if run.is_none_or(|run| run.geo_id == found.geo_id) => found,
                    Some(found) => {
                        self.prepared.rejected.push(row_error(
                            record.line,
                            "country",
                            format!(
                                "the row's country {} is not the run's ({})",
                                found.geo_id,
                                run.map_or("", |run| run.geo_id.as_str())
                            ),
                        ));
                        return Ok(());
                    }
                    None => {
                        self.prepared.rejected.push(row_error(
                            record.line,
                            "country",
                            format!("there is no country Geo for {}", record.country),
                        ));
                        return Ok(());
                    }
                };
                add_postal(&mut self.prepared, &mut self.groups, set, &row_country, record);
            }
            Record::County(record) | Record::Place(record) => {
                let county = set.format == Format::CensusCounties;
                let ids = if county {
                    ids::county_geo_id(&record.geoid)
                } else {
                    ids::place_geo_id(&record.geoid)
                }
                .and_then(|geo_id| ids::point_id(&geo_id, &set.source_key).map(|point_id| (geo_id, point_id)));
                let (geo_id, point_id) = match ids {
                    Ok(ids) => ids,
                    Err(message) => {
                        self.prepared.rejected.push(row_error(record.line, "GEOID", message));
                        return Ok(());
                    }
                };
                if !self.first(&geo_id, record.line, "GEOID") {
                    return Ok(());
                }
                self.prepared.seen.insert(geo_id.clone());
                self.prepared.countries.insert("USA".to_string());
                self.prepared.items.push(Item::Division {
                    geo_id,
                    point_id,
                    county,
                    record,
                });
            }
            Record::ZctaCounty(record) => self.zcta_counties.push(record),
            Record::Country(record) => {
                if self.first(&record.iso2, record.line, "ISO") {
                    self.prepared.seen.insert(record.iso2.clone());
                    self.prepared.items.push(Item::Country(record));
                }
            }
            Record::Admin1(record) => {
                let key = format!("{}.{}", record.country, record.code);
                if self.first(&key, record.line, "code") {
                    self.prepared.seen.insert(key);
                    self.prepared.items.push(Item::Admin1(record));
                }
            }
            Record::Admin2(record) => {
                let key = format!("{}.{}.{}", record.country, record.admin1, record.code);
                if self.first(&key, record.line, "code") {
                    self.prepared.seen.insert(key);
                    self.prepared.items.push(Item::Admin2(record));
                }
            }
            Record::City(record) => {
                let Some(row_country) = self.lookup(&record.country)? else {
                    self.prepared.rejected.push(row_error(
                        record.line,
                        "country code",
                        format!("there is no country Geo for {}", record.country),
                    ));
                    return Ok(());
                };
                let ids = ids::city_geo_id(&row_country.geo_id, &record.geonameid)
                    .and_then(|geo_id| ids::point_id(&geo_id, &set.source_key).map(|point_id| (geo_id, point_id)));
                let (geo_id, point_id) = match ids {
                    Ok(ids) => ids,
                    Err(message) => {
                        self.prepared
                            .rejected
                            .push(row_error(record.line, "geonameid", message));
                        return Ok(());
                    }
                };
                if !self.first(&geo_id, record.line, "geonameid") {
                    return Ok(());
                }
                self.prepared.seen.insert(geo_id.clone());
                self.prepared.countries.insert(row_country.geo_id.clone());
                self.prepared.items.push(Item::City {
                    geo_id,
                    point_id,
                    record,
                });
            }
        }
        Ok(())
    }

    /// The file's rows read: each code's representative chosen, the ZCTA-to-county links made.
    ///
    /// # Errors
    ///
    /// The first database error a row met.
    pub fn finish(self, rows: u64) -> Result<Prepared, LibError> {
        let Self {
            set,
            mut prepared,
            groups,
            zcta_counties,
            failed,
            ..
        } = self;
        if let Some(err) = failed {
            return Err(err);
        }
        prepared.rows = rows;
        for (_, mut group) in groups {
            let accuracies: Vec<Option<i32>> = group.records.iter().map(|record| record.accuracy).collect();
            group.representative = geo::representative_index(&accuracies).unwrap_or(0);
            // a place with a point of its own needs that point's ID within 40 characters; one at the representative's
            // point shares the code's point and needs none
            let representative = group.records.get(group.representative).and_then(|record| record.point);
            let mut kept = Vec::with_capacity(group.records.len());
            let mut kept_representative = 0;
            for (index, record) in std::mem::take(&mut group.records).into_iter().enumerate() {
                let sequence = u32::try_from(kept.len() + 1).unwrap_or(u32::MAX);
                let own_point =
                    index != group.representative && record.point.is_some() && record.point != representative;
                if own_point && record.place_name.is_some() {
                    if let Err(message) = ids::place_point_id(&group.geo_id, &set.source_key, sequence) {
                        if let Some(place) = &record.place_name {
                            prepared.seen_places.remove(&(group.geo_id.clone(), place.clone()));
                        }
                        prepared.rejected.push(row_error(record.line, "place", message));
                        continue;
                    }
                }
                if index == group.representative {
                    kept_representative = kept.len();
                }
                kept.push(record);
            }
            group.records = kept;
            group.representative = kept_representative;
            prepared.items.push(Item::Code(group));
        }
        for record in geo::census::largest_share(&zcta_counties) {
            let code = PostalCode {
                normalized: record.zcta.clone(),
                display: record.zcta.clone(),
                granularity: Granularity::Full,
            };
            let ids = ids::postal_code_geo_id("USA", &code)
                .and_then(|postal| ids::county_geo_id(&record.county).map(|county| (postal, county)));
            match ids {
                Ok((postal_geo_id, county_geo_id)) => {
                    prepared.seen.insert(postal_geo_id.clone());
                    prepared.items.push(Item::ZctaCounty {
                        county_geo_id,
                        postal_geo_id,
                        line: record.line,
                    });
                }
                Err(message) => prepared
                    .rejected
                    .push(row_error(record.line, "GEOID_ZCTA5_20", message)),
            }
        }
        prepared.rejected.kept.sort_by_key(|error| error.line);
        Ok(prepared)
    }
}

fn row_error(line: u64, field: &str, message: String) -> RowError {
    RowError::new(line, field, message, "")
}

fn duplicate(line: u64, field: &str, first: Option<&u64>) -> RowError {
    row_error(
        line,
        field,
        match first {
            Some(first) => format!("a duplicate of line {first}"),
            None => "a duplicate".to_string(),
        },
    )
}

/// Add a postal row to its code's group: a second row with no place name, or the same place name, is a duplicate.
fn add_postal(
    prepared: &mut Prepared,
    groups: &mut IndexMap<String, CodeGroup>,
    set: &DataSet,
    country: &Country,
    record: PostalRecord,
) {
    let geo_id = match ids::postal_code_geo_id(&country.geo_id, &record.code) {
        Ok(geo_id) => geo_id,
        Err(message) => {
            prepared.rejected.push(row_error(record.line, "code", message));
            return;
        }
    };
    prepared.seen.insert(geo_id.clone());
    prepared.countries.insert(country.geo_id.clone());
    let point_id = match ids::point_id(&geo_id, &set.source_key) {
        Ok(point_id) => point_id,
        Err(message) => {
            prepared.rejected.push(row_error(record.line, "code", message));
            return;
        }
    };
    let group = groups.entry(geo_id.clone()).or_insert_with(|| CodeGroup {
        geo_id: geo_id.clone(),
        country_geo_id: country.geo_id.clone(),
        code: record.code.clone(),
        point_id,
        records: Vec::new(),
        representative: 0,
    });
    let place = record.place_name.clone().unwrap_or_default();
    if let Some(first) = group
        .records
        .iter()
        .find(|kept| kept.place_name.clone().unwrap_or_default() == place)
    {
        prepared.rejected.push(row_error(
            record.line,
            if place.is_empty() { "code" } else { "place" },
            format!("a duplicate of line {}", first.line),
        ));
        return;
    }
    if !place.is_empty() {
        prepared.seen_places.insert((geo_id, place));
    }
    group.records.push(record);
}

/// A find of `entity` that neither reads nor fills the entity cache. Geo, GeoAssoc and GeoPoint are cached entities,
/// and a run reads every row of its file's scope a chunk at a time: a refresh that changes nothing wrote no row to clear
/// those lists, so each run's reads stayed in the list caches (about 225 MB for the US, plans/archive/Maps.md §6.3).
pub(crate) fn uncached(facade: &EntityFacade, entity: &str) -> Result<moqui_core::entity::EntityFind, LibError> {
    Ok(facade.find(entity)?.use_cache(false))
}

/// The rows of `entity` whose `field` is one of `values`, as the framework, read a chunk at a time, bypassing the
/// entity cache ([`uncached`]); `extra` narrows each query.
pub(crate) fn rows_in(
    facade: &EntityFacade,
    entity: &str,
    field: &str,
    values: &[String],
    extra: &[(&str, &str)],
) -> Result<Vec<EntityValue>, LibError> {
    let mut found = Vec::new();
    for chunk in values.chunks(IN_CHUNK) {
        if chunk.is_empty() {
            continue;
        }
        let mut find =
            uncached(facade, entity)?.condition(Condition::In(field.into(), chunk.iter().map(Value::string).collect()));
        for (name, value) in extra {
            find = find.eq(name, Value::string(*value));
        }
        found.extend(find.list()?.into_values());
    }
    Ok(found)
}

fn keyed(rows: Vec<EntityValue>, field: &str) -> HashMap<String, EntityValue> {
    rows.into_iter().map(|row| (text_of(&row, field), row)).collect()
}

/// Whether the stored `old` is the value `new` would write.
fn same(old: Option<&Value>, new: &Value) -> bool {
    let old_text = old.map(to_plain_string).unwrap_or_default();
    match new {
        Value::Null => old_text.is_empty(),
        Value::F64(number) => old_text.parse::<f64>().is_ok_and(|old| (old - number).abs() < 1e-9),
        Value::I64(number) => old_text.parse::<f64>().is_ok_and(|old| old == *number as f64),
        _ => old_text == to_plain_string(new),
    }
}

/// The fields a [`write`] sets.
struct Fields<'a> {
    /// The primary key.
    pk: &'a [(&'a str, Value)],
    /// Compared with the row; a difference updates it.
    compared: &'a [(&'a str, Value)],
    /// Set only when the row is made.
    on_create: &'a [(&'a str, Value)],
    /// Set when the row is made or updated, not compared (the edition that last wrote it).
    on_write: &'a [(&'a str, Value)],
}

/// Create the row of `entity`, or update `existing` where `fields.compared` differs from it.
fn write(
    facade: &EntityFacade,
    entity: &str,
    existing: Option<&EntityValue>,
    fields: &Fields<'_>,
) -> Result<Change, LibError> {
    match existing {
        None => {
            let mut row = facade.make_value(entity)?;
            for (name, value) in fields
                .pk
                .iter()
                .chain(fields.compared)
                .chain(fields.on_create)
                .chain(fields.on_write)
            {
                if !matches!(value, Value::Null) {
                    row.set(*name, value.clone());
                }
            }
            // keyed by an id of its own, and found by its code, source and name
            if entity == POSTAL_PLACE {
                row.set_sequenced_id_primary(facade)?;
            }
            row.create(facade)?;
            Ok(Change::Created)
        }
        Some(row) => {
            let changed: Vec<&(&str, Value)> = fields
                .compared
                .iter()
                .filter(|(name, value)| !same(row.get(name), value))
                .collect();
            if changed.is_empty() {
                return Ok(Change::Unchanged);
            }
            let mut row = row.clone();
            for (name, value) in changed.into_iter().chain(fields.on_write) {
                row.set(*name, value.clone());
            }
            row.update(facade)?;
            Ok(Change::Updated)
        }
    }
}

/// A child of a Geo by `GAT_REGIONS`.
#[derive(Clone, Debug)]
struct Child {
    geo_id: String,
    alpha2: String,
    numeric: String,
    name: String,
}

/// The rows a batch reads before it writes.
#[derive(Default)]
struct Existing {
    geos: HashMap<String, EntityValue>,
    codes: HashMap<String, EntityValue>,
    /// (country, normalized code, granularity) to the Geo of a code already there.
    code_keys: HashMap<(String, String, String), String>,
    points: HashMap<String, EntityValue>,
    assocs: HashMap<String, EntityValue>,
    places: HashMap<(String, String), EntityValue>,
    /// GeoAssoc rows of GAT_REGIONS, (geoId, toGeoId).
    regions: HashSet<(String, String)>,
}

/// A run's loading: what it writes and its lookups, kept across batches.
pub struct Loader<'a> {
    pub facade: &'a EntityFacade,
    pub set: &'a DataSet,
    pub country: Option<&'a Country>,
    pub edition: String,
    pub now: Value,
    /// The GAT_REGIONS children of a Geo, read once.
    children: HashMap<String, Vec<Child>>,
    /// Country Geos by ISO alpha-2.
    countries: HashMap<String, Option<Country>>,
}

/// What a batch came to: its counts and the items it passed over.
#[derive(Debug, Default)]
pub struct BatchResult {
    pub created: u64,
    pub updated: u64,
    pub unchanged: u64,
    pub rejected: Vec<RowError>,
}

impl<'a> Loader<'a> {
    #[must_use]
    pub fn new(facade: &'a EntityFacade, set: &'a DataSet, country: Option<&'a Country>, edition: String) -> Self {
        Self {
            facade,
            set,
            country,
            edition,
            now: Value::Timestamp(jiff::Timestamp::now()),
            children: HashMap::new(),
            countries: HashMap::new(),
        }
    }

    /// Load `items` in one transaction; when it fails, an item at a time, each failure a rejected row.
    pub fn load_batch(&mut self, items: &[Item]) -> BatchResult {
        match self.transaction(items) {
            Ok(result) => result,
            Err(err) => {
                tracing::warn!(error = %err, data_set = %self.set.data_set_id, "A Geo data batch failed; loading it an item at a time");
                // a lookup made in the rolled-back transaction is gone
                self.children.clear();
                let mut result = BatchResult::default();
                for item in items {
                    match self.transaction(std::slice::from_ref(item)) {
                        Ok(one) => {
                            result.created += one.created;
                            result.updated += one.updated;
                            result.unchanged += one.unchanged;
                            result.rejected.extend(one.rejected);
                        }
                        Err(err) => {
                            self.children.clear();
                            result
                                .rejected
                                .push(row_error(item.line(), "", err.message().to_string()));
                        }
                    }
                }
                result
            }
        }
    }

    fn transaction(&mut self, items: &[Item]) -> Result<BatchResult, LibError> {
        let facade = self.facade;
        let tx = facade.transactions_for(GEO)?;
        tx.run(TransactionAttribute::ForceNew, None, || {
            let existing = self.read_existing(items)?;
            let mut result = BatchResult::default();
            for item in items {
                match self.load_item(item, &existing)? {
                    Ok(Change::Created) => result.created += 1,
                    Ok(Change::Updated) => result.updated += 1,
                    Ok(Change::Unchanged) => result.unchanged += 1,
                    Err(error) => result.rejected.push(error),
                }
            }
            Ok(result)
        })
    }

    fn read_existing(&self, items: &[Item]) -> Result<Existing, LibError> {
        let facade = self.facade;
        let mut geo_ids: Vec<String> = Vec::new();
        let mut point_ids: Vec<String> = Vec::new();
        let mut code_ids: Vec<String> = Vec::new();
        let mut normalized: HashMap<String, Vec<String>> = HashMap::new();
        for item in items {
            match item {
                Item::Code(group) => {
                    geo_ids.push(group.geo_id.clone());
                    code_ids.push(group.geo_id.clone());
                    normalized
                        .entry(group.country_geo_id.clone())
                        .or_default()
                        .push(group.code.normalized.clone());
                    point_ids.push(group.point_id.clone());
                    for (index, record) in group.records.iter().enumerate() {
                        if record.place_name.is_some() {
                            let sequence = u32::try_from(index + 1).unwrap_or(u32::MAX);
                            if let Ok(own) = ids::place_point_id(&group.geo_id, &self.set.source_key, sequence) {
                                point_ids.push(own);
                            }
                        }
                    }
                }
                Item::Division { geo_id, point_id, .. } | Item::City { geo_id, point_id, .. } => {
                    geo_ids.push(geo_id.clone());
                    point_ids.push(point_id.clone());
                }
                Item::ZctaCounty {
                    county_geo_id,
                    postal_geo_id,
                    ..
                } => {
                    geo_ids.push(county_geo_id.clone());
                    geo_ids.push(postal_geo_id.clone());
                }
                Item::Country(record) => geo_ids.push(record.iso3.clone()),
                Item::Admin1(_) | Item::Admin2(_) => {}
            }
        }
        let mut existing = Existing {
            geos: keyed(rows_in(facade, GEO, "geoId", &geo_ids, &[])?, "geoId"),
            points: keyed(rows_in(facade, GEO_POINT, "geoPointId", &point_ids, &[])?, "geoPointId"),
            assocs: keyed(
                rows_in(facade, POINT_ASSOC, "geoPointId", &point_ids, &[])?,
                "geoPointId",
            ),
            ..Existing::default()
        };
        if !code_ids.is_empty() {
            existing.codes = keyed(rows_in(facade, POSTAL_CODE, "geoId", &code_ids, &[])?, "geoId");
            for (country, codes) in &normalized {
                for row in rows_in(
                    facade,
                    POSTAL_CODE,
                    "normalizedCode",
                    codes,
                    &[("countryGeoId", country.as_str())],
                )? {
                    existing.code_keys.insert(
                        (
                            country.clone(),
                            text_of(&row, "normalizedCode"),
                            text_of(&row, "granularityEnumId"),
                        ),
                        text_of(&row, "geoId"),
                    );
                }
            }
            for row in rows_in(
                facade,
                POSTAL_PLACE,
                "geoId",
                &code_ids,
                &[("sourceKey", self.set.source_key.as_str())],
            )? {
                existing
                    .places
                    .insert((text_of(&row, "geoId"), text_of(&row, "placeName")), row);
            }
        }
        if self.set.format == Format::CensusZctaCounty {
            let postal: Vec<String> = items
                .iter()
                .filter_map(|item| match item {
                    Item::ZctaCounty { postal_geo_id, .. } => Some(postal_geo_id.clone()),
                    _ => None,
                })
                .collect();
            for row in rows_in(
                facade,
                GEO_ASSOC,
                "toGeoId",
                &postal,
                &[("geoAssocTypeEnumId", REGIONS)],
            )? {
                existing
                    .regions
                    .insert((text_of(&row, "geoId"), text_of(&row, "toGeoId")));
            }
        }
        Ok(existing)
    }

    /// One item: its change, or its rejection (`Ok(Err(..))`); `Err` is a database error, which fails the batch.
    fn load_item(&mut self, item: &Item, existing: &Existing) -> Result<Result<Change, RowError>, LibError> {
        match item {
            Item::Code(group) => self.load_code(group, existing),
            Item::Division {
                geo_id,
                point_id,
                county,
                record,
            } => {
                let geo_type = if *county { "GEOT_COUNTY" } else { "GEOT_CITY" };
                let change = match self.write_geo(
                    existing,
                    geo_id,
                    geo_type,
                    &[
                        ("geoName", Value::string(&record.name)),
                        ("geoCodeNumeric", Value::string(&record.geoid)),
                    ],
                    record.line,
                )? {
                    Ok(change) => change,
                    Err(error) => return Ok(Err(error)),
                };
                let state = self.admin1("USA", "US", &record.state, &[], Some(&record.state))?;
                let mut change = change;
                if let Some(state) = state {
                    change = change.and(self.link(&state, geo_id, existing)?);
                }
                match self.write_point(
                    existing,
                    geo_id,
                    point_id,
                    Some(record.point),
                    Precision::PlaceEstimate,
                    None,
                )? {
                    Ok(point) => Ok(Ok(change.and(point))),
                    Err(message) => Ok(Err(row_error(record.line, "", message))),
                }
            }
            Item::ZctaCounty {
                county_geo_id,
                postal_geo_id,
                line,
            } => {
                for geo_id in [county_geo_id, postal_geo_id] {
                    if !existing.geos.contains_key(geo_id) {
                        return Ok(Err(row_error(
                            *line,
                            "",
                            format!("Geo {geo_id} is not there: import its Census data set first"),
                        )));
                    }
                }
                let mut change = Change::Unchanged;
                // a ZCTA is in one county: another county's link, the importer's own, goes
                for (from, to) in &existing.regions {
                    if to == postal_geo_id && from != county_geo_id && from.starts_with("USA_C_") {
                        uncached(self.facade, GEO_ASSOC)?
                            .eq("geoId", Value::string(from))
                            .eq("toGeoId", Value::string(to))
                            .list()?
                            .iter()
                            .try_for_each(|row| row.delete(self.facade))?;
                        change = Change::Updated;
                    }
                }
                if !existing
                    .regions
                    .contains(&(county_geo_id.clone(), postal_geo_id.clone()))
                {
                    self.create_region(county_geo_id, postal_geo_id)?;
                    change = if change == Change::Updated {
                        Change::Updated
                    } else {
                        Change::Created
                    };
                }
                Ok(Ok(change))
            }
            Item::Country(record) => self.load_country(record, existing),
            Item::Admin1(record) => self.load_admin1(record),
            Item::Admin2(record) => self.load_admin2(record),
            Item::City {
                geo_id,
                point_id,
                record,
            } => {
                let Some(country) = self.country_of_alpha2(&record.country)? else {
                    return Ok(Err(row_error(
                        record.line,
                        "country code",
                        format!("there is no country Geo for {}", record.country),
                    )));
                };
                let change = match self.write_geo(
                    existing,
                    geo_id,
                    "GEOT_CITY",
                    &[("geoName", Value::string(&record.name))],
                    record.line,
                )? {
                    Ok(change) => change,
                    Err(error) => return Ok(Err(error)),
                };
                let mut change = change;
                if let Some(admin1) = &record.admin1 {
                    if let Some(parent) = self.admin1(&country.geo_id, &country.alpha2, admin1, &[], None)? {
                        change = change.and(self.link(&parent, geo_id, existing)?);
                    }
                }
                match self.write_point(
                    existing,
                    geo_id,
                    point_id,
                    Some(record.point),
                    Precision::PlaceEstimate,
                    None,
                )? {
                    Ok(point) => Ok(Ok(change.and(point))),
                    Err(message) => Ok(Err(row_error(record.line, "", message))),
                }
            }
        }
    }

    /// Create or update the importer's own Geo `geo_id` of `geo_type`; refused when a Geo of that ID is of another
    /// type (another record's).
    fn write_geo(
        &self,
        existing: &Existing,
        geo_id: &str,
        geo_type: &str,
        compared: &[(&str, Value)],
        line: u64,
    ) -> Result<Result<Change, RowError>, LibError> {
        let found = existing.geos.get(geo_id);
        if let Some(row) = found {
            let kind = text_of(row, "geoTypeEnumId");
            if kind != geo_type {
                return Ok(Err(row_error(
                    line,
                    "",
                    format!("Geo {geo_id} is there as {kind}, not {geo_type}: another record's, left as it is"),
                )));
            }
        }
        let mut fields = vec![("geoTypeEnumId", Value::string(geo_type))];
        fields.extend(compared.iter().cloned());
        Ok(Ok(write(
            self.facade,
            GEO,
            found,
            &Fields {
                pk: &[("geoId", Value::string(geo_id))],
                compared: &fields,
                on_create: &[],
                on_write: &[],
            },
        )?))
    }

    /// The source's point `point_id` of `geo_id` and its association, with the area's land area in square meters where
    /// the source has it (a Census ZCTA's, for the lookup's extent). A point of a user's confirmation is left as it is
    /// (unchanged); a record's own location under that ID is refused.
    fn write_point(
        &self,
        existing: &Existing,
        geo_id: &str,
        point_id: &str,
        point: Option<Point>,
        precision: Precision,
        land_area: Option<u64>,
    ) -> Result<Result<Change, String>, LibError> {
        let Some(point) = point else {
            return Ok(Ok(Change::Unchanged));
        };
        let assoc = existing.assocs.get(point_id);
        if assoc.is_some_and(|row| text_of(row, "precisionEnumId") == USER_CONFIRMED) {
            return Ok(Ok(Change::Unchanged));
        }
        let change = match self.write_bare_point(existing, point_id, point)? {
            Ok(change) => change,
            Err(message) => return Ok(Err(message)),
        };
        let association = write(
            self.facade,
            POINT_ASSOC,
            assoc.filter(|row| text_of(row, "geoId") == geo_id),
            &Fields {
                pk: &[
                    ("geoId", Value::string(geo_id)),
                    ("geoPointId", Value::string(point_id)),
                ],
                compared: &[
                    ("pointRoleEnumId", Value::string("GPR_REPRESENTATIVE")),
                    ("precisionEnumId", Value::string(precision.enum_id())),
                    ("dataSetId", Value::string(&self.set.data_set_id)),
                    ("priority", Value::I64(self.set.priority)),
                    (
                        "landArea",
                        land_area
                            .and_then(|area| i64::try_from(area).ok())
                            .map_or(Value::Null, Value::I64),
                    ),
                    ("thruDate", Value::Null),
                ],
                on_create: &[("fromDate", self.now.clone())],
                on_write: &[("edition", Value::string(&self.edition))],
            },
        )?;
        Ok(Ok(change.and(association)))
    }

    /// A GeoPoint of this source, with no association (a place name's own point, or a code's before its association).
    fn write_bare_point(
        &self,
        existing: &Existing,
        point_id: &str,
        point: Point,
    ) -> Result<Result<Change, String>, LibError> {
        let found = existing.points.get(point_id);
        if found.is_some_and(|row| text_of(row, "geoPointTypeEnumId") == RECORD_LOCATION) {
            return Ok(Err(format!(
                "point {point_id} is a record's own location, left as it is"
            )));
        }
        Ok(Ok(write(
            self.facade,
            GEO_POINT,
            found,
            &Fields {
                pk: &[("geoPointId", Value::string(point_id))],
                compared: &[
                    ("geoPointTypeEnumId", Value::string("GPT_GEO_REFERENCE")),
                    (
                        "dataSourceId",
                        self.set.data_source_id.clone().map_or(Value::Null, Value::String),
                    ),
                    ("latitude", Value::F64(point.latitude)),
                    ("longitude", Value::F64(point.longitude)),
                ],
                on_create: &[],
                on_write: &[],
            },
        )?))
    }

    fn load_code(&mut self, group: &CodeGroup, existing: &Existing) -> Result<Result<Change, RowError>, LibError> {
        let line = group.records.first().map_or(0, |record| record.line);
        let geo_id = group.geo_id.as_str();
        let geo = existing.geos.get(geo_id);
        if let Some(row) = geo {
            let kind = text_of(row, "geoTypeEnumId");
            if kind != "GEOT_POSTAL_CODE" {
                return Ok(Err(row_error(
                    line,
                    "code",
                    format!("Geo {geo_id} is there as {kind}, not a postal code: another record's, left as it is"),
                )));
            }
        }
        let key = (
            group.country_geo_id.clone(),
            group.code.normalized.clone(),
            group.code.granularity.enum_id().to_string(),
        );
        if let Some(other) = existing.code_keys.get(&key).filter(|other| other.as_str() != geo_id) {
            return Ok(Err(row_error(
                line,
                "code",
                format!("the code is Geo {other} already, made by hand: left as it is"),
            )));
        }
        let owns = match (geo, existing.codes.get(geo_id)) {
            (None, _) => true,
            (Some(_), Some(code)) => text_of(code, "sourceKey") == self.set.source_key,
            (Some(_), None) => {
                return Ok(Err(row_error(
                    line,
                    "code",
                    format!("Geo {geo_id} has no GeoPostalCode row: made by hand, left as it is"),
                )))
            }
        };
        let mut change = Change::Unchanged;
        if owns {
            change = write(
                self.facade,
                GEO,
                geo,
                &Fields {
                    pk: &[("geoId", Value::string(geo_id))],
                    compared: &[
                        ("geoTypeEnumId", Value::string("GEOT_POSTAL_CODE")),
                        ("geoName", Value::string(&group.code.display)),
                    ],
                    on_create: &[],
                    on_write: &[],
                },
            )?;
            change = change.and(write(
                self.facade,
                POSTAL_CODE,
                existing.codes.get(geo_id),
                &Fields {
                    pk: &[("geoId", Value::string(geo_id))],
                    compared: &[
                        ("countryGeoId", Value::string(&group.country_geo_id)),
                        ("normalizedCode", Value::string(&group.code.normalized)),
                        ("displayCode", Value::string(&group.code.display)),
                        ("granularityEnumId", Value::string(group.code.granularity.enum_id())),
                        ("sourceKey", Value::string(&self.set.source_key)),
                        ("thruDate", Value::Null),
                    ],
                    on_create: &[],
                    on_write: &[],
                },
            )?);
        } else if let Some(code) = existing.codes.get(geo_id) {
            // another source's code, retired by its owner but in this edition: revived, its ownership kept (a code
            // made by hand, with no sourceKey, is left as it is)
            if !text_of(code, "sourceKey").is_empty() && !text_of(code, "thruDate").is_empty() {
                let mut code = code.clone();
                code.set("thruDate", Value::Null);
                code.update(self.facade)?;
                change = Change::Updated;
            }
        }
        let Some(representative) = group.records.get(group.representative) else {
            return Ok(Ok(change));
        };
        match self.write_point(
            existing,
            geo_id,
            &group.point_id,
            representative.point,
            representative.precision,
            representative.land_area,
        )? {
            Ok(point) => change = change.and(point),
            Err(message) => return Ok(Err(row_error(line, "", message))),
        }
        for (index, record) in group.records.iter().enumerate() {
            let Some(place) = &record.place_name else {
                continue;
            };
            let sequence = u32::try_from(index + 1).unwrap_or(u32::MAX);
            let point_id = if index == group.representative || record.point == representative.point {
                representative.point.map(|_| group.point_id.clone())
            } else if let Some(point) = record.point {
                let own = ids::place_point_id(geo_id, &self.set.source_key, sequence).map_err(LibError::new)?;
                match self.write_bare_point(existing, &own, point)? {
                    Ok(point) => change = change.and(point),
                    Err(message) => return Ok(Err(row_error(record.line, "", message))),
                }
                Some(own)
            } else {
                None
            };
            change = change.and(write(
                self.facade,
                POSTAL_PLACE,
                existing.places.get(&(geo_id.to_string(), place.clone())),
                &Fields {
                    pk: &[
                        ("geoId", Value::string(geo_id)),
                        ("sourceKey", Value::string(&self.set.source_key)),
                        ("placeName", Value::string(place)),
                    ],
                    compared: &[
                        ("sequenceNum", Value::I64(i64::from(sequence))),
                        (
                            "adminName1",
                            record
                                .admin_name1
                                .clone()
                                .or_else(|| record.admin_code1.clone())
                                .map_or(Value::Null, Value::String),
                        ),
                        (
                            "adminName2",
                            record
                                .admin_name2
                                .clone()
                                .or_else(|| record.admin_code2.clone())
                                .map_or(Value::Null, Value::String),
                        ),
                        (
                            "accuracy",
                            record.accuracy.map_or(Value::Null, |a| Value::I64(i64::from(a))),
                        ),
                        ("geoPointId", point_id.map_or(Value::Null, Value::String)),
                        ("thruDate", Value::Null),
                    ],
                    on_create: &[],
                    on_write: &[],
                },
            )?);
        }
        Ok(Ok(change))
    }

    fn load_country(
        &mut self,
        record: &CountryRecord,
        existing: &Existing,
    ) -> Result<Result<Change, RowError>, LibError> {
        if self.country_of_alpha2(&record.iso2)?.is_some() {
            // another record's (the framework's country data): left as it is
            return Ok(Ok(Change::Unchanged));
        }
        if existing.geos.contains_key(&record.iso3) {
            return Ok(Err(row_error(
                record.line,
                "ISO3",
                format!("Geo {} is there and is not this country", record.iso3),
            )));
        }
        write(
            self.facade,
            GEO,
            None,
            &Fields {
                pk: &[("geoId", Value::string(&record.iso3))],
                compared: &[
                    ("geoTypeEnumId", Value::string("GEOT_COUNTRY")),
                    ("geoName", Value::string(&record.name)),
                    ("geoCodeAlpha2", Value::string(&record.iso2)),
                    ("geoCodeAlpha3", Value::string(&record.iso3)),
                    ("geoCodeNumeric", Value::string(&record.numeric)),
                ],
                on_create: &[],
                on_write: &[],
            },
        )?;
        self.countries.remove(&record.iso2);
        Ok(Ok(Change::Created))
    }

    fn load_admin1(&mut self, record: &Admin1Record) -> Result<Result<Change, RowError>, LibError> {
        let Some(country) = self.country_of_alpha2(&record.country)? else {
            return Ok(Err(row_error(
                record.line,
                "code",
                format!("there is no country Geo for {}", record.country),
            )));
        };
        let mut names = vec![record.name.as_str()];
        if let Some(ascii) = &record.ascii_name {
            names.push(ascii);
        }
        let before = self.children_of(&country.geo_id)?.len();
        let Some(found) = self.admin1(
            &country.geo_id,
            &country.alpha2,
            &record.code,
            &names,
            Some(&record.name),
        )?
        else {
            return Ok(Err(row_error(
                record.line,
                "code",
                "the first-level division could not be made".to_string(),
            )));
        };
        if self.children_of(&country.geo_id)?.len() > before {
            return Ok(Ok(Change::Created));
        }
        self.rename_computed(&country.geo_id, &found, &record.name)
    }

    fn load_admin2(&mut self, record: &Admin2Record) -> Result<Result<Change, RowError>, LibError> {
        let Some(country) = self.country_of_alpha2(&record.country)? else {
            return Ok(Err(row_error(
                record.line,
                "code",
                format!("there is no country Geo for {}", record.country),
            )));
        };
        let Some(parent) = self.admin1(&country.geo_id, &country.alpha2, &record.admin1, &[], None)? else {
            return Ok(Err(row_error(
                record.line,
                "code",
                format!(
                    "first-level division {} of {} is not there: import the first-level divisions first",
                    record.admin1, country.geo_id
                ),
            )));
        };
        let mut names = vec![record.name.as_str()];
        if let Some(ascii) = &record.ascii_name {
            names.push(ascii);
        }
        let made = ids::admin2_geo_id(&country.geo_id, &record.admin1, &record.code)
            .map_err(|message| row_error(record.line, "code", message));
        let made = match made {
            Ok(made) => made,
            Err(error) => return Ok(Err(error)),
        };
        let found = self
            .children_of(&parent)?
            .iter()
            .find(|child| {
                child.geo_id == made
                    || (!child.numeric.is_empty() && child.numeric == record.code)
                    || names.iter().any(|name| geo::admin1::same_name(&child.name, name))
            })
            .map(|child| child.geo_id.clone());
        if let Some(found) = found {
            return self.rename_computed(&parent, &found, &record.name);
        }
        let geo = uncached(self.facade, GEO)?.eq("geoId", Value::string(&made)).one()?;
        if geo.is_some() {
            return Ok(Err(row_error(
                record.line,
                "code",
                format!("Geo {made} is there but not under {parent}"),
            )));
        }
        let mut row = self.facade.make_value(GEO)?;
        row.set("geoId", Value::string(&made));
        row.set("geoTypeEnumId", Value::string("GEOT_COUNTY"));
        row.set("geoName", Value::string(&record.name));
        row.create(self.facade)?;
        self.create_region(&parent, &made)?;
        self.children.remove(&parent);
        Ok(Ok(Change::Created))
    }

    /// Rename `geo_id`, a child of `parent`, to `name` when its ID is of a form the importer computes; another
    /// record's Geo is linked to, never renamed.
    fn rename_computed(
        &mut self,
        parent: &str,
        geo_id: &str,
        name: &str,
    ) -> Result<Result<Change, RowError>, LibError> {
        if !ids::is_computed(geo_id) {
            return Ok(Ok(Change::Unchanged));
        }
        let Some(row) = uncached(self.facade, GEO)?.eq("geoId", Value::string(geo_id)).one()? else {
            return Ok(Ok(Change::Unchanged));
        };
        let change = write(
            self.facade,
            GEO,
            Some(&row),
            &Fields {
                pk: &[("geoId", Value::string(geo_id))],
                compared: &[("geoName", Value::string(name))],
                on_create: &[],
                on_write: &[],
            },
        )?;
        if change != Change::Unchanged {
            self.children.remove(parent);
        }
        Ok(Ok(change))
    }

    /// The country Geo of ISO alpha-2 `code`.
    fn country_of_alpha2(&mut self, code: &str) -> Result<Option<Country>, LibError> {
        if let Some(found) = self.countries.get(code) {
            return Ok(found.clone());
        }
        let found = match self.country {
            Some(country) if country.alpha2 == code => Some(country.clone()),
            _ => find_country(self.facade, code)?,
        };
        self.countries.insert(code.to_string(), found.clone());
        Ok(found)
    }

    fn children_of(&mut self, parent: &str) -> Result<&Vec<Child>, LibError> {
        if !self.children.contains_key(parent) {
            let to_ids: Vec<String> = uncached(self.facade, GEO_ASSOC)?
                .eq("geoId", Value::string(parent))
                .eq("geoAssocTypeEnumId", Value::string(REGIONS))
                .list()?
                .iter()
                .map(|row| text_of(row, "toGeoId"))
                .collect();
            let children = rows_in(self.facade, GEO, "geoId", &to_ids, &[])?
                .iter()
                .map(|row| Child {
                    geo_id: text_of(row, "geoId"),
                    alpha2: text_of(row, "geoCodeAlpha2"),
                    numeric: text_of(row, "geoCodeNumeric"),
                    name: text_of(row, "geoName"),
                })
                .collect();
            self.children.insert(parent.to_string(), children);
        }
        Ok(self.children.entry(parent.to_string()).or_default())
    }

    /// The first-level division of country `country_geo_id` (ISO alpha-2 `alpha2`) for the source's `code`, found by
    /// lookup among the country's `GAT_REGIONS` children (plans/archive/Maps.md §6.3): by its ISO 3166-2 code (the source's own
    /// for the US, Switzerland, Belgium and Montenegro, else through the crosswalk of `moqui_lib::geo::admin1`) in
    /// `geoCodeAlpha2`, `geoCodeNumeric` or the ID as Mantle writes one (`CAN_AB`, `JPN_01`, `VNM_VN-SG`), by the ID the
    /// importer would have made, then by `names`. When nothing matches and `create_name` is given,
    /// `{country}_A1_{code}` is made with that name and its ISO code where one is known (`geoCodeNumeric` for digits,
    /// else `geoCodeAlpha2`; never a FIPS code) and linked to the country.
    fn admin1(
        &mut self,
        country_geo_id: &str,
        alpha2: &str,
        code: &str,
        names: &[&str],
        create_name: Option<&str>,
    ) -> Result<Option<String>, LibError> {
        let iso = geo::admin1::iso_code(alpha2, code);
        let Ok(made) = ids::admin1_geo_id(country_geo_id, code) else {
            return Ok(None);
        };
        let children = self.children_of(country_geo_id)?;
        let by_iso = |child: &&Child| {
            iso.as_deref().is_some_and(|iso| {
                let codes = geo::admin1::DivisionCodes {
                    geo_id: &child.geo_id,
                    alpha2: &child.alpha2,
                    numeric: &child.numeric,
                };
                geo::admin1::matches_iso(codes, country_geo_id, alpha2, iso)
            })
        };
        // a division the importer made before its ISO code was known gets it now (it was made with no code)
        let found = children
            .iter()
            .find(by_iso)
            .map(|child| (child.geo_id.clone(), false))
            .or_else(|| {
                children.iter().find(|child| child.geo_id == made).map(|child| {
                    (
                        child.geo_id.clone(),
                        child.alpha2.is_empty() && child.numeric.is_empty(),
                    )
                })
            })
            .or_else(|| {
                children
                    .iter()
                    .find(|child| names.iter().any(|name| geo::admin1::same_name(&child.name, name)))
                    .map(|child| (child.geo_id.clone(), false))
            });
        if let Some((geo_id, backfill)) = found {
            if let (true, Some(iso)) = (backfill, &iso) {
                if let Some(mut row) = uncached(self.facade, GEO)?.eq("geoId", Value::string(&geo_id)).one()? {
                    row.set(geo::admin1::iso_field(iso), Value::string(iso));
                    row.update(self.facade)?;
                    self.children.remove(country_geo_id);
                }
            }
            return Ok(Some(geo_id));
        }
        let Some(name) = create_name else {
            return Ok(None);
        };
        if uncached(self.facade, GEO)?
            .eq("geoId", Value::string(&made))
            .one()?
            .is_none()
        {
            let mut row = self.facade.make_value(GEO)?;
            row.set("geoId", Value::string(&made));
            row.set("geoTypeEnumId", Value::string("GEOT_STATE"));
            row.set("geoName", Value::string(name));
            if let Some(iso) = &iso {
                row.set(geo::admin1::iso_field(iso), Value::string(iso));
            }
            row.create(self.facade)?;
        }
        self.create_region(country_geo_id, &made)?;
        self.children.remove(country_geo_id);
        Ok(Some(made))
    }

    /// Link `child` under `parent` by `GAT_REGIONS`, when not already.
    fn link(&mut self, parent: &str, child: &str, existing: &Existing) -> Result<Change, LibError> {
        if existing.regions.contains(&(parent.to_string(), child.to_string()))
            || self.children_of(parent)?.iter().any(|known| known.geo_id == child)
        {
            return Ok(Change::Unchanged);
        }
        self.create_region(parent, child)?;
        if let Some(children) = self.children.get_mut(parent) {
            children.push(Child {
                geo_id: child.to_string(),
                alpha2: String::new(),
                numeric: String::new(),
                name: String::new(),
            });
        }
        Ok(Change::Updated)
    }

    fn create_region(&self, parent: &str, child: &str) -> Result<(), LibError> {
        let mut row = self.facade.make_value(GEO_ASSOC)?;
        row.set("geoId", Value::string(parent));
        row.set("toGeoId", Value::string(child));
        row.set("geoAssocTypeEnumId", Value::string(REGIONS));
        row.create_if_missing(self.facade)?;
        Ok(())
    }

    /// The Geo ID prefixes of the run's scope: its country's, or the countries the file has; none for a global set
    /// (every Geo of the source).
    fn scope(&self, prepared: &Prepared) -> Vec<String> {
        match self.country {
            Some(country) => vec![format!("{}_", country.geo_id)],
            None => prepared.countries.iter().map(|country| format!("{country}_")).collect(),
        }
    }

    /// After a whole load: end-date what this source key owns in the run's scope that the edition does not have, a page
    /// of about [`RETIRE_PAGE`] Geo IDs at a time, each in a transaction of its own, so the rows read at once stay bounded
    /// however large the edition is. Returns the Geos retired (whose code, points or place names were end-dated).
    ///
    /// # Errors
    ///
    /// A database error: the pages before it stay retired, and an import of the edition run again retires the rest.
    pub fn retire(&self, prepared: &Prepared) -> Result<u64, LibError> {
        if matches!(
            self.set.format,
            Format::CensusZctaCounty | Format::GeoNamesCountries | Format::GeoNamesAdmin1 | Format::GeoNamesAdmin2
        ) {
            return Ok(0);
        }
        let scope = self.scope(prepared);
        let in_scope = |geo_id: &str| scope.is_empty() || scope.iter().any(|prefix| geo_id.starts_with(prefix));
        // each query narrowed to the scope's Geo IDs (LIKE's _ matches any character: in_scope checks exactly)
        let scoped = |find: moqui_core::entity::EntityFind| {
            if scope.is_empty() {
                find
            } else {
                find.condition(Condition::or(
                    scope
                        .iter()
                        .map(|prefix| Condition::Like("geoId".into(), Value::string(format!("{prefix}%"))))
                        .collect(),
                ))
            }
        };
        let countries: Vec<String> = match self.country {
            Some(country) => vec![country.geo_id.clone()],
            None => prepared.countries.iter().cloned().collect(),
        };
        let facade = self.facade;
        let mut retired: HashSet<String> = HashSet::new();
        if matches!(
            self.set.format,
            Format::CensusZcta | Format::GeoNamesPostal | Format::OperatorCsv
        ) && !countries.is_empty()
        {
            let codes = || {
                Ok(uncached(facade, POSTAL_CODE)?
                    .condition(Condition::In(
                        "countryGeoId".into(),
                        countries.iter().map(Value::string).collect(),
                    ))
                    .eq("sourceKey", Value::string(&self.set.source_key))
                    .condition(Condition::is_null("thruDate")))
            };
            self.in_pages(&codes, &mut |codes| {
                let gone: Vec<EntityValue> = codes
                    .into_iter()
                    .filter(|code| {
                        let geo_id = text_of(code, "geoId");
                        !prepared.seen.contains(&geo_id) && in_scope(&geo_id)
                    })
                    .collect();
                // a code another source still has a point for stays in date
                let gone_ids: Vec<String> = gone.iter().map(|code| text_of(code, "geoId")).collect();
                let held: HashSet<String> = rows_in(facade, POINT_ASSOC, "geoId", &gone_ids, &[])?
                    .iter()
                    .filter(|row| text_of(row, "thruDate").is_empty())
                    .filter(|row| !self.set.owned_set_ids.contains(&text_of(row, "dataSetId")))
                    .map(|row| text_of(row, "geoId"))
                    .collect();
                for code in gone {
                    let geo_id = text_of(&code, "geoId");
                    if !held.contains(&geo_id) {
                        let mut code = code;
                        code.set("thruDate", self.now.clone());
                        code.update(facade)?;
                    }
                    retired.insert(geo_id);
                }
                Ok(())
            })?;
            let places = || {
                Ok(scoped(
                    uncached(facade, POSTAL_PLACE)?
                        .eq("sourceKey", Value::string(&self.set.source_key))
                        .condition(Condition::is_null("thruDate")),
                ))
            };
            self.in_pages(&places, &mut |places| {
                for place in places {
                    let geo_id = text_of(&place, "geoId");
                    let key = (geo_id.clone(), text_of(&place, "placeName"));
                    if prepared.seen_places.contains(&key) || !in_scope(&geo_id) {
                        continue;
                    }
                    let mut place = place;
                    place.set("thruDate", self.now.clone());
                    place.update(facade)?;
                    if !prepared.seen.contains(&geo_id) {
                        retired.insert(geo_id);
                    }
                }
                Ok(())
            })?;
        }
        for chunk in self.set.owned_set_ids.chunks(IN_CHUNK) {
            let assocs = || {
                Ok(scoped(
                    uncached(facade, POINT_ASSOC)?
                        .condition(Condition::In(
                            "dataSetId".into(),
                            chunk.iter().map(Value::string).collect(),
                        ))
                        .condition(Condition::is_null("thruDate")),
                ))
            };
            self.in_pages(&assocs, &mut |assocs| {
                for assoc in assocs {
                    let geo_id = text_of(&assoc, "geoId");
                    if prepared.seen.contains(&geo_id)
                        || !in_scope(&geo_id)
                        || text_of(&assoc, "precisionEnumId") == USER_CONFIRMED
                    {
                        continue;
                    }
                    let mut assoc = assoc;
                    assoc.set("thruDate", self.now.clone());
                    assoc.update(facade)?;
                    retired.insert(geo_id);
                }
                Ok(())
            })?;
        }
        Ok(retired.len() as u64)
    }

    /// [`Self::retire`]'s pages of `make`'s rows in Geo ID order: about [`RETIRE_PAGE`] Geo IDs after the last page's,
    /// every row of the page's last Geo ID included, handed to `page` in a transaction of its own. The pages go by Geo ID,
    /// not by what is still in date, so a row `page` leaves in date is not read again.
    fn in_pages(
        &self,
        make: &dyn Fn() -> Result<moqui_core::entity::EntityFind, LibError>,
        page: &mut dyn FnMut(Vec<EntityValue>) -> Result<(), LibError>,
    ) -> Result<(), LibError> {
        let tx = self.facade.transactions_for(GEO)?;
        let after_of = |find: moqui_core::entity::EntityFind, after: &Option<String>| match after {
            Some(after) => find.condition(Condition::Greater("geoId".into(), Value::string(after))),
            None => find,
        };
        let mut after: Option<String> = None;
        loop {
            let ids = after_of(make()?, &after)
                .select_field("geoId")
                .order_by("geoId", false)
                .limit(RETIRE_PAGE as i64)
                .list()?
                .into_values();
            let Some(through) = ids.last().map(|row| text_of(row, "geoId")) else {
                break;
            };
            tx.run(TransactionAttribute::ForceNew, None, || {
                let rows = after_of(make()?, &after)
                    .condition(Condition::LessEqual("geoId".into(), Value::string(&through)))
                    .list()?
                    .into_values();
                page(rows)
            })?;
            if ids.len() < RETIRE_PAGE {
                break;
            }
            after = Some(through);
        }
        Ok(())
    }
}
