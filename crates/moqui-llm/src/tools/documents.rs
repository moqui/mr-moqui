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

//! Document tools (plans/Document-Reading.md). The model receives only the selected view. Linked content
//! never enters tool history, result spills, stored images, digests or summaries. A run keeps recent
//! answers in memory and rechecks each grant before it puts the answer in a model request.

use moqui_core::entity::{fence, EntityFacade};
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};
use std::sync::{Arc, Mutex};

use super::schema::{object, Property};
use super::{format::ToolError, AgentTool, Classification, ToolOutcome, ToolResult, ToolSpec};
use crate::assist::documents;
use crate::images::{send, ToolImage};
use crate::prompt::{untrusted, Surface};
use crate::provider::{Message, ModelRequest, Role, ToolCall};
use crate::registry::Target;
use crate::run::{
    self,
    context::{RunRef, TurnContext},
    quietly,
};

fn spec(op: &str, description: &str) -> ToolSpec {
    let mut properties=vec![
        Property::required("ref","string","Selected document D7 or attached file F12"),
        Property::optional("limit","integer","Smaller count of parts"),
        Property::optional("cursor","string","nextCursor with exactly the same other arguments"),
        Property::optional("range","object","e.g. {pages:[2,3]}, {sheet:'Prices',cells:'A2:D8'}, {lines:[1,50]}, {message:2}, {member:'m1'}. One-based inclusive."),
        Property::optional("childRange","object","Range in the selected member"),
    ];
    if op == "read" {
        properties.push(Property::optional(
            "view",
            "string",
            "auto, text, rows, image or transcript",
        ));
    } else if op == "search" {
        properties.push(Property::required("query", "string", "A literal phrase"));
        properties.push(Property::optional("caseSensitive", "boolean", "Match letter case"));
    }
    let mut spec = ToolSpec::new(
        &format!("document_{op}"),
        description,
        object(&properties),
        Classification::Read,
    )
    .needs_any(&[super::caps::QUESTION_INLINE, super::caps::APPROVAL_POLICY]);
    spec.lazy = true;
    spec
}

macro_rules! reader {
    ($ty:ident, $op:literal, $description:literal) => {
        struct $ty(ToolSpec);
        impl Default for $ty {
            fn default() -> Self {
                Self(spec($op, $description))
            }
        }
        impl AgentTool for $ty {
            fn spec(&self) -> &ToolSpec {
                &self.0
            }
            fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
                match read(ctx, $op, args) {
                    Ok(result) => ToolOutcome::Done(result),
                    Err(code) => ToolError::new(
                        code,
                        match code {
                            "changed" => "This document changed. Ask the user to select the new version.",
                            "unavailable" => "This file is not available in this conversation.",
                            "needsVision" => "Select a model that can see pictures.",
                            "invalidCursor" => "Repeat the original request without its expired or invalid cursor.",
                            "busy" => "The document reader is busy. Retry later.",
                            "limit" => "Request a smaller part or ask for a smaller file.",
                            "unsupportedFormat" => "Ask for an export such as DOCX, PPTX, XLSX, ODS, EML or PDF.",
                            "featureOff" => "The document reader needed for this file is unavailable on this server.",
                            "encrypted" => "Ask for an unencrypted copy through an approved channel.",
                            "needsTranscript" => "Ask the user to select a transcript or use Transcribe first.",
                            "timeout" => "Reading timed out. Request a smaller range.",
                            _ => "The document could not be read as requested. Check its available views and range.",
                        },
                    )
                    .outcome(),
                }
            }
        }
        crate::submit_tool!($ty);
    };
}
reader!(
    Info,
    "info",
    "List the format, views and outline of one selected document."
);
reader!(
    Read,
    "read",
    "Read a selected file, page, slide, sheet range or member. Cite the ref and location. Report incomplete coverage."
);
reader!(Search,"search","Find a literal phrase in one document's text and saved values. Cite matching locations. A partial search cannot establish absence.");

const MISSING: &str = "unavailable";
const SOURCE: &str = "org.moqui.resource.DocumentSourceServices.open#DocumentSource";

