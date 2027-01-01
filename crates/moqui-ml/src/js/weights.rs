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

//! Weights in `ec.ml` (plans/archive/Machine-Learning.md §2.1.2, Weights): `load(files, {dtype, device, verify,
//! quantize, quantize_gpu, only})` gives a state dict read by the checkpoint's own names (`get`, `prefix`, `has`, `keys`, `meta`),
//! loaded once per process by the weight cache (src/weights) and shared by every session; the runtime holds each load
//! until it is dropped ([`Ml::hold`]), as the cache shares a load only while something holds it and a script keeps its
//! layers, not the state dict. A relative file is under the model's directory (`MlEnv::root`), and every file must
//! resolve inside it.
//! `state_dict({name: tensor})` makes one from tensors, for tests and for weights a script derives.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use candle_core::quantized::QMatMul;
use quickjs_oxide::engine::api::core::{Context, JsResult, ObjectRef, Scope, Value};

use super::convert::{
    arg_string, array_items, dtype_device, dtype_name, get_bool, get_string, json_to_js, opts_at, tensor_of,
};
use super::tensor::{storages_bytes, wrap_as, Origin};
use super::{func, getter, string, Fail, Ml, Res};
use crate::ops::linear::LinearWeight;
use crate::tensor::{DType, Tensor};
use crate::weights::{self, Format, Hold, LoadOptions, StateDict, Verify, Weight};

/// A state dict as `ec.ml` holds it: a load's, or one made from tensors, each seen through a prefix.
#[derive(Clone)]
pub(crate) enum Dict {
    Loaded(StateDict),
    Made {
        tensors: Rc<BTreeMap<String, Weight>>,
        prefix: String,
    },
}

impl Dict {
    fn full(&self, name: &str) -> String {
        match self {
            Dict::Loaded(_) => name.to_string(),
            Dict::Made { prefix, .. } => format!("{prefix}{name}"),
        }
    }

    pub fn weight(&self, name: &str) -> crate::Result<Weight> {
        match self {
            Dict::Loaded(sd) => sd.weight(name),
            Dict::Made { tensors, .. } => {
                let full = self.full(name);
                tensors.get(&full).cloned().ok_or(crate::Error::NotFound {
                    what: "tensor",
                    name: full,
                })
            }
        }
    }

    /// A tensor, dense (a quantized one dequantized).
    pub fn get(&self, name: &str) -> crate::Result<Tensor> {
        match self {
            Dict::Loaded(sd) => sd.get(name),
            Dict::Made { .. } => match self.weight(name)? {
                Weight::Dense(t) => Ok(t),
                Weight::Quantized(q) => q
                    .dequantize(&candle_core::Device::Cpu)
                    .map_err(crate::tensor::Error::from)
                    .and_then(Tensor::from_candle)
                    .map_err(|e| crate::Error::op(&format!("dequantize {name}"), &[], e)),
            },
        }
    }

    /// A tensor, dense, held at `hold`'s dtype (a quantizing load's embedding table at the file's own).
    pub fn held(&self, name: &str, hold: Hold) -> crate::Result<Tensor> {
        match self {
            Dict::Loaded(sd) => sd.held(name, hold),
            Dict::Made { .. } => self.get(name),
        }
    }

    /// The dtype `get` gives the tensor at, reading nothing.
    pub fn get_dtype(&self, name: &str) -> crate::Result<DType> {
        match self {
            Dict::Loaded(sd) => sd.get_dtype(name),
            Dict::Made { .. } => match self.weight(name)? {
                Weight::Dense(t) => Ok(t.dtype()),
                Weight::Quantized(_) => Ok(DType::F32),
            },
        }
    }

    /// Whether the tensor is held quantized.
    pub fn is_quantized(&self, name: &str) -> crate::Result<bool> {
        match self {
            Dict::Loaded(sd) => sd.is_quantized(name),
            Dict::Made { .. } => Ok(matches!(self.weight(name)?, Weight::Quantized(_))),
        }
    }

    /// The tensor's dims, reading nothing.
    pub fn shape(&self, name: &str) -> crate::Result<Vec<usize>> {
        match self {
            Dict::Loaded(sd) => sd.shape(name),
            Dict::Made { .. } => Ok(self.weight(name)?.dims().to_vec()),
        }
    }

