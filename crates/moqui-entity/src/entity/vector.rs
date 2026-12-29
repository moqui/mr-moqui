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

//! Embeddings: the model port ([`Embedder`]), the profiles a `type="vector"` field is stored by
//! ([`EmbeddingProfile`]), and the small helpers both the search facade and the entity facade use (the pgvector
//! literal, the stamp stored beside a vector). docs/data/Vector-Search.md is the guide.
//!
//! The port is here, below moqui-core, because two facades use it: the search facade embeds the text of search
//! documents (`moqui_core::search::semantic`, which re-exports this module's names at their old paths), and the entity
//! facade embeds the source fields of a vector field and the text of a `nearest` find. No model is in this crate:
//! [`HashEmbedder`] is a deterministic stand-in for tests and development, and the LLM embedder
//! (`moqui_llm::embed::LlmEmbedder`) is installed by a host with the `llm` feature.

use std::sync::Arc;

use moqui_lib::error::Error;
use moqui_lib::node::MNode;

/// Characters of text an embedding is made from when nothing says otherwise.
pub const DEFAULT_MAX_CHARS: usize = 2000;

/// The pgvector types a vector is stored as, and the most dimensions an HNSW index of each takes.
pub const REPRESENTATIONS: [(&str, usize); 2] = [("halfvec", 4000), ("vector", 2000)];

/// Text in, one vector per text out, all of [`Self::dimensions`].
pub trait Embedder: Send + Sync {
    /// The model's name, stored with each vector so vectors of another model are not compared.
    fn model(&self) -> &str;
    fn dimensions(&self) -> usize;
    /// The vectors of texts of the caller's: the words of a search, texts to rank. For an agent's run that keeps to
    /// local models they go to no other.
    ///
    /// # Errors
    ///
    /// Returns an error when the model cannot run.
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error>;

    /// [`Self::embed`] for the site's own index alone (the search facade's `embed_pending`, the fill of a vector
    /// field): it goes where the site keeps its index, whoever saved the record, with no caller's rule asked. Never for
    /// a text of the caller's.
    ///
    /// # Errors
    ///
    /// Returns an error when the model cannot run.
    fn embed_for_site_index(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.embed(texts)
    }

    /// [`Self::embed`] for texts a person waits on (a query): with a short limit where the model is remote.
    ///
    /// # Errors
    ///
    /// Returns an error when the model cannot run.
    fn embed_quick(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.embed(texts)
    }

    /// [`Self::embed_quick`] for the words of a search, where the model embeds a query another way than a document
    /// (Qwen3-Embedding puts an instruction before a query and nothing before a document). The default is
    /// [`Self::embed_quick`]: a model with one way, or one whose query text the caller already prefixed.
    ///
    /// # Errors
    ///
    /// Returns an error when the model cannot run.
    fn embed_query(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.embed_quick(texts)
    }

    /// Whether a batch that failed with `error` is worth sending again a text at a time, to find the texts the model
    /// fails on: not when the model's server is not answering.
    fn retries_each(&self, _error: &Error) -> bool {
        true
    }

    /// What the vectors are comparable by: [`Self::model`] plus whatever else of the embedder changes its vectors (a
    /// shortened length). It is the start of the stamp stored beside each vector ([`stamp`]). The default is the
    /// model's name.
    fn signature(&self) -> String {
        self.model().to_string()
    }

    /// Whether the texts stay on this machine or the site's own model server (the built-in engine, an endpoint the
    /// site marks local). The texts of a vector field go to an embedder that is not local only when the field's
    /// profile allows it (`allow-remote="true"`). The default is `false`: an embedder says so when it is.
    fn is_local(&self) -> bool {
        false
    }
}

/// An installed embedder, shared.
pub type SharedEmbedder = Arc<dyn Embedder>;

/// Feature hashing of lower-cased words into `dimensions` buckets, normalized. Documents that share
/// words are near each other. For tests and development only.
pub struct HashEmbedder {
    dimensions: usize,
}