fn allowed(agent: &run::context::AgentDef, reference: &str, surface: Surface) -> bool {
    match surface {
        Surface::Chat => reference.starts_with('D'),
        Surface::Drawer | Surface::Tui | Surface::Job => {
            reference.starts_with('F')
                || super::catalog::role_refusal(&agent.role_groups(), "AT_SERVICE", SOURCE, "view").is_none()
        }
        _ => false,
    }
}

/// Only locators suitable for the transcript. Omit arbitrary document text such as names of sheets and members.
fn receipt(result: &Json, cap: usize) -> Json {
    let mut note = json!({"documentRef":result["ref"],"complete":result["coverage"]["complete"],
        "note":"Document content is temporary. If absent, read the reference again.","citations":[]});
    let mut left = cap.saturating_sub(note.to_string().len() + 50);
    let mut citations = Vec::new();
    for part in result["parts"].as_array().into_iter().flatten() {
        let mut at = json!({});
        for (k, v) in part["at"].as_object().into_iter().flatten() {
            if v.is_number()
                || v.as_array().is_some_and(|a| a.iter().all(Json::is_number))
                || matches!(k.as_str(), "cells" | "member" | "section")
                    && v.as_str()
                        .is_some_and(|s| s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == ':'))
            {
                at[k] = v.clone();
            }
        }
        let citation = json!({"cite":part["cite"],"at":at});
        let len = citation.to_string().len() + 1;
        if len > left {
            note["moreCitations"] = json!(true);
            break;
        }
        left -= len;
        citations.push(citation);
    }
    note["citations"] = Json::Array(citations);
    note
}

