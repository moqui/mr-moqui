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

//! Artifact stack. Each frame is a telemetry span, and its pop records the artifact duration metric. A checked push
//! decides the frame against the one below it.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use moqui_lib::object::Value;

use super::Error;
use crate::user::AuthInfo;

struct Frame {
    artifact_type: Cow<'static, str>,
    /// Shared with the thread's activity mirror ([`super::activity`]).
    name: Arc<str>,
    action: Cow<'static, str>,
    info: AuthInfo,
    telemetry_span: crate::telemetry::Span,
    telemetry_context: crate::telemetry::ContextGuard,
    telemetry_suppression: Option<crate::telemetry::SuppressionGuard>,
    legacy_slow: Option<Box<LegacySlow>>,
    started: Instant,
    hit: HitDetail,
    /// The context's errors when the frame was pushed: an error added since marks the frame's span.
    errors: ErrorsAtPush,
    /// The screen renders in progress on the thread when the frame was pushed ([`crate::screen::active_depth`]).
    render_depth: usize,
}

/// What a frame needs to tell whether an error was added while it was on the stack, and which one came first.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ErrorsAtPush {
    /// [`super::MessageFacade::errors_added`] at the push.
    pub(super) added: u64,
    /// How many errors the message facade held at the push.
    pub(super) held: usize,
}

/// A deferred legacy hit keeps only bounded frame metadata, without starting or buffering
/// spans for fast frames. Descendants remain children of the nearest recorded parent.
struct LegacySlow {
    parent: Option<crate::telemetry::TraceContext>,
    started: SystemTime,
    error: Option<String>,
    user: Option<String>,
    visit: Option<String>,
}

/// Per-frame suppression and artifact subtype; request/service parameters are not retained.
pub(super) struct HitDetail {
    pub(super) track: bool,
    pub(super) sub_type: Option<Cow<'static, str>>,
}

impl Default for HitDetail {
    fn default() -> Self {
        Self {
            track: true,
            sub_type: None,
        }
    }
}

#[derive(Default)]
pub(super) struct ArtifactStack {
    frames: Vec<Frame>,
    authz_depth: Rc<Cell<u32>>,
    /// Java's `entityEcaDisabled` of the `ArtifactExecutionFacade`: entity ECA rules do not run for this context. Shared
    /// with each [`AuthzScope`], which puts it back.
    entity_eca_disabled: Rc<Cell<bool>>,
    /// Java's `tarpitDisabled` of the `ArtifactExecutionFacade`: no frame of this context is counted against a tarpit.
    /// Shared with each [`AuthzScope`], which puts it back.
    tarpit_disabled: Rc<Cell<bool>>,
    /// The first frame an authorization decision sees: frames below it belong to the render an isolated check runs in.
    check_base: usize,
    /// How many isolated checks are open: their frames ask whether the user may, they are not a use.
    checks: usize,
}

impl Drop for ArtifactStack {
    fn drop(&mut self) {
        // Context guards are nested. Vec's forward element destruction would restore a child
        // after its parent when an exception leaves frames unpopped.
        while let Some(frame) = self.frames.pop() {
            drop(frame);
            super::activity::pop();
        }
    }
}

