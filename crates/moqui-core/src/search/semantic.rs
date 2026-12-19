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

//! Semantic retrieval: embeddings of document text, stored beside each document, and searched by
//! nearest neighbor.
//!
//! The model is behind [`Embedder`]. The built-in engine or a model endpoint runs only when
//! configured: `embedder="llm"` (or `llm:<modelId>`) is the LLM embedder
//! (`moqui_llm::embed::LlmEmbedder`, in a host with the `llm` feature), which calls the `/v1/embeddings` of
//! the model the `llm-facade` binds to the `embed` feature (or names), a local embedding model in
//! LM Studio, Ollama or llama.cpp being the expected use. [`HashEmbedder`] (`embedder="hash"`) is a
//! deterministic bag-of-words hash for tests and development: it exercises storage, the worker,
//! and the search path, and it has no semantic quality. The
//! Postgres backend stores vectors with the `pgvector` extension, which the embedded Postgres has built in
//! (docs/data/Vector-Search.md) and an external Postgres needs installed; without it, or without an embedder, the
//! facade does not list [`super::Capability::Semantic`], and a hybrid search goes by words alone.
//!
//! Beside each vector the backend stores a stamp of what made it ([`SemanticSettings::stamp`]): the embedder's
//! signature and, when they are not the defaults, the document prefix and the character limit. A document whose
//! stamp is not the current one is embedded again by [`super::SearchFacade::embed_pending`], and is not compared
//! with a query meanwhile.

use moqui_lib::error::Error;
use moqui_lib::node::MNode;
use moqui_lib::object::{to_plain_string, Value};

use super::mapping::DocumentMapping;
use crate::entity::document::Document;

// The model port is the entity crate's, which embeds the vector fields of entities too; its names stay at this path.
pub use crate::entity::vector::{Embedder, HashEmbedder, SharedEmbedder, Shortened};

/// The `semantic` element of `search-facade`: off unless `enabled="true"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticConf {
    pub enabled: bool,
    pub allow_remote: bool,
    pub dimensions: usize,
    /// `halfvec` (16-bit, half the storage) or `vector`.
    pub representation: String,
    /// Characters of document text an embedding is made from.
    pub max_chars: usize,
    /// The embedder to install: `llm` is the LLM embedder of the `embed` feature and
    /// `llm:<modelId>` of that model; `hash` is [`HashEmbedder`], for development only. An
    /// application may install another with `SearchFacade::set_embedder`.
    pub embedder: Option<String>,
    /// Text put before a query before it is embedded: the instruction a model was trained with
    /// (`task: search result | query: ` for EmbeddingGemma). Empty for a model with none.
    pub query_prefix: String,
    /// Text put before a document or a ranked text before it is embedded (`title: none | text: `
    /// for EmbeddingGemma). A change is a change of the stamp, so stored documents are embedded again.
    pub document_prefix: String,
    /// Whether a longer vector of the model is cut to [`Self::dimensions`] and made unit length again
    /// ([`Shortened`]): for a model trained to keep shorter vectors useful (Qwen3-Embedding, EmbeddingGemma).
    pub shorten: bool,
}

impl Default for SemanticConf {
    fn default() -> Self {
        Self {
            enabled: false,
            allow_remote: false,
            dimensions: 1024,
            representation: "halfvec".to_string(),
            max_chars: 2000,
            embedder: None,
            query_prefix: String::new(),
            document_prefix: String::new(),
            shorten: false,
        }
    }
}

