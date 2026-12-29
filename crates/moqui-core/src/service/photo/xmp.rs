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

//! What XMP says of a photo: the few properties [`NAMED`] names, by their namespace and not the prefix a program gave it, of
//! the photo's own description. What is inside another property (a history, the picture it was made from) is not the
//! photo's, and is passed over.
//!
//! XMP is XML from anyone: it is read once from its start with no document type, no entity but XML's own and those by number,
//! to a depth and a number of parts, and what was found before anything that is not well formed is what it says.

use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{Namespace, QName, ResolveResult};
use quick_xml::{NsReader, XmlVersion};

const MOST_DEPTH: usize = 32;
const MOST_EVENTS: usize = 200_000;
/// The most values of a property, and the most bytes of one, that are kept.
const MOST_VALUES: usize = 1000;
const MOST_TEXT: usize = 16 * 1024;

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// A property that is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Name {
    Title,
    Caption,
    Keywords,
    Rating,
    Taken,
    Created,
    Digitized,
    Latitude,
    Longitude,
    Altitude,
    BelowSea,
    Make,
    Model,
    Lens,
}

const NAMED: [(&str, &str, Name); 15] = [
    ("http://purl.org/dc/elements/1.1/", "title", Name::Title),
    ("http://purl.org/dc/elements/1.1/", "description", Name::Caption),
    ("http://purl.org/dc/elements/1.1/", "subject", Name::Keywords),
    ("http://ns.adobe.com/xap/1.0/", "Rating", Name::Rating),
    ("http://ns.adobe.com/xap/1.0/", "CreateDate", Name::Digitized),
    ("http://ns.adobe.com/exif/1.0/", "DateTimeOriginal", Name::Taken),
    ("http://ns.adobe.com/photoshop/1.0/", "DateCreated", Name::Created),
    ("http://ns.adobe.com/exif/1.0/", "GPSLatitude", Name::Latitude),
    ("http://ns.adobe.com/exif/1.0/", "GPSLongitude", Name::Longitude),
    ("http://ns.adobe.com/exif/1.0/", "GPSAltitude", Name::Altitude),
    ("http://ns.adobe.com/exif/1.0/", "GPSAltitudeRef", Name::BelowSea),
    ("http://ns.adobe.com/tiff/1.0/", "Make", Name::Make),
    ("http://ns.adobe.com/tiff/1.0/", "Model", Name::Model),
    ("http://ns.adobe.com/exif/1.0/aux/", "Lens", Name::Lens),
    ("http://cipa.jp/exif/1.0/", "LensModel", Name::Lens),
];

/// Where the reading is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Around the RDF.
    Around,
    Rdf,
    Description,
    /// In a property, or in the list of its values.
    Property(Name),
    List(Name),
    /// In one value of the list.
    Value(Name),
    /// In what is not read.
    Other,
}

#[derive(Debug, Default)]
pub(super) struct Xmp {
    values: Vec<(Name, String)>,
}

impl Xmp {
    /// The first value of a property: of a text in several languages the one for any.
    pub(super) fn text(&self, name: Name) -> Option<&str> {
        self.all(name).next()
    }

    pub(super) fn all(&self, name: Name) -> impl Iterator<Item = &str> {
        self.values
            .iter()
            .filter_map(move |(known, value)| (*known == name).then_some(value.as_str()))
    }

    fn keep(&mut self, name: Name, value: &str) {
        let value = value.trim();
        if !value.is_empty() && self.values.len() < MOST_VALUES {
            self.values.push((name, value.to_string()));
        }
    }
}

pub(super) fn read(packet: &[u8]) -> Xmp {
    let mut found = Xmp::default();
    if let Ok(text) = std::str::from_utf8(packet) {
        // what comes after a packet's end is padding
        let _ = read_into(text.trim_matches(['\0', '\u{feff}']), &mut found);
    }
    found
}

fn is(found: &ResolveResult<'_>, namespace: &str) -> bool {
    matches!(found, ResolveResult::Bound(Namespace(bound)) if *bound == namespace)
}

/// None when it is not well formed or passes a limit.
fn read_into(text: &str, found: &mut Xmp) -> Option<()> {
    let mut reader = NsReader::from_str(text);
    let mut places: Vec<Place> = Vec::new();
    let mut value = String::new();
    for _ in 0..MOST_EVENTS {
        let event = reader.read_event().ok()?;
        match event {
            Event::Start(tag) => {
                let place = open(&reader, &tag, places.last().copied(), found)?;
                if places.len() >= MOST_DEPTH {
                    return None;
                }
                if matches!(place, Place::Property(_) | Place::Value(_)) {
                    value.clear();
                }
                places.push(place);
            }
            Event::Empty(tag) => {
                open(&reader, &tag, places.last().copied(), found)?;
            }
            Event::End(_) => match places.pop()? {
                Place::Property(name) | Place::Value(name) => {
                    found.keep(name, &value);
                    value.clear();
                }
                _ => {}
            },
            Event::Text(text) => add(&mut value, &text, &places),
            Event::CData(text) => add(&mut value, &text, &places),
            Event::GeneralRef(name) => {
                if let Some(c) = name.resolve_char_ref().ok()? {
                    add(&mut value, c.encode_utf8(&mut [0; 4]), &places);
                } else {
                    add(&mut value, quick_xml::escape::resolve_xml_entity(&name)?, &places);
                }
            }
            Event::DocType(_) => return None,
            Event::Eof => return Some(()),
            _ => {}
        }
    }
    None
}

fn add(value: &mut String, text: &str, places: &[Place]) {
    let read = matches!(places.last(), Some(Place::Property(_) | Place::Value(_)));
    if read && value.len() + text.len() <= MOST_TEXT {
        value.push_str(text);
    }
}

/// Where a tag that opens in `parent` leads, its description's properties kept when they are attributes.
fn open(reader: &NsReader<&[u8]>, tag: &BytesStart<'_>, parent: Option<Place>, found: &mut Xmp) -> Option<Place> {
    let (namespace, local) = reader.resolver().resolve_element(tag.name());
    let local = local.as_ref();
    let rdf = is(&namespace, RDF);
    Some(match parent {
        None | Some(Place::Around) if rdf && local == "RDF" => Place::Rdf,
        None | Some(Place::Around) => Place::Around,
        Some(Place::Rdf) if rdf && local == "Description" => {
            // not checked for one that is there twice, which would take the square of their number
            for attribute in tag.attributes().with_checks(false) {
                let attribute = attribute.ok()?;
                if let Some(name) = named(reader, attribute.key) {
                    found.keep(name, &attribute.normalized_value(XmlVersion::Implicit1_0).ok()?);
                }
            }
            Place::Description
        }
        Some(Place::Description) => NAMED
            .iter()
            .find(|(known, property, _)| *property == local && is(&namespace, known))
            .map_or(Place::Other, |(_, _, name)| Place::Property(*name)),
        Some(Place::Property(name)) if rdf && matches!(local, "Alt" | "Bag" | "Seq") => Place::List(name),
        Some(Place::List(name)) if rdf && local == "li" => Place::Value(name),
        _ => Place::Other,
    })
}

fn named(reader: &NsReader<&[u8]>, key: QName<'_>) -> Option<Name> {
    let (namespace, local) = reader.resolver().resolve_attribute(key);
    NAMED
        .iter()
        .find_map(|(known, property, name)| (*property == local.as_ref() && is(&namespace, known)).then_some(*name))
}