impl ArtifactStack {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Push a frame that has already been decided. `info` is what the decision recorded. Returns whether the thread's
    /// activity mirror wants the user of this work ([`super::activity::note_user`]).
    pub(super) fn push_with(
        &mut self,
        artifact_type: &str,
        name: &str,
        action: &str,
        info: AuthInfo,
        errors: ErrorsAtPush,
    ) -> bool {
        crate::telemetry::profile::count_artifact(artifact_type, action);
        let artifact_type = known(artifact_type);
        let name: Arc<str> = Arc::from(name);
        let action = known(action);
        // the calls observed on a dev instance, for the artifact index (plans/archive/design-dev-aide.md 7.1)
        if crate::devtools::calls::enabled() {
            if let Some(parent) = self.frames.last() {
                crate::devtools::calls::observe(&parent.artifact_type, &parent.name, &artifact_type, &name);
            }
        }
        let telemetry = crate::telemetry::current();
        let legacy_slow = telemetry
            .as_ref()
            .is_some_and(|telemetry| telemetry.legacy_slow_enabled(&artifact_type))
            .then(|| {
                Box::new(LegacySlow {
                    parent: crate::telemetry::capture(),
                    started: SystemTime::now(),
                    error: None,
                    user: None,
                    visit: None,
                })
            });
        let mut telemetry_span = telemetry
            .filter(|telemetry| telemetry.artifact_enabled(&artifact_type).0)
            .map(|telemetry| telemetry.start_artifact_span(&artifact_type, &name, crate::telemetry::SpanKind::Internal))
            .unwrap_or_else(crate::telemetry::Span::noop);
        if telemetry_span.is_recording() {
            telemetry_span.set_attribute("moqui.artifact.type", Value::string(artifact_type.as_ref()));
            telemetry_span.set_attribute("moqui.artifact.name", Value::string(&*name));
            telemetry_span.set_attribute("moqui.artifact.action", Value::string(action.as_ref()));
        }
        let telemetry_context = crate::telemetry::attach(telemetry_span.context().or_else(crate::telemetry::capture));
        let started = Instant::now();
        let wants_user = super::activity::push(
            super::activity::MirrorFrame {
                artifact_type: artifact_type.clone(),
                name: Arc::clone(&name),
                action: action.clone(),
                started,
            },
            || telemetry_span.context().map(|context| context.trace_id.to_string()),
        );
        self.frames.push(Frame {
            artifact_type,
            name,
            action,
            info,
            telemetry_span,
            telemetry_context,
            telemetry_suppression: None,
            legacy_slow,
            started,
            hit: HitDetail::default(),
            errors,
            render_depth: crate::screen::active_depth(),
        });
        wants_user
    }

    /// Info of the top frame, and whether any frame carries a deny, of the frames above the base of an isolated check.
    /// In a session narrowed for agents a frame's decision without the narrowing counts too (`AuthInfo::unnarrowed`):
    /// the two can part at an inherited always-allow, and a deny only the un-narrowed one met must still stop a plain
    /// allow above it.
    pub(super) fn authz_state(&self) -> (Option<AuthInfo>, bool) {
        let frames = &self.frames[self.check_base.min(self.frames.len())..];
        let last = frames.last().map(|frame| frame.info.clone());
        let is_deny = |info: &AuthInfo| info.authz_type.as_deref() == Some("AUTHZT_DENY");
        let deny = frames
            .iter()
            .any(|frame| is_deny(&frame.info) || frame.info.unnarrowed.as_deref().is_some_and(is_deny));
        (last, deny)
    }

    /// Start an isolated check at the top of the stack, returning the base it replaces.
    pub(super) fn begin_isolated_check(&mut self) -> usize {
        self.checks += 1;
        std::mem::replace(&mut self.check_base, self.frames.len())
    }

    pub(super) fn end_isolated_check(&mut self, previous: usize) {
        self.checks = self.checks.saturating_sub(1);
        self.check_base = previous;
    }

    pub(super) fn in_isolated_check(&self) -> bool {
        self.checks > 0
    }