impl SemanticConf {
    /// Read `search-facade/semantic`. No element is disabled.
    ///
    /// # Errors
    ///
    /// Returns an error for a representation other than `halfvec` or `vector`, or a bad number.
    pub fn from_conf(search_facade: &MNode) -> Result<Self, Error> {
        let Some(node) = search_facade.first_named("semantic") else {
            return Ok(Self::default());
        };
        let text = |name: &str| {
            node.attribute(name)
                .map(|raw| raw.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let mut conf = Self {
            allow_remote: text("allow-remote").as_deref() == Some("true"),
            enabled: text("enabled").is_some_and(|value| value == "true"),
            ..Self::default()
        };
        if let Some(value) = text("dimensions") {
            conf.dimensions = value
                .parse()
                .map_err(|_| Error::new(format!("semantic dimensions {value} is not a whole number")))?;
        }
        if let Some(value) = text("representation") {
            if value != "halfvec" && value != "vector" {
                return Err(Error::new(format!(
                    "semantic representation {value} is not halfvec or vector"
                )));
            }
            conf.representation = value;
        }
        conf.embedder = text("embedder");
        conf.shorten = text("shorten").is_some_and(|value| value == "true");
        // Kept as written: a prefix ends with the space its model expects.
        let raw = |name: &str| node.attribute(name).unwrap_or_default();
        conf.query_prefix = raw("query-prefix");
        conf.document_prefix = raw("document-prefix");
        if let Some(value) = text("max-chars") {
            conf.max_chars = value
                .parse()
                .map_err(|_| Error::new(format!("semantic max-chars {value} is not a whole number")))?;
        }
        if conf.max_chars == 0 {
            return Err(Error::new("semantic max-chars is 0"));
        }
        Ok(conf)
    }

    /// What of the conf the facade embeds by.
    pub fn settings(&self) -> SemanticSettings {
        SemanticSettings {
            allow_remote: self.allow_remote,
            query_prefix: self.query_prefix.clone(),
            document_prefix: self.document_prefix.clone(),
            max_chars: self.max_chars,
        }
    }
}

/// How the facade makes the text it embeds: [`SemanticConf`]'s prefixes and character limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticSettings {
    pub allow_remote: bool,
    /// Text put before a query. Empty leaves the query to the embedder ([`Embedder::embed_query`]).
    pub query_prefix: String,
    /// Text put before a document or a ranked text.
    pub document_prefix: String,
    /// Characters of document text an embedding is made from.
    pub max_chars: usize,
}

impl Default for SemanticSettings {
    fn default() -> Self {
        Self {
            query_prefix: String::new(),
            document_prefix: String::new(),
            allow_remote: false,
            max_chars: crate::entity::vector::DEFAULT_MAX_CHARS,
        }
    }
}

impl SemanticSettings {
    /// The stamp stored beside a document's vector made by `embedder` with these settings, and the stamp a query
    /// is compared under ([`crate::entity::vector::stamp`]).
    pub fn stamp(&self, embedder: &dyn Embedder) -> String {
        crate::entity::vector::stamp(&embedder.signature(), &self.document_prefix, self.max_chars)
    }
}

/// A document waiting for an embedding: its id, the stored `indexed_at` the body is from (the
/// stale guard), and the body.
#[derive(Clone, Debug)]
pub struct PendingEmbedding {
    pub id: String,
    pub seen: String,
    pub body: Document,
}

/// The text an embedding is made from: the title, subtitle, code, and category roles first, then
/// the rest of the document's strings, up to `max_chars`.
pub fn embedding_text(mapping: &DocumentMapping, body: &Document, max_chars: usize) -> String {
    let mut out = String::new();
    for role in ["title", "subtitle", "code", "category"] {
        if let Some(value) = mapping.display.role(role).and_then(|name| body.get(name)) {
            if !value.is_null() {
                out.push_str(&to_plain_string(value));
                out.push_str(". ");
            }
        }
    }
    let mut rest = Vec::new();
    for value in body.values() {
        strings(value, &mut rest);
    }
    for text in rest {
        if out.len() >= max_chars {
            break;
        }
        if !out.contains(&text) {
            out.push_str(&text);
            out.push(' ');
        }
    }
    out.chars().take(max_chars).collect::<String>().trim().to_string()
}

fn strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Map(map) => {
            for item in map.values() {
                strings(item, out);
            }
        }
        Value::List(items) => {
            for item in items {
                strings(item, out);
            }
        }
        Value::String(text) if !text.trim().is_empty() => out.push(text.clone()),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conf_is_off_without_the_element() {
        let root = MNode::parse_text("search-facade", "<search-facade/>").unwrap();
        assert!(!SemanticConf::from_conf(&root).unwrap().enabled);
        let root = MNode::parse_text(
            "search-facade",
            r#"<search-facade><semantic enabled="true" dimensions="384" representation="vector"/></search-facade>"#,
        )
        .unwrap();
        let conf = SemanticConf::from_conf(&root).unwrap();
        assert!(conf.enabled);
        assert_eq!(conf.dimensions, 384);
        assert_eq!(conf.representation, "vector");
        assert_eq!(conf.query_prefix, "");
        let root = MNode::parse_text(
            "search-facade",
            r#"<search-facade><semantic query-prefix="task: search result | query: " document-prefix="title: none | text: "/></search-facade>"#,
        )
        .unwrap();
        let conf = SemanticConf::from_conf(&root).unwrap();
        assert_eq!(conf.query_prefix, "task: search result | query: ");
        assert_eq!(conf.document_prefix, "title: none | text: ");
        assert!(!conf.shorten);
    }

    #[test]
    fn the_stamp_follows_the_settings_that_change_a_document_vector() {
        let hash = HashEmbedder::new(8);
        // the defaults are the bare model name, what was stored before stamps
        assert_eq!(SemanticSettings::default().stamp(&hash), "moqui-hash");
        let root = MNode::parse_text(
            "search-facade",
            r#"<search-facade><semantic enabled="true" shorten="true" max-chars="4000" query-prefix="q: "/></search-facade>"#,
        )
        .unwrap();
        let conf = SemanticConf::from_conf(&root).unwrap();
        assert!(conf.shorten);
        let settings = conf.settings();
        assert_eq!(settings.max_chars, 4000);
        let stamp = settings.stamp(&hash);
        assert!(stamp.starts_with("moqui-hash#"), "{stamp}");
        // the query prefix changes no stored vector, so it is not in the stamp
        let mut other = settings.clone();
        other.query_prefix = "another: ".to_string();
        assert_eq!(other.stamp(&hash), stamp);
        other.document_prefix = "passage: ".to_string();
        assert_ne!(other.stamp(&hash), stamp);
        // a shortened embedder has its own stamp
        let short = Shortened::new(std::sync::Arc::new(HashEmbedder::new(8)), 4);
        assert_eq!(SemanticSettings::default().stamp(&short), "moqui-hash@4");
        let root = MNode::parse_text(
            "search-facade",
            r#"<search-facade><semantic max-chars="0"/></search-facade>"#,
        )
        .unwrap();
        assert!(SemanticConf::from_conf(&root).is_err());
    }
}