    /// The dense tensors the state dict holds for `name` now, reading nothing.
    pub fn held_now(&self, name: &str) -> Vec<Tensor> {
        match self {
            Dict::Loaded(sd) => sd.held_now(name),
            Dict::Made { .. } => match self.weight(name) {
                Ok(Weight::Dense(t)) => vec![t],
                _ => Vec::new(),
            },
        }
    }

    /// A linear weight for `x @ w.T`, quantized when the checkpoint's is.
    pub fn matmul(&self, name: &str) -> crate::Result<LinearWeight> {
        match self {
            Dict::Loaded(sd) => sd.matmul(name),
            Dict::Made { .. } => match self.weight(name)? {
                Weight::Dense(t) => Ok(LinearWeight::Dense(t)),
                Weight::Quantized(q) => QMatMul::from_arc(q)
                    .map_err(crate::tensor::Error::from)
                    .and_then(LinearWeight::from_qmatmul)
                    .map_err(|e| crate::Error::op(&format!("matmul weight {name}"), &[], e)),
            },
        }
    }

    pub fn has(&self, name: &str) -> bool {
        match self {
            Dict::Loaded(sd) => sd.has(name),
            Dict::Made { tensors, .. } => tensors.contains_key(&self.full(name)),
        }
    }

    /// A tensor when present.
    pub fn opt(&self, name: &str) -> crate::Result<Option<Tensor>> {
        if self.has(name) {
            self.get(name).map(Some)
        } else {
            Ok(None)
        }
    }

    pub fn keys(&self) -> Vec<String> {
        match self {
            Dict::Loaded(sd) => sd.keys(),
            Dict::Made { tensors, prefix } => tensors
                .keys()
                .filter_map(|k| k.strip_prefix(prefix.as_str()).map(str::to_string))
                .collect(),
        }
    }

    pub fn prefix(&self, p: &str) -> Dict {
        match self {
            Dict::Loaded(sd) => Dict::Loaded(sd.prefix(p)),
            Dict::Made { tensors, prefix } => {
                let mut full = format!("{prefix}{p}");
                if !full.is_empty() && !full.ends_with('.') {
                    full.push('.');
                }
                Dict::Made {
                    tensors: Rc::clone(tensors),
                    prefix: full,
                }
            }
        }
    }

    fn meta(&self) -> serde_json::Value {
        match self {
            Dict::Loaded(sd) => sd.meta(),
            Dict::Made { .. } => serde_json::Value::Object(serde_json::Map::new()),
        }
    }
}

/// The state dict an argument holds.
pub(crate) fn dict_arg(s: &mut Scope<'_>, i: usize, what: &str) -> Res<Dict> {
    match s.arg_host_data::<Dict>(i)? {
        Some(d) => Ok((*d).clone()),
        None => Err(Fail::Type(format!(
            "{what}: argument {} must be a state dict (ec.ml.load)",
            i + 1
        ))),
    }
}

fn this_dict(s: &mut Scope<'_>, what: &str) -> Res<Dict> {
    match s.this_host_data::<Dict>()? {
        Some(d) => Ok((*d).clone()),
        None => Err(Fail::Type(format!(
            "StateDict.{what}: the receiver is not a state dict"
        ))),
    }
}

/// A state dict object. A loaded one declares 0 bytes (its tensors are the process's shared cache, which admission
/// control accounts for); one made from tensors declares the bytes it holds, every view of it alike.
pub(crate) fn wrap_dict(s: &mut Scope<'_>, ml: &Ml, dict: Dict) -> Res<Value> {
    let bytes = match &dict {
        Dict::Loaded(_) => 0,
        Dict::Made { tensors, .. } => storages_bytes(tensors.values().filter_map(|w| match w {
            Weight::Dense(t) => Some(t),
            Weight::Quantized(_) => None,
        })),
    };
    Ok(Value::Object(s.new_host_object_sized(
        dict,
        Some(&ml.protos.state_dict),
        bytes,
    )?))
}