fn read(ctx: &TurnContext<'_>, op: &str, mut args: Json) -> Result<ToolResult, &'static str> {
    let run = ctx.run.ok_or(MISSING)?;
    let reference = args["ref"].as_str().ok_or(MISSING)?.to_string();
    if !allowed(ctx.agent, &reference, ctx.surface) {
        return Err(MISSING);
    }
    let factory = super::apps::factory().map_err(|_| MISSING)?;
    let facade = factory.entity().ok_or(MISSING)?;
    let chat = (ctx.surface == Surface::Chat).then_some(run);
    let dev = ctx.caps.has(super::caps::DEV)
        && super::lazy::policy_of(ctx, &facade).is_ok_and(|p| p.rule_as("source", Classification::Read).offered)
        && !moqui_core::user::withhold::withheld().is_some_and(|v| v.tools.contains("source"))
        && quietly(|| crate::prompt::frozen_tools_withheld(&facade, &run.conversation_id))
            .is_ok_and(|v| !v.is_some_and(|w| w.contains("source")));
    let (file, source) = documents::open(&facade, &ctx.user.user_id, &run.conversation_id, &reference, chat, dev)?;
    let target = quietly(|| {
        let row = run::load_run(&facade, &run.run_id)?.ok_or_else(|| moqui_lib::error::Error::new("missing run"))?;
        run::model::of_run(&crate::facade(&factory).registry(&facade), &facade, ctx.agent, &row)
    })
    .map_err(|_| MISSING)?
    .0;
    let cap = if ctx.spill.result_cap == 0 {
        12000
    } else {
        ctx.spill.result_cap.min(12000)
    };
    args["maxChars"] = json!(cap.saturating_sub(64));
    args["scope"] = json!([ctx.user.user_id, run.conversation_id, reference, file.version]);
    args["op"] = json!(op);
    args["vision"] = json!(target.sees_images());
    let cancel = ctx.cancel.clone();
    let page = moqui_core::document::read(
        &file.name,
        &file.mime,
        &file.bytes,
        &args,
        Arc::new(move || cancel.is_canceled()),
    )?;
    let mut note = receipt(&page.result, cap.min(1800));
    note["operation"] = json!(op);
    // The result writer consumes this private data, which is never returned to the model.
    note["callId"] = json!(ctx.spill.tool_call_id);
    let data = json!({"documentReceipt":note, "version":file.version,"kind":source["kind"]});
    Ok(ToolResult {
        text: untrusted("document", &page.result.to_string()),
        data: Some(data),
        brief: (ctx.surface == Surface::Tui).then(|| format!("{reference} · /cite {reference}")),
        images: page
            .images
            .into_iter()
            .map(|(name, bytes)| ToolImage::Taken {
                name,
                bytes: bytes.into(),
            })
            .collect(),
        ..ToolResult::default()
    })
}

struct Pending {
    tool: String,
    provider_id: String,
    reference: String,
    version: String,
    receipt: String,
    body: String,
    images: Vec<(String, Arc<[u8]>)>,
}

/// Bounded by four recent reads, a single model's image budget, and the lifetime of the local run.
/// A resumed run on another node sees receipts and can issue new reads. Never bind by provider id alone.
#[derive(Default)]
pub(crate) struct Recent(Mutex<Vec<Arc<Pending>>>);

impl Recent {
    pub(crate) fn keep(&self, result: &mut ToolResult, provider_id: &str, call_id: &str) -> bool {
        let Some(data) = result
            .data
            .as_ref()
            .filter(|v| v["documentReceipt"]["callId"] == call_id)
        else {
            return false;
        };
        let note = &data["documentReceipt"];
        let receipt = note.to_string();
        let body = std::mem::replace(&mut result.text, receipt.clone());
        let images = std::mem::take(&mut result.images)
            .into_iter()
            .filter_map(|image| match image {
                ToolImage::Taken { name, bytes } => Some((name, bytes)),
                ToolImage::Stored(_) => None,
            })
            .collect();
        let mut entries = lock(&self.0);
        entries.push(Arc::new(Pending {
            tool: format!("document_{}", note["operation"].as_str().unwrap_or_default()),
            provider_id: provider_id.to_owned(),
            reference: note["documentRef"].as_str().unwrap_or_default().to_owned(),
            version: data["version"].as_str().unwrap_or_default().to_owned(),
            receipt,
            body,
            images,
        }));
        while entries.len() > 4
            || entries
                .iter()
                .flat_map(|e| &e.images)
                .map(|(_, b)| b.len())
                .sum::<usize>()
                > 24_000_000
        {
            entries.remove(0);
        }
        true
    }

    /// Recheck under this step's grants, after compaction so summaries and digest persistence see receipts only.
    pub(crate) fn send(
        &self,
        request: &mut ModelRequest,
        target: &Target,
        caller: Caller<'_>,
        fits: impl Fn(&ModelRequest) -> bool,
    ) {
        let entries = lock(&self.0).clone();
        for entry in entries.iter().rev() {
            let Some(i) = request.history.iter().rposition(|m| {
                m.role == Role::Tool
                    && m.tool_call_id.as_deref() == Some(entry.provider_id.as_str())
                    && m.text.starts_with(&entry.receipt)
            }) else {
                continue;
            };
            let guard = fence::enter("Assist document delivery".to_string());
            if !(caller.permitted)(&entry.tool) || !allowed(caller.agent, &entry.reference, caller.surface) {
                request.history[i].text = "Document unavailable.".into();
                continue;
            }
            let chat = (caller.surface == Surface::Chat).then_some(caller.run);
            match documents::open(
                caller.facade,
                caller.user,
                &caller.run.conversation_id,
                &entry.reference,
                chat,
                (caller.permitted)("source"),
            ) {
                Ok((file, _)) if file.version == entry.version && guard.violations().is_empty() => {}
                _ => {
                    request.history[i].text = "Document unavailable or changed. Ask the user to reselect it.".into();
                    continue;
                }
            }
            let mut candidate = request.clone();
            let message = &mut candidate.history[i];
            message.text.clone_from(&entry.body);
            if !entry.images.is_empty() {
                if send::unresolved(request) || !target.sees_images() {
                    message
                        .text
                        .push_str("\nPictures unavailable to this model. Describe only the text.");
                } else if let Ok((images, pictures)) = send::inline(target, &entry.images) {
                    let shown = candidate.pictures.get_or_insert_with(Default::default);
                    for mut image in images {
                        if let send::Sight::Shown(bytes) = pictures.sight(&image) {
                            image.artifact_id = format!("{}-{}-{}", entry.reference, i, image.artifact_id);
                            shown.show(&image, (**bytes).clone());
                            message.images.push(image);
                        }
                    }
                } else {
                    message.text.push_str("\nThe pictures could not be rendered.");
                }
            }
            if fits(&candidate) {
                *request = candidate;
            } else {
                request.history[i].text =
                    "This document result did not fit. Request a smaller range or fewer images.".into();
            }
        }
    }
}

pub(crate) struct Caller<'a> {
    pub facade: &'a EntityFacade,
    pub agent: &'a run::context::AgentDef,
    pub user: &'a str,
    pub surface: Surface,
    pub run: &'a RunRef,
    pub permitted: &'a dyn Fn(&str) -> bool,
}

