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

//! A model script's runtime for the tests that call a script or a library themselves, without a session.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use moqui_ml::js::{install, MlEnv};
use moqui_ml::tensor::{Device, Tensor};
use quickjs_oxide::engine::api::core::{
    Context, HeapLimits, JsString, PropertyKey, Runtime, RuntimeError, RuntimeOptions, SystemHost, TypedArrayKind,
    Value,
};

/// A runtime with `ec` whose libraries are the framework's `ml/` and whose weight files are in `root`.
pub struct Js_ {
    context: Context,
    // the context is the runtime's; it goes first
    _runtime: Runtime,
}

pub fn framework_ml() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml")
}

pub fn runtime(root: &Path, device: Device) -> Js_ {
    runtime_of(root, device, 1024)
}

/// [`runtime`] with a cap of `heap_mb` on the script's heap and tensors.
pub fn runtime_of(root: &Path, device: Device, heap_mb: usize) -> Js_ {
    let options = RuntimeOptions {
        heap: HeapLimits {
            max_bytes: heap_mb << 20,
        },
        ..RuntimeOptions::default()
    };
    let runtime = Runtime::with_host(SystemHost, options);
    let mut context = runtime.context();
    let env = MlEnv {
        root: Some(root.to_path_buf()),
        device,
        logger: Arc::new(|_, _| {}),
        lib_roots: vec![framework_ml()],
        map_weights: true,
        others: Vec::new(),
    };
    install(&mut context, env).expect("ec.ml installs");
    Js_ {
        context,
        _runtime: runtime,
    }
}

impl Js_ {
    fn error_text(&self, e: RuntimeError) -> String {
        let RuntimeError::Exception(thrown) = e else {
            return format!("{e}");
        };
        let Some(object) = thrown.as_object().cloned() else {
            return self.context.print_value(&thrown).unwrap_or_default();
        };
        let get = |name: &'static str| -> String {
            let key = PropertyKey::from_js_string(JsString::from_static(name));
            match self.context.get_property(&object, &key) {
                Ok(Value::String(s)) => s.to_utf8_lossy(),
                _ => String::new(),
            }
        };
        format!("{}: {}\n{}", get("name"), get("message"), get("stack"))
    }

    /// Runs `source`, which ends in a value; JSON-stringified and parsed back.
    pub fn json(&self, source: &str) -> serde_json::Value {
        let wrapped = format!("JSON.stringify((() => {{ {source} }})())");
        match self.context.clone().eval(&wrapped) {
            Ok(Value::String(s)) => serde_json::from_str(&s.to_utf8_lossy()).expect("JSON"),
            Ok(other) => panic!("not a string: {}", self.context.print_value(&other).unwrap_or_default()),
            Err(e) => panic!("{}", self.error_text(e)),
        }
    }

    /// Calls `function(args...) { body }` with each argument a `Float32Array`; its value JSON-stringified, parsed.
    pub fn call_json(&self, params: &str, body: &str, args: &[&[f32]]) -> serde_json::Value {
        let cx = self.context.clone();
        let f = cx
            .eval(&format!(
                "(function({params}) {{ return JSON.stringify((() => {{ {body} }})()) }})"
            ))
            .unwrap_or_else(|e| panic!("{}", self.error_text(e)));
        let callable = f
            .as_object()
            .and_then(|o| cx.as_callable(o).ok().flatten())
            .expect("a function");
        let mut values = Vec::new();
        for a in args {
            let bytes: Vec<u8> = a.iter().flat_map(|s| s.to_ne_bytes()).collect();
            let buffer = cx.new_array_buffer(&bytes).expect("buffer");
            values.push(Value::Object(
                cx.new_typed_array(TypedArrayKind::Float32, &buffer, 0, None)
                    .expect("array"),
            ));
        }
        match cx.call(&callable, Value::Undefined, &values) {
            Ok(Value::String(s)) => serde_json::from_str(&s.to_utf8_lossy()).expect("JSON"),
            Ok(other) => panic!("not a string: {}", self.context.print_value(&other).unwrap_or_default()),
            Err(e) => panic!("{}", self.error_text(e)),
        }
    }
}

/// A temporary directory removed when dropped.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "moqui-ml-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Seeded numbers for tiny weights (a 64-bit LCG): the same weights every run.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32) / ((1u64 << 24) as f32)
    }
    /// Uniform in [-scale, scale).
    pub fn uniform(&mut self, n: usize, scale: f32) -> Vec<f32> {
        (0..n).map(|_| (self.next() * 2.0 - 1.0) * scale).collect()
    }
}

/// Tiny random weights by name, written to `model.safetensors` in `dir`.
pub struct Weights {
    pub rng: Rng,
    pub tensors: HashMap<String, Tensor>,
}

impl Weights {
    pub fn new(seed: u64) -> Weights {
        Weights {
            rng: Rng(seed),
            tensors: HashMap::new(),
        }
    }
    pub fn put(&mut self, name: &str, shape: &[usize], scale: f32) {
        let n = shape.iter().product();
        let data = self.rng.uniform(n, scale);
        self.tensors
            .insert(name.to_string(), Tensor::from_vec(data, shape, &Device::Cpu).unwrap());
    }
    pub fn fill(&mut self, name: &str, shape: &[usize], value: f32) {
        let n = shape.iter().product();
        self.tensors.insert(
            name.to_string(),
            Tensor::from_vec(vec![value; n], shape, &Device::Cpu).unwrap(),
        );
    }
    /// A linear layer's weight (out, in) and, when asked, its bias.
    pub fn linear(&mut self, name: &str, out: usize, inp: usize, bias: bool) {
        self.put(&format!("{name}.weight"), &[out, inp], 1.0 / (inp as f32).sqrt());
        if bias {
            self.put(&format!("{name}.bias"), &[out], 0.1);
        }
    }
    pub fn norm(&mut self, name: &str, n: usize, bias: bool) {
        self.fill(&format!("{name}.weight"), &[n], 1.0);
        if bias {
            self.put(&format!("{name}.bias"), &[n], 0.05);
        }
    }
    pub fn save(&self, dir: &Path) {
        self.save_as(&dir.join("model.safetensors"));
    }
    pub fn save_as(&self, file: &Path) {
        moqui_ml::tensor::save_safetensors(&self.tensors, file).expect("save");
    }
}