/// A file a script names: under the model's directory when relative.
pub(crate) fn resolve(ml: &Ml, name: &str) -> PathBuf {
    let path = PathBuf::from(name);
    match (&ml.env.root, path.is_relative()) {
        (Some(root), true) => root.join(path),
        _ => path,
    }
}

/// Refuses a file outside the model's directory (symlinks followed).
/// The canonical path of `path`, refused unless it is inside the model's directory (symlinks followed). With no model
/// directory every file is refused.
pub(crate) fn inside(ml: &Ml, path: &std::path::Path) -> Res<PathBuf> {
    let root = root_of(ml, &path.display().to_string())?;
    let root = root.canonicalize().map_err(|e| crate::Error::Io {
        path: root.clone(),
        source: e,
    })?;
    let real = path.canonicalize().map_err(|e| crate::Error::Io {
        path: path.to_path_buf(),
        source: e,
    })?;
    weights::check_root(&real, Some(&root))?;
    Ok(real)
}

/// The model's directory; a script that has none may open no file.
pub(crate) fn root_of(ml: &Ml, what: &str) -> Res<PathBuf> {
    ml.env.root.clone().ok_or_else(|| {
        Fail::Error(format!(
            "{what}: this session has no model directory, so no file may be opened"
        ))
    })
}

fn load(s: &mut Scope<'_>, ml: &Ml) -> Res<Value> {
    let first = s.arg(0);
    let names: Vec<String> = match &first {
        Value::String(text) => vec![text.to_utf8_lossy()],
        Value::Object(o) if s.is_array_object(o)? => {
            let mut out = Vec::new();
            for item in array_items(s, o)? {
                match item {
                    Value::String(text) => out.push(text.to_utf8_lossy()),
                    _ => return Err(Fail::Type("load: files must be strings".to_string())),
                }
            }
            out
        }
        _ => {
            return Err(Fail::Type(
                "load: argument 1 must be a file name or an array of them".to_string(),
            ))
        }
    };
    let opts = opts_at(s, 1)?;
    let (dtype, device) = dtype_device(s, ml, opts.as_ref())?;
    let verify = if get_bool(s, opts.as_ref(), "verify", false)? {
        Verify::Sha256
    } else {
        Verify::Header
    };
    let only = get_string(s, opts.as_ref(), "only")?;
    let mut quantization = |option: &str| match get_string(s, opts.as_ref(), option)? {
        Some(name) => {
            let known = weights::Quantize::parse(&name);
            let unknown = || Fail::Type(format!("load: {option} '{name}' is unknown ('q8_0' or 'q4_k')"));
            known.map(Some).ok_or_else(unknown)
        }
        None => Ok(None),
    };
    let quantize = quantization("quantize")?;
    let quantize_gpu = quantization("quantize_gpu")?;
    root_of(ml, "load")?;
    let files: Vec<PathBuf> = names.iter().map(|n| resolve(ml, n)).collect();
    let options = LoadOptions {
        dtype,
        device,
        verify,
        root: ml.env.root.clone(),
        quantize,
        quantize_gpu,
        only,
        map_weights: ml.env.map_weights,
    };
    let sd = weights::load(&files, &options)?;
    ml.hold(&sd);
    wrap_dict(s, ml, Dict::Loaded(sd))
}