impl HashEmbedder {
    pub fn new(dimensions: usize) -> Self {
        Self {
            dimensions: dimensions.max(1),
        }
    }
}

impl Embedder for HashEmbedder {
    fn model(&self) -> &str {
        "moqui-hash"
    }

    fn dimensions(&self) -> usize {
        self.dimensions
    }

    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        Ok(texts
            .iter()
            .map(|text| {
                let mut vector = vec![0.0_f32; self.dimensions];
                for word in text
                    .split(|ch: char| !ch.is_alphanumeric())
                    .filter(|word| !word.is_empty())
                {
                    let hash = moqui_lib::codec::fnv1a(word.to_lowercase().as_bytes());
                    let slot = usize::try_from(hash % self.dimensions as u64).unwrap_or(0);
                    vector[slot] += 1.0;
                }
                normalize(&mut vector);
                vector
            })
            .collect())
    }

    fn is_local(&self) -> bool {
        true
    }
}

/// An embedder whose vectors are cut to their first `dimensions` values and made unit length again: the shorter
/// vectors a Matryoshka-trained model (Qwen3-Embedding, EmbeddingGemma, OpenAI text-embedding-3) is trained to keep
/// useful. Of a model not trained so the cut vectors are poor, which is why nothing shortens unless a profile says
/// `shorten="true"`. Its [`Embedder::model`] and [`Embedder::signature`] end with `@<dimensions>`, so vectors of
/// another length are never compared with its own.
pub struct Shortened {
    inner: SharedEmbedder,
    dimensions: usize,
    name: String,
}

impl Shortened {
    pub fn new(inner: SharedEmbedder, dimensions: usize) -> Self {
        let dimensions = dimensions.max(1);
        let name = format!("{}@{dimensions}", inner.model());
        Self {
            inner,
            dimensions,
            name,
        }
    }

    fn cut(&self, vectors: Vec<Vec<f32>>) -> Result<Vec<Vec<f32>>, Error> {
        vectors
            .into_iter()
            .map(|vector| shorten(vector, self.dimensions))
            .collect()
    }
}

impl Embedder for Shortened {
    fn model(&self) -> &str {
        &self.name
    }

    fn dimensions(&self) -> usize {
        self.dimensions
    }

    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.cut(self.inner.embed(texts)?)
    }

    fn embed_for_site_index(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.cut(self.inner.embed_for_site_index(texts)?)
    }

    fn embed_quick(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.cut(self.inner.embed_quick(texts)?)
    }

    fn embed_query(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, Error> {
        self.cut(self.inner.embed_query(texts)?)
    }

    fn retries_each(&self, error: &Error) -> bool {
        self.inner.retries_each(error)
    }

    fn signature(&self) -> String {
        format!("{}@{}", self.inner.signature(), self.dimensions)
    }

    fn is_local(&self) -> bool {
        self.inner.is_local()
    }
}

/// Scale `vector` to unit length. A vector of zeros stays as it is.
pub fn normalize(vector: &mut [f32]) {
    let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm > 0.0 && norm.is_finite() {
        for value in vector.iter_mut() {
            *value /= norm;
        }
    }
}

/// The first `dimensions` values of `vector` at unit length; `vector` itself when it is that long already.
///
/// # Errors
///
/// Returns an error when the vector is shorter than `dimensions`: a vector is never padded.
pub fn shorten(mut vector: Vec<f32>, dimensions: usize) -> Result<Vec<f32>, Error> {
    match vector.len().cmp(&dimensions) {
        std::cmp::Ordering::Equal => Ok(vector),
        std::cmp::Ordering::Greater => {
            vector.truncate(dimensions);
            normalize(&mut vector);
            Ok(vector)
        }
        std::cmp::Ordering::Less => Err(Error::new(format!(
            "the model made a vector of {} values, fewer than the {dimensions} to store",
            vector.len()
        ))),
    }
}

