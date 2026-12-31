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

//! The `ec.ml` bindings (plans/archive/Machine-Learning.md §2.1.2, §2.1.3, §2.1.4 memory, phase M5): PyTorch's names on
//! candle for model scripts, bound straight to quickjs-oxide. [`install`] puts a global `ec` with only `ml` and
//! `logger` on a model script's context; the runtime (heap cap, interrupt) is the session's (src/session).
//!
//! - A tensor is a host object sized by its storage (`new_host_object_sized`), so tensors press the collector as heap
//!   bytes do (D25); its datum holds the candle tensor in a slot that `dispose()` and `scope(fn)` empty. A shared,
//!   cached weight (and a view of one) declares 0: admission control accounts for weights. Operations whose size the
//!   script sets reserve their bytes against the runtime's heap cap before they allocate.
//! - Data crosses only at the edges, as typed arrays, one copy each way (`tensor(Float32Array)`, `to_array()`).
//! - Every error is a catchable JavaScript exception: an operation's names the operation, its operands' shapes and
//!   dtypes (crate [`Error`](crate::Error)); a wrong argument is a `TypeError` or `RangeError` naming the call.
//! - What candle lacks is native, in [`crate::ops`] (rule 2); nothing loops over elements in the script.
//!
//! The modules: `tensor` (the Tensor class and its methods), `create` (making tensors), `functional` (`ec.ml.F`), `nn`
//! (`ec.ml.nn`), `decoder` (`nn.DecoderLayer`), `delta` (`nn.DeltaLayer`, `DeltaState`), `weights` (`load`, state dicts), `generate` (`KVCache`, `sample`, `chat_template`), `qwen4` (`Qwen4`, a whole model in Rust), `speech` (`TinyAsr`, `Phonon` and `PocketTts`, small models for a weak CPU),
//! `audio`,
//! `tokens` (`tokenizer`), `files` (`read_text`, `read_json`), `memory` (`scope`, `dispose`, `memory`), `library`
//! (`require`), `convert` (arguments and typed arrays).
//! docs/dev/JS-ML.md is the reference.

/// A tensor error as an operation's error naming `$name` and its operands, as a closure for `map_err`: the operands
/// are read only when it fails.
macro_rules! op_err {
    ($name:expr, $operands:expr) => {
        |e: $crate::tensor::Error| $crate::js::Fail::Ml($crate::Error::op($name, $operands, e))
    };
}

mod audio;
mod convert;
mod create;
mod decoder;
mod delta;
mod files;
mod functional;
mod generate;
mod glimmer;
mod library;
mod memory;
mod nemochonk;
mod nn;
mod qwen4;
#[cfg(feature = "small-speech")]
mod speech;
mod template;
mod template_kept;
mod tensor;
mod tokens;
mod weights;

use std::cell::{Cell, RefCell};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Instant;

use crate::tensor::Device;
use quickjs_oxide::engine::api::core::{
    AccessorValue, CallableRef, Context, DescriptorField, FunctionOptions, Js, JsResult, JsString, NativeErrorKind,
    ObjectRef, OrdinaryPropertyDescriptor, PropertyKey, RuntimeError, Scope, Value,
};

use crate::ops::Sampler;

pub use library::pin_libraries;
pub use template::{chat_template, json_value};

/// What a model script's `ec` may reach: the device it computes on, the directory its weight files must be in, and
/// where `ec.logger` writes.
pub struct MlEnv {
    /// Files `ec.ml.load` and `ec.ml.tokenizer` may open must resolve inside this directory (weights::LoadOptions::root).
    pub root: Option<PathBuf>,
    /// The device tensors are made on unless a call names another.
    pub device: Device,
    /// `ec.logger.trace|debug|info|warn|error(text)`.
    pub logger: Logger,
    /// Directories `ec.ml.require(name)` loads shared libraries from (a component's `ml/`), the first that has the
    /// file winning.
    pub lib_roots: Vec<PathBuf>,
    /// Its engine's `ml@map-weights`: a GGUF's CPU tensors mapped from the file rather than copied.
    pub map_weights: bool,
    /// By GPU, the bytes of its free memory that other models will take (a negative number: that they will free), which
    /// a model that places itself leaves out of its plan ([`crate::ops::qwen4::PlacementConfig::others`]).
    pub others: Vec<(String, i64)>,
}

/// Where `ec.logger` writes.
pub type Logger = Arc<dyn Fn(LogLevel, &str) + Send + Sync>;