    /// The stack as `type:name:action`, top first, for a failure message.
    pub(super) fn names(&self) -> String {
        self.frames
            .iter()
            .rev()
            .map(|frame| format!("{}:{}:{}", frame.artifact_type, frame.name, frame.action))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The entity of the `AT_ENTITY` frame on top, if one is, and the name of the first frame below it that is not an
    /// entity's: what a statement runs for, in the query stats.
    pub(super) fn statement_artifact(&self) -> (Option<String>, Option<String>) {
        let mut frames = self.frames.iter().rev().peekable();
        let entity = frames
            .next_if(|frame| frame.artifact_type == "AT_ENTITY")
            .map(|frame| frame.name.to_string());
        let artifact = frames
            .find(|frame| frame.artifact_type != "AT_ENTITY")
            .map(|frame| frame.name.to_string());
        (entity, artifact)
    }

    /// The artifact names, top first, joined with ", ": Java's `getStackNameString`.
    pub(super) fn name_string(&self) -> String {
        self.frames
            .iter()
            .rev()
            .map(|frame| &*frame.name)
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Each frame's name, type and action, top first: Java's `getStack`.
    pub(super) fn frames(&self) -> Vec<(String, String, String)> {
        self.frames
            .iter()
            .rev()
            .map(|frame| {
                (
                    frame.name.to_string(),
                    frame.artifact_type.to_string(),
                    frame.action.to_string(),
                )
            })
            .collect()
    }

    /// Whether the top frame is a service's and no screen render began since it was pushed: code running now is that
    /// service's own, not a widget expression of a render (`runAsSystem`'s rule, docs/security/Attack-Surface-Web.md).
    pub(super) fn top_is_service_body(&self) -> bool {
        self.frames.last().is_some_and(|frame| {
            frame.artifact_type == "AT_SERVICE" && frame.render_depth == crate::screen::active_depth()
        })
    }

    /// Whether the top frame is a screen's or a screen transition's: the code running now is a screen's own, not an
    /// entity find's or a service call's it called into.
    pub(super) fn top_is_screen(&self) -> bool {
        self.frames
            .last()
            .is_some_and(|frame| matches!(&*frame.artifact_type, "AT_XML_SCREEN" | "AT_XML_SCREEN_TRANS"))
    }

    /// The location of the nearest screen frame above the last service frame: the screen whose code runs now, or none
    /// when a service's own code runs (a service frame comes first) or no screen is on the stack.
    pub(super) fn screen_above_service(&self) -> Option<Arc<str>> {
        for frame in self.frames.iter().rev() {
            match &*frame.artifact_type {
                "AT_SERVICE" => return None,
                "AT_XML_SCREEN" => return Some(Arc::clone(&frame.name)),
                _ => {}
            }
        }
        None
    }

    pub(super) fn top_info_mut(&mut self) -> Option<&mut AuthInfo> {
        self.frames.last_mut().map(|frame| &mut frame.info)
    }

    pub(super) fn top_hit_mut(&mut self) -> Option<&mut HitDetail> {
        self.frames.last_mut().map(|frame| &mut frame.hit)
    }

    /// Whether the top frame's span records, so a caller builds an attribute's value only for one that does.
    pub(super) fn top_recording(&self) -> bool {
        self.frames
            .last()
            .is_some_and(|frame| frame.telemetry_span.is_recording())
    }

    pub(super) fn set_top_attribute(&mut self, key: &str, value: Value) {
        if let Some(frame) = self.frames.last_mut() {
            frame.telemetry_span.set_attribute(key, value);
        }
    }

    /// The top frame is not an artifact hit: no span or metric of its own. What runs under it records as children of
    /// its parent.
    pub(super) fn untrack_top(&mut self) {
        if let Some(frame) = self.frames.last_mut() {
            frame.hit.track = false;
            frame.telemetry_span.suppress();
            frame.telemetry_context.restore_parent();
        }
    }

    /// Nothing under the top frame records artifact spans or metrics, until it is popped.
    pub(super) fn suppress_top_descendants(&mut self) {
        if let Some(frame) = self.frames.last_mut() {
            if frame.telemetry_suppression.is_none() {
                frame.telemetry_suppression = Some(crate::telemetry::suppress_artifacts());
            }
        }
    }

    /// The top frame's errors at its push, when its pop records telemetry; `None` when there is nothing to finish.
    pub(super) fn top_telemetry_errors(&self) -> Option<ErrorsAtPush> {
        self.frames
            .last()
            .filter(|frame| frame.hit.track && (frame.telemetry_span.is_recording() || frame.legacy_slow.is_some()))
            .map(|frame| frame.errors)
    }

    pub(super) fn finish_top_telemetry(&mut self, error: Option<&str>, user_id: Option<&str>, visit_id: Option<&str>) {
        if let Some(frame) = self.frames.last_mut() {
            if let Some(legacy) = &mut frame.legacy_slow {
                legacy.error = error.map(|error| error.chars().take(4096).collect());
                legacy.user = user_id.map(str::to_string);
                legacy.visit = visit_id.map(str::to_string);
            }
            if let Some(error) = error {
                frame.telemetry_span.set_error(error);
            }
            if let Some(user_id) = user_id {
                frame.telemetry_span.set_attribute("user.id", Value::string(user_id));
            }
            if let Some(visit_id) = visit_id {
                frame
                    .telemetry_span
                    .set_attribute("moqui.visit.id", Value::string(visit_id));
            }
            if let Some(sub_type) = &frame.hit.sub_type {
                frame
                    .telemetry_span
                    .set_attribute("moqui.artifact.sub_type", Value::string(sub_type.as_ref()));
            }
        }
    }

    /// Pop the top frame and close its telemetry span and metric.
    pub(super) fn pop(&mut self) -> Result<(), Error> {
        let frame = self.frames.pop().ok_or_else(|| Error::new("artifact stack is empty"))?;
        super::activity::pop();
        let elapsed = frame.started.elapsed();
        let mut frame = frame;
        if !frame.hit.track {
            frame.telemetry_span.suppress();
        }
        if frame.hit.track {
            if let Some(telemetry) = crate::telemetry::current() {
                let slow = telemetry.record_artifact(
                    &frame.artifact_type,
                    &frame.name,
                    &frame.action,
                    frame.hit.sub_type.as_deref(),
                    elapsed.as_secs_f64(),
                );
                if slow && elapsed > std::time::Duration::from_secs(1) {
                    if let Some(legacy) = frame.legacy_slow.take() {
                        frame.telemetry_span =
                            telemetry.start_legacy_slow_span(&frame.name, legacy.parent, legacy.started);
                        frame
                            .telemetry_span
                            .set_attribute("moqui.artifact.type", Value::string(frame.artifact_type.as_ref()));
                        frame
                            .telemetry_span
                            .set_attribute("moqui.artifact.name", Value::string(&*frame.name));
                        frame
                            .telemetry_span
                            .set_attribute("moqui.artifact.action", Value::string(frame.action.as_ref()));
                        if let Some(sub_type) = &frame.hit.sub_type {
                            frame
                                .telemetry_span
                                .set_attribute("moqui.artifact.sub_type", Value::string(sub_type.as_ref()));
                        }
                        if let Some(error) = legacy.error {
                            frame.telemetry_span.set_error(&error);
                        }
                        if let Some(user) = legacy.user {
                            frame.telemetry_span.set_attribute("user.id", Value::string(user));
                        }
                        if let Some(visit) = legacy.visit {
                            frame
                                .telemetry_span
                                .set_attribute("moqui.visit.id", Value::string(visit));
                        }
                    }
                }
                if slow {
                    frame
                        .telemetry_span
                        .set_attribute("moqui.artifact.slow", Value::Bool(true));
                }
                if crate::web::attribute("moqui.telemetry.artifact.name")
                    .as_ref()
                    .and_then(Value::as_str)
                    == Some(&*frame.name)
                {
                    crate::web::set_attribute("moqui.telemetry.artifact.slow", Some(Value::Bool(slow)));
                }
            }
        }
        frame.telemetry_span.finish();
        drop(frame.telemetry_context);
        drop(frame.telemetry_suppression);
        Ok(())
    }

    pub(super) fn disable_authz(&self) -> AuthzGuard {
        self.authz_depth.set(self.authz_depth.get().saturating_add(1));
        AuthzGuard {
            depth: Rc::clone(&self.authz_depth),
        }
    }

    /// Disable entity ECA rules; whether they were already disabled, as Java's `disableEntityEca`.
    pub(super) fn disable_entity_eca(&self) -> bool {
        self.entity_eca_disabled.replace(true)
    }

    pub(super) fn enable_entity_eca(&self) {
        self.entity_eca_disabled.set(false);
    }

    pub(super) fn entity_eca_disabled(&self) -> bool {
        self.entity_eca_disabled.get()
    }

    /// Disable tarpit counting; whether it was already disabled, as Java's `disableTarpit`.
    pub(super) fn disable_tarpit(&self) -> bool {
        self.tarpit_disabled.replace(true)
    }

    pub(super) fn enable_tarpit(&self) {
        self.tarpit_disabled.set(false);
    }

    pub(super) fn tarpit_disabled(&self) -> bool {
        self.tarpit_disabled.get()
    }

    pub(super) fn authz_disabled(&self) -> bool {
        self.authz_depth.get() > 0
    }

    /// The authorization state here, set aside until the guard drops: the disabled depth, the guard of a script's
    /// `disableAuthz()` in `script` (taken out, so what runs inside starts with none of its own), and whether entity ECA
    /// rules and tarpit counting are disabled. With `require`, authorization is checked until then whatever an outer
    /// `disable_authz` holds; without it, the depth stays.
    pub(super) fn scope_authz(&self, require: bool, script: &Rc<RefCell<Option<AuthzGuard>>>) -> AuthzScope {
        let saved = if require {
            self.authz_depth.replace(0)
        } else {
            self.authz_depth.get()
        };
        AuthzScope {
            depth: Rc::clone(&self.authz_depth),
            saved,
            outer_script: script.borrow_mut().take(),
            script: Rc::clone(script),
            entity_eca: Rc::clone(&self.entity_eca_disabled),
            saved_entity_eca: self.entity_eca_disabled.get(),
            tarpit: Rc::clone(&self.tarpit_disabled),
            saved_tarpit: self.tarpit_disabled.get(),
        }
    }
}

/// The caller's authorization state, put back when dropped ([`super::ExecutionContext::require_authz`],
/// [`super::ExecutionContext::keep_authz`]), however the scope ends: a return, an error or a panic that unwinds
/// through it. What runs inside cannot change it: a script's `disableAuthz()` left held inside is dropped, and the
/// caller's own is set aside until then, so no script inside replaces it or enables it. Whether entity ECA rules and
/// tarpit counting are disabled comes back too, so a `disableEntityEca()` or `disableTarpit()` inside ends with it.
#[must_use = "dropping the guard restores the caller's authorization state"]
pub struct AuthzScope {
    depth: Rc<Cell<u32>>,
    saved: u32,
    script: Rc<RefCell<Option<AuthzGuard>>>,
    outer_script: Option<AuthzGuard>,
    entity_eca: Rc<Cell<bool>>,
    saved_entity_eca: bool,
    tarpit: Rc<Cell<bool>>,
    saved_tarpit: bool,
}

impl Drop for AuthzScope {
    fn drop(&mut self) {
        // what the scope left held goes first: its drop counts down a depth that is set back after it
        let left = self.script.borrow_mut().take();
        drop(left);
        self.depth.set(self.saved);
        *self.script.borrow_mut() = self.outer_script.take();
        self.entity_eca.set(self.saved_entity_eca);
        self.tarpit.set(self.saved_tarpit);
    }
}

/// Whether a frame pushed by [`super::ExecutionContext::push_checked`] needs an authorization record (Java's
/// `requiresAuthz`). `NotRequired` pushes the frame whatever the records say, so that it can still inherit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authz {
    Required,
    NotRequired,
}

impl Authz {
    /// `Required` when `required`, for a caller that holds the answer as a bool (a service's or screen's
    /// authentication).
    #[must_use]
    pub fn required_if(required: bool) -> Self {
        if required {
            Self::Required
        } else {
            Self::NotRequired
        }
    }
}

/// Whether a push counts against the tarpits (Java's `pushInternal` argument), unless
/// [`super::ExecutionContext::disable_tarpit`] is in force.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tarpit {
    Count,
    Skip,
}

