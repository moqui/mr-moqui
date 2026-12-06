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

//! A STUB of the `ec.ml` bindings (plans/Machine-Learning.md §2.1.2), with the signature agreed between the session
//! code and the bindings: it installs only `ec.logger` and an empty `ec.ml`, enough for the session tests. The real
//! module replaces this file.

use std::path::PathBuf;
use std::sync::Arc;

use quickjs_oxide::engine::api::core::{Context, JsString, PropertyKey, Scope, Value};

/// What a model script's `ec` may reach: the device it computes on, the directory its weight files must be in, and
/// where `ec.logger` writes.
pub struct MlEnv {
    /// Files `ec.ml.load` and `ec.ml.tokenizer` may open must resolve inside this directory (weights::LoadOptions::root).
    pub root: Option<PathBuf>,
    /// The device tensors are made on unless a call names another.
    pub device: candle_core::Device,
    /// `ec.logger.trace|debug|info|warn|error(text)`.
    #[allow(clippy::type_complexity)]
    pub logger: Arc<dyn Fn(LogLevel, &str) + Send + Sync>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

fn key(name: &str) -> Result<PropertyKey, crate::Error> {
    JsString::try_from_utf8(name)
        .map(PropertyKey::from_js_string)
        .map_err(engine_error)
}

fn engine_error(err: impl std::fmt::Display) -> crate::Error {
    crate::Error::Invalid {
        op: "js::install".to_string(),
        message: err.to_string(),
    }
}

/// Installs the global `ec` (with only `ml` and `logger`) on a model script's context.
pub fn install(context: &mut Context, env: MlEnv) -> Result<(), crate::Error> {
    let global = context.global_object().map_err(engine_error)?;
    let ec = context.new_object().map_err(engine_error)?;
    let ml = context.new_object().map_err(engine_error)?;
    let logger = context.new_object().map_err(engine_error)?;
    let levels = [
        ("trace", LogLevel::Trace),
        ("debug", LogLevel::Debug),
        ("info", LogLevel::Info),
        ("warn", LogLevel::Warn),
        ("error", LogLevel::Error),
    ];
    for (name, level) in levels {
        let write = Arc::clone(&env.logger);
        context
            .define_function(&logger, name, 1, move |scope: &mut Scope<'_>| {
                let arg = scope.arg(0);
                let text = match scope.arg_text(0) {
                    Some(text) => text,
                    None => scope.to_js_string(&arg)?.to_utf8_lossy(),
                };
                write(level, &text);
                Ok(Value::Undefined)
            })
            .map_err(engine_error)?;
    }
    context
        .set_property(&ec, &key("logger")?, Value::Object(logger))
        .map_err(engine_error)?;
    context
        .set_property(&ec, &key("ml")?, Value::Object(ml))
        .map_err(engine_error)?;
    context
        .set_property(&global, &key("ec")?, Value::Object(ec))
        .map_err(engine_error)?;
    let _ = (env.root, env.device);
    Ok(())
}