impl MlEnv {
    /// An environment on `device` with no root and a logger that drops what it is given.
    pub fn new(device: Device) -> Self {
        MlEnv {
            root: None,
            device,
            logger: Arc::new(|_, _| {}),
            lib_roots: Vec::new(),
            map_weights: true,
            others: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

/// What `ec.ml.devices()` answers: a function of the session's device giving JSON. The default lists what this binary
/// was built with (src/device.rs); the hardware detection (src/hardware) replaces it with what it found.
pub type DeviceReport = Arc<dyn Fn(&Device) -> serde_json::Value + Send + Sync>;

static DEVICE_REPORT: RwLock<Option<DeviceReport>> = RwLock::new(None);

/// Replaces `ec.ml.devices()`'s answer for every runtime installed from now on, process-wide. Its entries keep the
/// default's fields (`name`, `kind`, `engine`, `default`).
pub fn set_device_report(report: DeviceReport) {
    *DEVICE_REPORT.write().unwrap_or_else(PoisonError::into_inner) = Some(report);
}

/// The default device report: one entry per backend built in, the session's own marked `default`, each of the engine
/// `candle`.
fn device_report(device: &Device) -> serde_json::Value {
    if let Some(report) = DEVICE_REPORT.read().unwrap_or_else(PoisonError::into_inner).as_ref() {
        return report(device);
    }
    let current = crate::device::device_name(device);
    let engine = "candle";
    let built = crate::device::built_with();
    let backends: &[(&str, bool)] = &[
        ("cpu", built.cpu),
        ("metal", built.metal),
        ("cuda", built.cuda),
        ("vulkan", built.vulkan),
    ];
    let mut list = Vec::new();
    for &(name, on) in backends {
        if !on {
            continue;
        }
        let full = if name == "cpu" {
            "cpu".to_string()
        } else {
            format!("{name}:0")
        };
        list.push(serde_json::json!({
            "name": full,
            "kind": name,
            "engine": engine,
            "default": current == full,
            "accelerate": name == "cpu" && built.accelerate,
        }));
    }
    // the session's own device when it is not the first of its kind (cuda:1): listed too, as the default
    if !list.iter().any(|d| d["default"] == true) {
        let kind = current.split(':').next().unwrap_or("cpu").to_string();
        list.push(serde_json::json!({
            "name": current,
            "kind": kind,
            "engine": engine,
            "default": true,
            "accelerate": false,
        }));
    }
    serde_json::Value::Array(list)
}

/// Installs the global `ec` (with only `ml` and `logger`) on a model script's context.
pub fn install(context: &mut Context, env: MlEnv) -> Result<(), crate::Error> {
    install_on(context, env).map_err(|e| crate::Error::Invalid {
        op: "ec.ml install".to_string(),
        message: e.to_string(),
    })
}

/// The prototypes of the classes `ec.ml` makes objects of.
pub(crate) struct Protos {
    pub tensor: ObjectRef,
    pub state_dict: ObjectRef,
    pub tokenizer: ObjectRef,
    pub kv_cache: ObjectRef,
    pub delta_state: ObjectRef,
    pub sampler: ObjectRef,
    pub grammar: ObjectRef,
    pub glimmer: ObjectRef,
    pub nemochonk: ObjectRef,
    pub glimmer_context: ObjectRef,
    pub nemochonk_context: ObjectRef,
    pub qwen4: ObjectRef,
    pub qwen4_context: ObjectRef,
    pub qwen4_parked: ObjectRef,
    pub qwen4_image: ObjectRef,
    /// `ec.ml.nn`'s classes by name, each inheriting `forward` from one base.
    pub modules: Vec<(&'static str, ObjectRef)>,
}

impl Protos {
    pub fn module(&self, name: &str) -> Option<&ObjectRef> {
        self.modules.iter().find(|(n, _)| *n == name).map(|(_, p)| p)
    }
}

/// One runtime's `ec.ml`: its environment, prototypes, the live tensors' account, the open scopes and the generator.
pub(crate) struct Ml {
    pub env: MlEnv,
    pub protos: Protos,
    /// The global `Error`, for an operation's exceptions.
    pub error_ctor: CallableRef,
    pub live: Rc<tensor::Live>,
    /// The tensors each open `scope(fn)` made, innermost last.
    pub scopes: RefCell<Vec<Vec<ObjectRef>>>,
    /// `manual_seed`'s generator: `randn`, `rand`, `multinomial` and `sample` draw from it unless given a seed.
    pub rng: RefCell<Sampler>,
    /// `require`'s libraries by resolved path: their values, or `None` while one is loading (a cycle).
    pub libraries: RefCell<Vec<(PathBuf, Option<Value>)>>,
    /// Every load `ec.ml.load` gave this runtime, held until the runtime is dropped: a script keeps the modules and
    /// tensors it made from a state dict and drops the state dict, and the weight cache shares a load only while a
    /// holder has it (weights.rs, [`Ml::hold`]).
    pub loads: RefCell<Vec<crate::weights::StateDict>>,
    /// With [`count_calls`] on: the bindings this runtime called, and the nanoseconds spent in them (`memory()`'s
    /// `calls` and `native_ms`).
    pub calls: Cell<u64>,
    pub native_ns: Cell<u64>,
}

impl Ml {
    /// Holds `sd`'s load for the runtime's life, so every tensor and module made from it, whatever the script keeps,
    /// is the weight cache's shared copy for as long as the session lives, and the next session's load of the same
    /// files finds it. A load of the same files read again (they changed under `verify`) takes the old one's place in
    /// the hold; the old copy then lives on in the modules and tensors made from it until the session ends, and
    /// admission does not count it.
    pub fn hold(&self, sd: &crate::weights::StateDict) {
        let mut loads = self.loads.borrow_mut();
        if loads.iter().any(|held| held.same_load(sd)) {
            return;
        }
        loads.retain(|held| !held.same_files(sd));
        loads.push(sd.clone());
    }
}

/// Whether bindings are counted and timed: off but for measurements (plans/archive/Machine-Learning.md §2.1.1, script
/// overhead).
static COUNT_CALLS: AtomicBool = AtomicBool::new(false);

/// Turns the count of binding calls on or off for every runtime in the process: `ec.ml.memory()` then gives `calls`,
/// the bindings called, and `native_ms`, the time spent in them (`scope` and `require`, which run script code, are
/// counted but not timed). For measuring a script's overhead; off, a binding call pays one relaxed load.
pub fn count_calls(on: bool) {
    COUNT_CALLS.store(on, Ordering::Relaxed);
}

/// Why a binding failed, turned into a JavaScript exception at the boundary.
pub(crate) enum Fail {
    /// Already a JavaScript error (a thrown value, an interrupt, out of memory): passed on as it is.
    Js(RuntimeError),
    /// An operation's error: an `Error` with its message.
    Ml(crate::Error),
    Type(String),
    Range(String),
    /// A plain `Error` with this message.
    Error(String),
}

impl From<RuntimeError> for Fail {
    fn from(e: RuntimeError) -> Self {
        Fail::Js(e)
    }
}

impl From<crate::Error> for Fail {
    fn from(e: crate::Error) -> Self {
        Fail::Ml(e)
    }
}

pub(crate) type Res<T> = Result<T, Fail>;

/// The key of `name`.
pub(crate) fn key(name: &str) -> PropertyKey {
    PropertyKey::from_js_string(JsString::try_from_utf8(name).unwrap_or_else(|_| JsString::from_static("")))
}

/// A JavaScript string of `text`.
pub(crate) fn string(text: &str) -> Res<Value> {
    Ok(Value::String(
        JsString::try_from_utf8(text).map_err(|e| Fail::Error(e.to_string()))?,
    ))
}

/// A plain `Error` with `message`, as the error to return.
fn plain_error(scope: &mut Scope<'_>, ml: &Ml, message: &str) -> RuntimeError {
    let text = match JsString::try_from_utf8(message) {
        Ok(text) => text,
        Err(_) => return scope.throw_error(NativeErrorKind::Internal, message),
    };
    match scope.construct(&ml.error_ctor, &[Value::String(text)]) {
        Ok(error) => RuntimeError::Exception(error),
        Err(e) => e,
    }
}

fn throw(scope: &mut Scope<'_>, ml: &Ml, fail: Fail) -> RuntimeError {
    match fail {
        Fail::Js(e) => e,
        Fail::Type(m) => scope.throw_error(NativeErrorKind::Type, &m),
        Fail::Range(m) => scope.throw_error(NativeErrorKind::Range, &m),
        Fail::Ml(e) => plain_error(scope, ml, &e.to_string()),
        Fail::Error(m) => plain_error(scope, ml, &m),
    }
}

/// Runs a binding: its failure becomes a JavaScript exception, and a panic in candle a catchable `Error` (not a
/// poisoned runtime).
fn run(
    scope: &mut Scope<'_>,
    ml: &Ml,
    name: &str,
    body: &dyn Fn(&mut Scope<'_>, &Ml) -> Res<Value>,
) -> JsResult<Value> {
    let started = if COUNT_CALLS.load(Ordering::Relaxed) {
        ml.calls.set(ml.calls.get() + 1);
        (name != "scope" && name != "require").then(Instant::now)
    } else {
        None
    };
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| body(scope, ml)));
    if let Some(started) = started {
        let took = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        ml.native_ns.set(ml.native_ns.get().saturating_add(took));
    }
    match outcome {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(fail)) => Err(throw(scope, ml, fail)),
        Err(panic) => {
            let text = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "a panic".to_string());
            Err(plain_error(scope, ml, &format!("{name}: {text}")))
        }
    }
}

/// A binding as a host function named `name`.
pub(crate) fn function(
    js: &mut impl Js,
    ml: &Rc<Ml>,
    name: &'static str,
    length: u32,
    constructor: bool,
    body: impl Fn(&mut Scope<'_>, &Ml) -> Res<Value> + 'static,
) -> JsResult<CallableRef> {
    let ml = Rc::clone(ml);
    let mut options = FunctionOptions::new(name).length(length);
    if constructor {
        options = options.constructor();
    }
    js.new_function(options, move |scope: &mut Scope<'_>| -> JsResult<Value> {
        run(scope, &ml, name, &body)
    })
}

/// A binding defined on `target` as the method `name`.
pub(crate) fn func(
    js: &mut impl Js,
    ml: &Rc<Ml>,
    target: &ObjectRef,
    name: &'static str,
    length: u32,
    body: impl Fn(&mut Scope<'_>, &Ml) -> Res<Value> + 'static,
) -> JsResult<()> {
    let made = function(js, ml, name, length, false, body)?;
    define(js, target, name, Value::from(made))
}

/// A getter on `target` named `name`.
pub(crate) fn getter(
    js: &mut impl Js,
    ml: &Rc<Ml>,
    target: &ObjectRef,
    name: &'static str,
    body: impl Fn(&mut Scope<'_>, &Ml) -> Res<Value> + 'static,
) -> JsResult<()> {
    let made = function(js, ml, name, 0, false, body)?;
    let descriptor = OrdinaryPropertyDescriptor {
        get: DescriptorField::Present(AccessorValue::Callable(made)),
        set: DescriptorField::Present(AccessorValue::Undefined),
        enumerable: DescriptorField::Present(false),
        configurable: DescriptorField::Present(true),
        ..OrdinaryPropertyDescriptor::default()
    };
    js.define_own_property(target, &key(name), &descriptor)?;
    Ok(())
}

/// Defines `name` on `target` as a method is defined: writable and configurable, not enumerable.
pub(crate) fn define(js: &mut impl Js, target: &ObjectRef, name: &str, value: Value) -> JsResult<()> {
    js.define_own_property(
        target,
        &key(name),
        &OrdinaryPropertyDescriptor::data(value, true, false, true),
    )?;
    Ok(())
}

/// A class: a constructor named `name` whose `prototype` is `proto` (and `proto.constructor` it), callable with or
/// without `new`.
pub(crate) fn class(
    js: &mut impl Js,
    ml: &Rc<Ml>,
    target: &ObjectRef,
    name: &'static str,
    length: u32,
    proto: &ObjectRef,
    body: impl Fn(&mut Scope<'_>, &Ml) -> Res<Value> + 'static,
) -> JsResult<()> {
    let made = function(js, ml, name, length, true, body)?;
    let ctor = Value::Object(made.as_object().clone());
    js.define_own_property(
        made.as_object(),
        &key("prototype"),
        &OrdinaryPropertyDescriptor::data(Value::Object(proto.clone()), false, false, false),
    )?;
    define(js, proto, "constructor", ctor.clone())?;
    define(js, target, name, ctor)
}

fn install_on(context: &mut Context, env: MlEnv) -> JsResult<()> {
    let object_proto = context.object_prototype()?;
    let new_proto = |context: &mut Context| context.new_object_with_prototype(Some(&object_proto));
    let module_base = new_proto(context)?;
    let mut modules = Vec::new();
    for name in nn::CLASSES {
        modules.push((*name, context.new_object_with_prototype(Some(&module_base))?));
    }
    let protos = Protos {
        tensor: new_proto(context)?,
        state_dict: new_proto(context)?,
        tokenizer: new_proto(context)?,
        kv_cache: new_proto(context)?,
        delta_state: new_proto(context)?,
        sampler: new_proto(context)?,
        grammar: new_proto(context)?,
        glimmer: new_proto(context)?,
        nemochonk: new_proto(context)?,
        glimmer_context: new_proto(context)?,
        nemochonk_context: new_proto(context)?,
        qwen4: new_proto(context)?,
        qwen4_context: new_proto(context)?,
        qwen4_parked: new_proto(context)?,
        qwen4_image: new_proto(context)?,
        modules,
    };
    let global = context.global_object()?;
    let error_ctor = match context.get_property(&global, &key("Error"))? {
        Value::Object(o) => context
            .as_callable(&o)?
            .ok_or(RuntimeError::Invariant("the global Error"))?,
        _ => return Err(RuntimeError::Invariant("the global Error")),
    };
    let logger_fn = Arc::clone(&env.logger);
    let ml = Rc::new(Ml {
        env,
        protos,
        error_ctor,
        live: Rc::new(tensor::Live::default()),
        scopes: RefCell::new(Vec::new()),
        rng: RefCell::new(Sampler::new(0)),
        libraries: RefCell::new(Vec::new()),
        loads: RefCell::new(Vec::new()),
        calls: Cell::new(0),
        native_ns: Cell::new(0),
    });

    let ml_obj = context.new_object()?;
    tensor::install(context, &ml)?;
    create::install(context, &ml, &ml_obj)?;
    memory::install(context, &ml, &ml_obj)?;
    library::install(context, &ml, &ml_obj)?;
    let f = context.new_object()?;
    functional::install(context, &ml, &f)?;
    define(context, &ml_obj, "F", Value::Object(f))?;
    let nn_obj = context.new_object()?;
    nn::install(context, &ml, &nn_obj, &module_base)?;
    define(context, &ml_obj, "nn", Value::Object(nn_obj))?;
    weights::install(context, &ml, &ml_obj)?;
    generate::install(context, &ml, &ml_obj)?;
    delta::install(context, &ml, &ml_obj)?;
    glimmer::install(context, &ml, &ml_obj)?;
    nemochonk::install(context, &ml, &ml_obj)?;
    qwen4::install(context, &ml, &ml_obj)?;
    #[cfg(feature = "small-speech")]
    speech::install(context, &ml, &ml_obj)?;
    tokens::install(context, &ml, &ml_obj)?;
    files::install(context, &ml, &ml_obj)?;
    let audio_obj = context.new_object()?;
    audio::install(context, &ml, &audio_obj)?;
    define(context, &ml_obj, "audio", Value::Object(audio_obj))?;

    let logger = context.new_object()?;
    for (name, level) in [
        ("trace", LogLevel::Trace),
        ("debug", LogLevel::Debug),
        ("info", LogLevel::Info),
        ("warn", LogLevel::Warn),
        ("error", LogLevel::Error),
    ] {
        let log = Arc::clone(&logger_fn);
        func(context, &ml, &logger, name, 1, move |s, _| {
            let mut parts = Vec::with_capacity(s.argc());
            for value in s.args() {
                parts.push(s.to_js_string(&value)?.to_utf8_lossy());
            }
            log(level, &parts.join(" "));
            Ok(Value::Undefined)
        })?;
    }

    let ec = context.new_object()?;
    context.define_own_property(
        &ec,
        &key("ml"),
        &OrdinaryPropertyDescriptor::data(Value::Object(ml_obj), false, true, false),
    )?;
    context.define_own_property(
        &ec,
        &key("logger"),
        &OrdinaryPropertyDescriptor::data(Value::Object(logger), false, true, false),
    )?;
    context.define_own_property(
        &global,
        &key("ec"),
        &OrdinaryPropertyDescriptor::data(Value::Object(ec), false, false, false),
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "api_tests.rs"]
mod api_tests;
#[cfg(test)]
#[path = "decoder_tests.rs"]
mod decoder_tests;
#[cfg(test)]
#[path = "memory_tests.rs"]
mod memory_tests;
#[cfg(test)]
#[path = "ops_tests.rs"]
mod ops_tests;
#[cfg(test)]
#[path = "template_tests.rs"]
mod template_tests;
#[cfg(test)]
mod test_util;
