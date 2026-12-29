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

//! A GeoJSON FeatureCollection read a feature at a time: its other members first ([`collection`]), then each feature as a
//! JSON value of its own ([`for_each_feature`]), dropped before the next is read. So reading a large file takes the
//! memory of its largest feature and of what is kept, not a tree of the whole document.

use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::Value;

use super::OverlayError;

/// A FeatureCollection's members beside its features.
pub(super) struct Collection {
    pub(super) crs: Option<Value>,
}

/// The FeatureCollection `text` is, `None` when it is another object or does not parse: that is read whole, which says
/// what it is.
pub(super) fn collection(text: &str) -> Option<Collection> {
    #[derive(Deserialize)]
    struct Document {
        r#type: Option<Value>,
        crs: Option<Value>,
        features: Option<IgnoredAny>,
    }
    if !text.trim_start().starts_with('{') {
        return None;
    }
    let document: Document = serde_json::from_str(text).ok()?;
    let is_collection = document.r#type.as_ref().and_then(Value::as_str) == Some("FeatureCollection");
    (is_collection && document.features.is_some()).then_some(Collection { crs: document.crs })
}

pub(super) fn no_features_list() -> OverlayError {
    OverlayError::new("NOT_FORMAT", "the FeatureCollection has no features list")
}

/// `read` each feature of the FeatureCollection `text` ([`collection`] found it), in order, until it refuses the file.
pub(super) fn for_each_feature(
    text: &str,
    mut read: impl FnMut(&Value) -> Result<(), OverlayError>,
) -> Result<(), OverlayError> {
    let mut refused = None;
    let read = &mut |feature: &Value| -> bool {
        refused = read(feature).err();
        refused.is_none()
    };
    let ended = serde_json::Deserializer::from_str(text).deserialize_map(Document(read));
    match (refused, ended) {
        (Some(refusal), _) => Err(refusal),
        (None, Ok(())) => Ok(()),
        (None, Err(err)) if err.is_data() => Err(no_features_list()),
        (None, Err(err)) => Err(OverlayError::new("NOT_PARSED", format!("the file is not JSON: {err}"))),
    }
}

/// The document's object, its `features` given to the function a feature at a time.
struct Document<'f>(&'f mut dyn FnMut(&Value) -> bool);

impl<'de> Visitor<'de> for Document<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a FeatureCollection")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut members: A) -> Result<(), A::Error> {
        while let Some(name) = members.next_key::<String>()? {
            if name == "features" {
                members.next_value_seed(Features(&mut *self.0))?;
            } else {
                members.next_value::<IgnoredAny>()?;
            }
        }
        Ok(())
    }
}

/// The list of features; the function answers whether to go on.
struct Features<'f>(&'f mut dyn FnMut(&Value) -> bool);

impl<'de> DeserializeSeed<'de> for Features<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Features<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a list of features")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut features: A) -> Result<(), A::Error> {
        while let Some(feature) = features.next_element::<Value>()? {
            if !(self.0)(&feature) {
                return Err(A::Error::custom("the file is refused"));
            }
        }
        Ok(())
    }
}