/// A vector as pgvector reads it: `[0.1,0.2]`.
pub fn vector_literal(vector: &[f32]) -> String {
    let mut out = String::with_capacity(vector.len() * 10 + 2);
    out.push('[');
    for (index, value) in vector.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&value.to_string());
    }
    out.push(']');
    out
}

/// The vector of pgvector's text form (`[0.1,0.2]`), with or without the brackets.
///
/// # Errors
///
/// Returns an error when a value is not a finite number, or there is none.
pub fn parse_vector(text: &str) -> Result<Vec<f32>, Error> {
    let inner = text.trim();
    let inner = inner.strip_prefix('[').unwrap_or(inner);
    let inner = inner.strip_suffix(']').unwrap_or(inner);
    let mut out = Vec::new();
    for part in inner.split(',') {
        let part = part.trim();
        let value: f32 = part
            .parse()
            .map_err(|_| Error::new(format!("{part:?} in a vector is not a number")))?;
        if !value.is_finite() {
            return Err(Error::new("a vector holds a value that is not finite"));
        }
        out.push(value);
    }
    if out.is_empty() {
        return Err(Error::new("a vector has no values"));
    }
    Ok(out)
}

/// The stamp stored beside a vector: what made it, so a vector made another way is found and made again, and is
/// never compared with a query made this way. It is the embedder's [`Embedder::signature`], and, when the text was
/// made another way than the defaults (a `document_prefix`, a `max_chars` other than [`DEFAULT_MAX_CHARS`]), `#` and
/// eight hex digits of those. With the defaults it is the signature alone, which is what was stored before stamps:
/// vectors stored under a model's bare name stay current.
pub fn stamp(signature: &str, document_prefix: &str, max_chars: usize) -> String {
    if document_prefix.is_empty() && max_chars == DEFAULT_MAX_CHARS {
        return signature.to_string();
    }
    let mut hash = moqui_lib::codec::fnv1a(document_prefix.as_bytes());
    hash = moqui_lib::codec::fnv1a_extend(hash, &[1]);
    hash = moqui_lib::codec::fnv1a_extend(hash, max_chars.to_string().as_bytes());
    format!("{signature}#{:08x}", hash & 0xffff_ffff)
}

/// `major.minor.patch` of a pgvector `extversion` (`0.8.1`, `1.0.0`); a part that is missing or not a number is 0.
pub fn pgvector_version(text: &str) -> (u32, u32, u32) {
    let mut parts = text.trim().split('.').map(|part| {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<u32>().unwrap_or(0)
    });
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

/// How the vectors of `type="vector"` fields are made and stored: an `embedding-profile` of `entity-facade`. A field
/// names one with `embed-profile` (`default` when it names none), so the entity says only that the field is a vector
/// and the conf says which model and how many dimensions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbeddingProfile {
    pub name: String,
    /// `llm` (the model the `llm-facade` binds to the `embed` feature), `llm:<modelId>`, or `hash`
    /// ([`HashEmbedder`], development only). `None` is the search facade's embedder.
    pub embedder: Option<String>,
    /// The length of the stored vectors.
    pub dimensions: usize,
    /// `halfvec` (16-bit, half the storage) or `vector`.
    pub representation: String,
    /// Whether the texts may go to an embedder that is not local ([`Embedder::is_local`]).
    pub allow_remote: bool,
    /// Whether a longer vector of the model is cut to [`Self::dimensions`] ([`Shortened`]); without it a model of
    /// another length is an error.
    pub shorten: bool,
    /// Characters of the source fields' text an embedding is made from: longer text is cut off.
    pub max_chars: usize,
    /// Text put before the text of a `nearest` find before it is embedded. Empty leaves the query to the embedder
    /// ([`Embedder::embed_query`]).
    pub query_prefix: String,
    /// Text put before a row's text before it is embedded.
    pub document_prefix: String,
}