/// Decrements the authorization-disabled depth when dropped.
#[must_use = "dropping the guard re-enables authorization checks"]
pub struct AuthzGuard {
    depth: Rc<Cell<u32>>,
}

impl Drop for AuthzGuard {
    fn drop(&mut self) {
        self.depth.set(self.depth.get().saturating_sub(1));
    }
}

/// The artifact types, authorization actions and hit sub-types the framework pushes, kept as they are rather than copied
/// per frame.
const KNOWN: &[&str] = &[
    "inline",
    "entity-implicit",
    "entity-auto",
    "script",
    "java",
    "one",
    "list",
    "count",
    "iterator",
    "AT_ENTITY",
    "AT_SERVICE",
    "AT_XML_SCREEN",
    "AT_XML_SCREEN_TRANS",
    "AT_XML_SCREEN_CONTENT",
    "AT_REST_PATH",
    "AT_OTHER",
    "AT_LLM",
    "view",
    "create",
    "update",
    "delete",
    "all",
    "AUTHZA_VIEW",
    "AUTHZA_CREATE",
    "AUTHZA_UPDATE",
    "AUTHZA_DELETE",
    "AUTHZA_ALL",
];

pub(super) fn known(text: &str) -> Cow<'static, str> {
    match KNOWN.iter().find(|known| **known == text) {
        Some(known) => Cow::Borrowed(known),
        None => Cow::Owned(text.to_string()),
    }
}

