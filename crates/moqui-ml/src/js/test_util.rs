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

//! A runtime with `ec.ml` for the bindings' tests: a heap cap, the CPU, the log kept for the test to read, and helpers
//! that run a script and read back its value, error or tensor.

use std::sync::{Arc, Mutex};

use crate::tensor::Tensor;
use quickjs_oxide::engine::api::core::{
    Context, HeapLimits, JsString, PropertyKey, Runtime, RuntimeError, RuntimeOptions, SystemHost, Value,
};

use super::tensor::TensorBox;
use super::{install, LogLevel, MlEnv};

pub struct TestJs {
    pub context: Context,
    pub logs: Arc<Mutex<Vec<(LogLevel, String)>>>,
    // the context is the runtime's; it goes first
    pub runtime: Runtime,
}

/// A runtime whose heap is at most `heap` bytes, with `ec` installed on the CPU.
pub fn runtime_with(heap: usize, root: Option<std::path::PathBuf>) -> TestJs {
    runtime_env(heap, root, Vec::new())
}

/// A runtime whose `ec.ml.require` loads libraries from `lib_roots`.
pub fn runtime_with_libs(lib_roots: Vec<std::path::PathBuf>) -> TestJs {
    runtime_env(256 * 1024 * 1024, None, lib_roots)
}

fn runtime_env(heap: usize, root: Option<std::path::PathBuf>, lib_roots: Vec<std::path::PathBuf>) -> TestJs {
    let options = RuntimeOptions {
        heap: HeapLimits { max_bytes: heap },
        ..RuntimeOptions::default()
    };
    let runtime = Runtime::with_host(SystemHost, options);
    let mut context = runtime.context();
    let logs: Arc<Mutex<Vec<(LogLevel, String)>>> = Arc::default();
    let sink = Arc::clone(&logs);
    let env = MlEnv {
        root,
        device: crate::testdata::test_device(),
        logger: Arc::new(move |level, text| sink.lock().unwrap().push((level, text.to_string()))),
        lib_roots,
        map_weights: true,
        others: Vec::new(),
    };
    install(&mut context, env).expect("ec.ml installs");
    TestJs { context, logs, runtime }
}

pub fn js() -> TestJs {
    runtime_with(256 * 1024 * 1024, None)
}

impl TestJs {
    /// The value of `source`, or its error as `name: message`.
    pub fn eval(&self, source: &str) -> Result<Value, String> {
        let context = self.context.clone();
        context.eval(source).map_err(|e| self.error_text(e))
    }

    pub fn error_text(&self, e: RuntimeError) -> String {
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
        format!("{}: {}", get("name"), get("message"))
    }

    /// The error `source` throws.
    pub fn error(&self, source: &str) -> String {
        match self.eval(source) {
            Ok(v) => panic!(
                "{source} gave {} instead of throwing",
                self.context.print_value(&v).unwrap_or_default()
            ),
            Err(e) => e,
        }
    }

    pub fn number(&self, source: &str) -> f64 {
        match self.eval(source) {
            Ok(Value::Int(n)) => f64::from(n),
            Ok(Value::Float(n)) => n,
            Ok(other) => panic!(
                "{source} is not a number: {}",
                self.context.print_value(&other).unwrap_or_default()
            ),
            Err(e) => panic!("{source}: {e}"),
        }
    }

    pub fn text(&self, source: &str) -> String {
        match self.eval(source) {
            Ok(Value::String(s)) => s.to_utf8_lossy(),
            Ok(other) => panic!(
                "{source} is not a string: {}",
                self.context.print_value(&other).unwrap_or_default()
            ),
            Err(e) => panic!("{source}: {e}"),
        }
    }

    /// The tensor a value holds.
    pub fn tensor_of(&self, value: &Value) -> Option<Tensor> {
        let object = value.as_object()?;
        let held = self.context.host_data::<TensorBox>(object).ok()??;
        held.tensor("test").ok()
    }

    /// The tensors a value is: one tensor, or an array of them.
    pub fn tensors_of(&self, value: &Value) -> Option<Vec<Tensor>> {
        if let Some(t) = self.tensor_of(value) {
            return Some(vec![t]);
        }
        let object = value.as_object()?;
        if !self.context.is_array_object(object).ok()? {
            return None;
        }
        let length = self
            .context
            .get_property(object, &PropertyKey::from_js_string(JsString::from_static("length")))
            .ok()?;
        let n = length.as_number()? as u32;
        (0..n)
            .map(|i| {
                self.context
                    .get_property(object, &PropertyKey::index(i))
                    .ok()
                    .and_then(|v| self.tensor_of(&v))
            })
            .collect()
    }
}