pub(crate) fn install(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    func(context, ml, target, "load", 2, load)?;
    func(context, ml, target, "state_dict", 1, |s, ml| {
        let value = s.arg(0);
        let Value::Object(o) = &value else {
            return Err(Fail::Type(
                "state_dict: argument 1 must be an object of tensors".to_string(),
            ));
        };
        let mut tensors = BTreeMap::new();
        for k in s.own_property_keys(o)? {
            let name = match k.to_js_string() {
                Some(t) => t.to_utf8_lossy(),
                None => continue,
            };
            let item = s.get_property(o, &k)?;
            match tensor_of(s, &item, "state_dict")? {
                Some(t) => {
                    tensors.insert(name, Weight::Dense(t));
                }
                None => return Err(Fail::Type(format!("state_dict: '{name}' is not a Tensor"))),
            }
        }
        wrap_dict(
            s,
            ml,
            Dict::Made {
                tensors: Rc::new(tensors),
                prefix: String::new(),
            },
        )
    })?;
    let proto = ml.protos.state_dict.clone();
    func(context, ml, &proto, "get", 1, |s, ml| {
        let d = this_dict(s, "get")?;
        let name = arg_string(s, 0, "StateDict.get")?;
        // a dense tensor a loaded checkpoint keeps is the shared cache's: it and its views declare 0
        let (t, shared) = match &d {
            Dict::Loaded(sd) => sd.get_kept(&name)?,
            Dict::Made { .. } => (d.get(&name)?, false),
        };
        wrap_as(s, ml, t, if shared { Origin::Weight } else { Origin::Computed })
    })?;
    func(context, ml, &proto, "has", 1, |s, _| {
        let d = this_dict(s, "has")?;
        let name = arg_string(s, 0, "StateDict.has")?;
        Ok(Value::Bool(d.has(&name)))
    })?;
    func(context, ml, &proto, "is_quantized", 1, |s, _| {
        let d = this_dict(s, "is_quantized")?;
        let name = arg_string(s, 0, "StateDict.is_quantized")?;
        Ok(Value::Bool(d.is_quantized(&name)?))
    })?;
    func(context, ml, &proto, "shape", 1, |s, _| {
        let d = this_dict(s, "shape")?;
        let name = arg_string(s, 0, "StateDict.shape")?;
        let dims: Vec<f64> = d.shape(&name)?.iter().map(|&x| x as f64).collect();
        super::convert::number_array(s, &dims)
    })?;
    func(context, ml, &proto, "keys", 0, |s, _| {
        let d = this_dict(s, "keys")?;
        let mut values = Vec::new();
        for k in d.keys() {
            values.push(string(&k)?);
        }
        Ok(Value::Object(s.new_array_from_values(values)?))
    })?;
    func(context, ml, &proto, "prefix", 1, |s, ml| {
        let d = this_dict(s, "prefix")?;
        let p = arg_string(s, 0, "StateDict.prefix")?;
        wrap_dict(s, ml, d.prefix(&p))
    })?;
    func(context, ml, &proto, "meta", 1, |s, _| {
        let d = this_dict(s, "meta")?;
        let key = s.arg_text(0);
        match (key, &d) {
            (Some(k), Dict::Loaded(sd)) => match sd.meta_value(&k) {
                Some(v) => json_to_js(s, &v),
                None => Ok(Value::Undefined),
            },
            (Some(_), Dict::Made { .. }) => Ok(Value::Undefined),
            (None, _) => json_to_js(s, &d.meta()),
        }
    })?;
    func(context, ml, &proto, "config", 0, |s, _| {
        let d = this_dict(s, "config")?;
        match &d {
            Dict::Loaded(sd) => match sd.config() {
                Some(config) => json_to_js(s, &config),
                None => Ok(Value::Null),
            },
            Dict::Made { .. } => Ok(Value::Null),
        }
    })?;
    getter(context, ml, &proto, "format", |s, _| {
        let d = this_dict(s, "format")?;
        string(match &d {
            Dict::Loaded(sd) if sd.format() == Format::Gguf => "gguf",
            Dict::Loaded(_) => "safetensors",
            Dict::Made { .. } => "tensors",
        })
    })?;
    getter(context, ml, &proto, "quantize", |s, _| {
        let d = this_dict(s, "quantize")?;
        match &d {
            Dict::Loaded(sd) => match sd.quantize() {
                Some(q) => string(q.as_str()),
                None => Ok(Value::Null),
            },
            Dict::Made { .. } => Ok(Value::Null),
        }
    })?;
    getter(context, ml, &proto, "dtype", |s, _| {
        let d = this_dict(s, "dtype")?;
        string(match &d {
            Dict::Loaded(sd) => dtype_name(sd.dtype()),
            Dict::Made { .. } => dtype_name(DType::F32),
        })
    })?;
    getter(context, ml, &proto, "device", |s, ml| {
        let d = this_dict(s, "device")?;
        string(&match &d {
            Dict::Loaded(sd) => crate::device::device_name(sd.device()),
            Dict::Made { .. } => crate::device::device_name(&ml.env.device),
        })
    })?;
    Ok(())
}