#[cfg(all(test, feature = "telemetry"))]
mod telemetry_tests {
    use super::*;
    #[test]
    fn abandoned_frames_restore_the_context_in_stack_order() {
        let context = crate::context::ExecutionContextFactory::test_context();
        let _entered = context.enter();
        let parent =
            crate::telemetry::TraceContext::extract("00-0123456789abcdef0123456789abcdef-0123456789abcdef-01", "")
                .unwrap();
        let _trace = crate::telemetry::attach(Some(parent.clone()));
        {
            let mut stack = ArtifactStack::new();
            stack.push_with(
                "AT_OTHER",
                "outer",
                "view",
                AuthInfo::default(),
                ErrorsAtPush::default(),
            );
            stack.push_with(
                "AT_OTHER",
                "inner",
                "view",
                AuthInfo::default(),
                ErrorsAtPush::default(),
            );
            assert_ne!(crate::telemetry::capture(), Some(parent.clone()));
        }
        assert_eq!(crate::telemetry::capture(), Some(parent));
    }
    #[test]
    fn deprecated_bin_only_types_retain_only_impactful_slow_evidence() {
        use crate::{
            entity::document::Document,
            telemetry::{Exporter, SpanKind},
        };
        use std::sync::{Arc, Mutex};
        use std::time::Duration;
        #[derive(Default)]
        struct Memory(Mutex<Vec<Document>>);
        impl Exporter for Memory {
            fn export(&self, index: &str, documents: Vec<Document>) -> Result<usize, moqui_lib::error::Error> {
                let count = documents.len();
                if index == "otel_spans" {
                    self.0.lock().unwrap().extend(documents);
                }
                Ok(count)
            }
        }
        for explicit_disable in [false, true] {
            let override_xml = if explicit_disable {
                r#"<artifact type="AT_SERVICE" spans="false" metrics="true"/>"#
            } else {
                ""
            };
            let conf = format!(
                r#"<moqui-conf><server-stats><artifact-stats type="AT_SERVICE" persist-hit="false" persist-bin="true"/></server-stats><telemetry sample-ratio="0">{override_xml}</telemetry></moqui-conf>"#
            );
            let context = crate::context::ExecutionContextFactory::test_context_with_conf(&conf);
            let _entered = context.enter();
            let telemetry = crate::telemetry::for_factory(context.factory());
            let memory = Arc::new(Memory::default());
            telemetry.set_exporter(memory.clone());
            let root = telemetry.start_span("legacy.request", SpanKind::Server, None);
            let parent = root.context().unwrap();
            let _trace = crate::telemetry::attach(Some(parent.clone()));
            let mut stack = ArtifactStack::new();
            let mut record = |duration: Duration| {
                stack.push_with(
                    "AT_SERVICE",
                    "legacy.service",
                    "view",
                    AuthInfo::default(),
                    ErrorsAtPush::default(),
                );
                assert_eq!(
                    crate::telemetry::capture(),
                    Some(parent.clone()),
                    "fast legacy candidates must preserve their parent's context"
                );
                let frame = stack.frames.last_mut().unwrap();
                frame.started = Instant::now().checked_sub(duration).unwrap();
                frame.hit.sub_type = Some(known("inline"));
                if let Some(legacy) = &mut frame.legacy_slow {
                    legacy.started = SystemTime::now().checked_sub(duration).unwrap();
                }
                stack.finish_top_telemetry(None, Some("legacy-user"), Some("legacy-visit"));
                stack.pop().unwrap();
            };
            for _ in 0..100 {
                record(Duration::from_millis(100));
            }
            record(Duration::from_millis(1500));
            record(Duration::from_millis(900)); // statistically slow, below the legacy impact minimum
            record(Duration::from_millis(100));
            assert_eq!(crate::telemetry::capture(), Some(parent.clone()));
            root.finish();
            telemetry.flush();
            let documents = memory.0.lock().unwrap();
            let slow: Vec<_> = documents
                .iter()
                .filter(|document| {
                    document.get("moqui.artifact.name").and_then(Value::as_str) == Some("legacy.service")
                })
                .collect();
            assert_eq!(
                slow.len(),
                usize::from(!explicit_disable),
                "explicit telemetry span disabling must override the deprecated fallback"
            );
            if let Some(slow) = slow.first() {
                assert_eq!(
                    slow.get("parent_span_id").and_then(Value::as_str),
                    Some(parent.span_id.to_string().as_str())
                );
                assert_eq!(slow.get("moqui.artifact.slow"), Some(&Value::Bool(true)));
                assert_eq!(
                    slow.get("moqui.artifact.sub_type").and_then(Value::as_str),
                    Some("inline")
                );
                assert_eq!(slow.get("user.id").and_then(Value::as_str), Some("legacy-user"));
                assert_eq!(slow.get("moqui.visit.id").and_then(Value::as_str), Some("legacy-visit"));
                assert!(matches!(slow.get("duration_nano"),Some(Value::I64(duration))if *duration>=1_500_000_000));
            }
            drop(documents);
            telemetry.shutdown();
        }
    }
}