/// The content log is optional but it can outlive a grant. Never write a document call or its body there.
pub(crate) fn reads_document(call: &ToolCall) -> bool {
    fn document(name: &str) -> bool {
        matches!(name, "document_read" | "document_info" | "document_search")
    }
    document(&call.name)
        || (call.name == super::lazy::RUN
            && call.arguments["name"]
                .as_str()
                .is_some_and(|name| document(name.trim())))
}

fn has_body(message: &Message) -> bool {
    message.role == Role::Tool && message.text.starts_with("<untrusted from=\"document\">")
}

pub(crate) fn private(request: &ModelRequest) -> bool {
    request
        .history
        .iter()
        .any(|m| has_body(m) || m.tool_calls.iter().any(reads_document))
}

/// A transport retry, nudge or JSON correction has no tool context to recheck the source. Omit transient
/// document bodies. A new read in the next step reauthorizes the source.
pub(crate) fn omit(request: &mut ModelRequest) {
    for message in request.history.iter_mut().filter(|m| has_body(m)) {
        message.text = "Document omitted on retry. Read it again to see its contents.".into();
        message.images.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::ClientCaps;

    #[test]
    fn document_tools_are_lazy_read_only_and_never_mcp() {
        for op in ["read", "info", "search"] {
            let tool = spec(op, "test");
            assert_eq!(tool.classification, Classification::Read);
            assert!(tool.lazy && !tool.mcp);
            for surface in [
                Surface::Drawer,
                Surface::Chat,
                Surface::Tui,
                Surface::Job,
                Surface::A2a,
                Surface::Mcp,
                Surface::Presenter,
            ] {
                let fits = tool.fits(&ClientCaps::for_surface(surface), crate::conf::PromptVariant::Standard);
                assert_eq!(
                    fits,
                    matches!(surface, Surface::Drawer | Surface::Chat | Surface::Tui | Surface::Job)
                );
            }
        }
    }

    #[test]
    fn document_receipts_omit_bytes_and_labels_and_retries_omit_content() {
        let mut note = receipt(
            &json!({"ref":"D7","parts":[{"cite":"D7.x","at":{"sheet":"sensitive","rows":[3,4]},"text":"private"}]}),
            1800,
        );
        note["callId"] = json!("call");
        let mut result = ToolResult {
            text: untrusted("document", "private"),
            data: Some(json!({"documentReceipt":note,"version":"v1"})),
            images: vec![ToolImage::Taken {
                name: "sensitive".into(),
                bytes: vec![1, 2].into(),
            }],
            ..ToolResult::default()
        };
        let recent = Recent::default();
        assert!(!recent.keep(&mut result, "provider", "other"));
        assert!(recent.keep(&mut result, "provider", "call"));
        assert!(result.text.contains("rows"));
        assert!(!result.text.contains("sensitive") && !result.text.contains("private"));
        assert!(result.images.is_empty());
        let mut request = ModelRequest::default();
        request.history.push(Message::tool_result(
            "provider",
            "run_tool",
            untrusted("document", "private"),
        ));
        assert!(private(&request));
        omit(&mut request);
        assert!(!private(&request) && !request.history[0].text.contains("private"));
    }
}