impl EmbeddingProfile {
    /// The profile of a conf with none: 1024 dimensions as `halfvec`, local embedders only.
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_string(),
            embedder: None,
            dimensions: 1024,
            representation: "halfvec".to_string(),
            allow_remote: false,
            shorten: false,
            max_chars: DEFAULT_MAX_CHARS,
            query_prefix: String::new(),
            document_prefix: String::new(),
        }
    }

    /// The column type: `halfvec(1024)`.
    pub fn column_type(&self) -> String {
        format!("{}({})", self.representation, self.dimensions)
    }

    /// The operator class of the cosine HNSW index: `halfvec_cosine_ops`.
    pub fn operator_class(&self) -> String {
        format!("{}_cosine_ops", self.representation)
    }

    /// The stamp of a vector `embedder` makes by this profile ([`stamp`]).
    pub fn stamp(&self, embedder: &dyn Embedder) -> String {
        stamp(&embedder.signature(), &self.document_prefix, self.max_chars)
    }

    /// One `embedding-profile` element.
    ///
    /// # Errors
    ///
    /// Returns an error for no name, a number that is not one, a representation other than `halfvec` or `vector`,
    /// more dimensions than an index of the representation takes, or a distance other than `cosine`.
    pub fn from_node(node: &MNode) -> Result<Self, Error> {
        let text = |name: &str| {
            node.attribute(name)
                .map(|raw| raw.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let name = text("name").ok_or_else(|| Error::new("an embedding-profile has no name"))?;
        let mut profile = Self::named(&name);
        let number = |attribute: &str, value: &str| {
            value.parse::<usize>().map_err(|_| {
                Error::new(format!(
                    "embedding-profile {name}: {attribute} {value} is not a whole number"
                ))
            })
        };
        profile.embedder = text("embedder");
        if let Some(value) = text("dimensions") {
            profile.dimensions = number("dimensions", &value)?;
        }
        if let Some(value) = text("representation") {
            profile.representation = value;
        }
        if let Some(value) = text("distance") {
            if value != "cosine" {
                return Err(Error::new(format!(
                    "embedding-profile {name}: distance {value} is not supported; vectors are compared by cosine"
                )));
            }
        }
        profile.allow_remote = text("allow-remote").is_some_and(|value| value == "true");
        profile.shorten = text("shorten").is_some_and(|value| value == "true");
        if let Some(value) = text("max-chars") {
            profile.max_chars = number("max-chars", &value)?;
        }
        // kept as written: a prefix ends with the space its model expects
        profile.query_prefix = node.attribute("query-prefix").unwrap_or_default();
        profile.document_prefix = node.attribute("document-prefix").unwrap_or_default();
        profile.check()?;
        Ok(profile)
    }

    /// Whether the profile can be stored and indexed.
    ///
    /// # Errors
    ///
    /// Returns an error for a representation other than `halfvec` or `vector`, no dimensions, or more than an index
    /// of the representation takes.
    pub fn check(&self) -> Result<(), Error> {
        let Some((_, most)) = REPRESENTATIONS
            .iter()
            .find(|(representation, _)| *representation == self.representation)
        else {
            return Err(Error::new(format!(
                "embedding-profile {}: representation {} is not halfvec or vector",
                self.name, self.representation
            )));
        };
        if self.dimensions == 0 || self.dimensions > *most {
            return Err(Error::new(format!(
                "embedding-profile {}: {} dimensions is not 1 to {most}, what an index of {} takes",
                self.name, self.dimensions, self.representation
            )));
        }
        if self.max_chars == 0 {
            return Err(Error::new(format!("embedding-profile {}: max-chars is 0", self.name)));
        }
        Ok(())
    }
}

/// The `embedding-profile` elements of `entity-facade`, by name. A conf with no `default` profile has the one of
/// [`EmbeddingProfile::named`].
///
/// # Errors
///
/// Returns the error of a profile that cannot be read, or of a name given twice.
pub fn profiles_from_conf(entity_facade: Option<&MNode>) -> Result<Vec<EmbeddingProfile>, Error> {
    let mut out: Vec<EmbeddingProfile> = Vec::new();
    if let Some(node) = entity_facade {
        for child in node.children_named("embedding-profile") {
            let profile = EmbeddingProfile::from_node(&child)?;
            if out.iter().any(|other| other.name == profile.name) {
                return Err(Error::new(format!(
                    "embedding-profile {} is in the conf twice",
                    profile.name
                )));
            }
            out.push(profile);
        }
    }
    if !out.iter().any(|profile| profile.name == "default") {
        out.insert(0, EmbeddingProfile::named("default"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_embedder_is_deterministic_normalized_and_local() {
        let embedder = HashEmbedder::new(64);
        let out = embedder
            .embed(&["Water Pump".to_string(), "water pump".to_string(), String::new()])
            .unwrap();
        assert_eq!(out[0], out[1]);
        let norm: f32 = out[0].iter().map(|value| value * value).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-5);
        assert!(out[2].iter().all(|value| *value == 0.0));
        assert!(embedder.is_local());
        assert_eq!(embedder.signature(), "moqui-hash");
        // a model with one way of embedding answers a query as any text
        assert_eq!(embedder.embed_query(&["Water Pump".to_string()]).unwrap()[0], out[0]);
    }

    #[test]
    fn a_shortened_embedder_cuts_and_renormalizes_under_its_own_name() {
        let full = HashEmbedder::new(64);
        let text = vec!["red water pump for the garden".to_string()];
        let long = full.embed(&text).unwrap().remove(0);
        let short = Shortened::new(Arc::new(HashEmbedder::new(64)), 16);
        assert_eq!(short.model(), "moqui-hash@16");
        assert_eq!(short.signature(), "moqui-hash@16");
        assert_eq!(short.dimensions(), 16);
        assert!(short.is_local());
        for vector in [
            short.embed(&text).unwrap().remove(0),
            short.embed_quick(&text).unwrap().remove(0),
            short.embed_query(&text).unwrap().remove(0),
            short.embed_for_site_index(&text).unwrap().remove(0),
        ] {
            assert_eq!(vector.len(), 16);
            let mut expected = long[..16].to_vec();
            normalize(&mut expected);
            assert_eq!(vector, expected);
        }
        // the same length is kept as it is; a shorter vector is an error, never padded
        assert_eq!(shorten(vec![3.0, 4.0], 2).unwrap(), vec![3.0, 4.0]);
        assert_eq!(shorten(vec![3.0, 4.0, 12.0], 2).unwrap(), vec![0.6, 0.8]);
        assert!(shorten(vec![1.0], 2).is_err());
        assert!(Shortened::new(Arc::new(HashEmbedder::new(8)), 16).embed(&text).is_err());
    }

    #[test]
    fn vectors_go_to_text_and_back() {
        assert_eq!(vector_literal(&[0.5, -1.0, 0.0]), "[0.5,-1,0]");
        assert_eq!(parse_vector("[0.5,-1,0]").unwrap(), vec![0.5, -1.0, 0.0]);
        assert_eq!(parse_vector(" 0.25 , 2 ").unwrap(), vec![0.25, 2.0]);
        assert!(parse_vector("[]").is_err());
        assert!(parse_vector("[1,x]").is_err());
        assert!(parse_vector("[1,NaN]").is_err());
        assert!(parse_vector("[1,inf]").is_err());
    }

    #[test]
    fn the_stamp_is_the_bare_signature_with_the_defaults() {
        assert_eq!(stamp("moqui-hash", "", DEFAULT_MAX_CHARS), "moqui-hash");
        let prefixed = stamp("moqui-hash", "title: none | text: ", DEFAULT_MAX_CHARS);
        assert!(prefixed.starts_with("moqui-hash#") && prefixed.len() == "moqui-hash#".len() + 8);
        assert_ne!(prefixed, stamp("moqui-hash", "passage: ", DEFAULT_MAX_CHARS));
        assert_ne!(stamp("moqui-hash", "", 4000), "moqui-hash");
        assert_ne!(stamp("moqui-hash", "", 4000), stamp("moqui-hash", "", 8000));
        // the same settings give the same stamp
        assert_eq!(stamp("m", "p", 100), stamp("m", "p", 100));
    }

    #[test]
    fn pgvector_versions_compare() {
        assert_eq!(pgvector_version("1.0.0"), (1, 0, 0));
        assert_eq!(pgvector_version("0.8.1"), (0, 8, 1));
        assert_eq!(pgvector_version("0.7"), (0, 7, 0));
        assert_eq!(pgvector_version(""), (0, 0, 0));
        assert!(pgvector_version("0.6.2") < (0, 7, 0));
        assert!(pgvector_version("0.10.0") >= (0, 8, 0));
    }

    #[test]
    fn profiles_read_from_the_conf_with_a_default() {
        assert_eq!(
            profiles_from_conf(None).unwrap(),
            vec![EmbeddingProfile::named("default")]
        );
        let root = MNode::parse_text(
            "conf",
            r#"<entity-facade>
                <embedding-profile name="large" embedder="llm" dimensions="256" shorten="true" max-chars="4000"
                    allow-remote="true" query-prefix="query: " document-prefix="passage: "/>
                <embedding-profile name="full" representation="vector" dimensions="768"/>
            </entity-facade>"#,
        )
        .unwrap();
        let profiles = profiles_from_conf(Some(&root)).unwrap();
        assert_eq!(
            profiles.iter().map(|profile| profile.name.as_str()).collect::<Vec<_>>(),
            vec!["default", "large", "full"]
        );
        let large = &profiles[1];
        assert_eq!(large.embedder.as_deref(), Some("llm"));
        assert_eq!(large.column_type(), "halfvec(256)");
        assert_eq!(large.operator_class(), "halfvec_cosine_ops");
        assert!(large.shorten && large.allow_remote);
        assert_eq!(large.max_chars, 4000);
        assert_eq!(large.query_prefix, "query: ");
        assert_eq!(large.document_prefix, "passage: ");
        assert_eq!(profiles[2].column_type(), "vector(768)");
        assert!(!profiles[2].allow_remote && !profiles[2].shorten);
        // the stamp of a profile is its embedder's signature and its own text settings
        let hash = HashEmbedder::new(8);
        assert_eq!(profiles[0].stamp(&hash), "moqui-hash");
        assert!(large.stamp(&hash).starts_with("moqui-hash#"));

        for bad in [
            r#"<entity-facade><embedding-profile dimensions="8"/></entity-facade>"#,
            r#"<entity-facade><embedding-profile name="a" dimensions="x"/></entity-facade>"#,
            r#"<entity-facade><embedding-profile name="a" dimensions="0"/></entity-facade>"#,
            r#"<entity-facade><embedding-profile name="a" representation="bit"/></entity-facade>"#,
            r#"<entity-facade><embedding-profile name="a" representation="vector" dimensions="2001"/></entity-facade>"#,
            r#"<entity-facade><embedding-profile name="a" dimensions="4001"/></entity-facade>"#,
            r#"<entity-facade><embedding-profile name="a" distance="l2"/></entity-facade>"#,
            r#"<entity-facade><embedding-profile name="a" max-chars="0"/></entity-facade>"#,
            r#"<entity-facade><embedding-profile name="a"/><embedding-profile name="a"/></entity-facade>"#,
        ] {
            let root = MNode::parse_text("conf", bad).unwrap();
            assert!(profiles_from_conf(Some(&root)).is_err(), "{bad}");
        }
    }
}
