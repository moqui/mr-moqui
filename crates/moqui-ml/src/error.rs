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

//! The crate's error (plans/archive/Machine-Learning.md §2.1.2, rule 6): an operation's error names the operation, the
//! shapes and the dtypes of its operands, so the `ec.ml` bindings can raise it as a JavaScript exception that says what
//! went wrong without a stack trace into the engine.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::tensor::{self, Tensor};

/// What any function of this crate returns.
pub type Result<T> = std::result::Result<T, Error>;

/// An error of the engine's native core.
#[derive(Debug)]
pub enum Error {
    /// An operation on tensors failed: its name, its operands as `name [dims] dtype`, and why.
    Op {
        op: String,
        operands: String,
        message: String,
    },
    /// A file could not be read.
    Io { path: PathBuf, source: std::io::Error },
    /// A file was read but is not what it should be (a bad header, a missing shard, an unknown dtype).
    Format { path: PathBuf, message: String },
    /// A file the engine will not load, such as a pickle.
    Refused { path: PathBuf, reason: String },
    /// A named item is not there: a tensor in a state dict, a token in a vocabulary.
    NotFound { what: &'static str, name: String },
    /// A device was asked for that this binary was not built with, or that is not present.
    Device(String),
    /// The tokenizer failed to build, encode or decode.
    Tokenizer(String),
    /// An argument out of its range (a negative temperature, a top-p above 1).
    Invalid { op: String, message: String },
}

impl Error {
    /// An operation's error, from candle's or from a check of our own, with its operands' shapes and dtypes.
    pub fn op(op: &str, operands: &[(&str, &Tensor)], message: impl fmt::Display) -> Self {
        Error::Op {
            op: op.to_string(),
            operands: describe(operands),
            message: message.to_string(),
        }
    }

    pub(crate) fn invalid(op: &str, message: impl fmt::Display) -> Self {
        Error::Invalid {
            op: op.to_string(),
            message: message.to_string(),
        }
    }

    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Error::Io {
            path: path.to_path_buf(),
            source,
        }
    }

    pub(crate) fn format(path: &Path, message: impl fmt::Display) -> Self {
        Error::Format {
            path: path.to_path_buf(),
            message: message.to_string(),
        }
    }
}

/// The operands of an operation as `name [d0, d1] dtype`, joined with commas.
pub(crate) fn describe(operands: &[(&str, &Tensor)]) -> String {
    let parts: Vec<String> = operands
        .iter()
        .map(|(name, t)| format!("{name} {:?} {}", t.dims(), t.dtype().as_str()))
        .collect();
    parts.join(", ")
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Op { op, operands, message } if operands.is_empty() => write!(f, "{op}: {message}"),
            Error::Op { op, operands, message } => write!(f, "{op} ({operands}): {message}"),
            Error::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Error::Format { path, message } => write!(f, "{}: {message}", path.display()),
            Error::Refused { path, reason } => write!(f, "{}: refused: {reason}", path.display()),
            Error::NotFound { what, name } => write!(f, "no {what} named '{name}'"),
            Error::Device(message) => write!(f, "device: {message}"),
            Error::Tokenizer(message) => write!(f, "tokenizer: {message}"),
            Error::Invalid { op, message } => write!(f, "{op}: {message}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// A device name that does not parse (moqui-ml-meta's `DeviceKind::parse`) is a device error, shown as before.
impl From<moqui_ml_meta::device::DeviceError> for Error {
    fn from(error: moqui_ml_meta::device::DeviceError) -> Self {
        Error::Device(error.0)
    }
}

/// Maps a tensor operation's result to an [`Error::Op`] naming the operation and its operands.
pub(crate) trait OpContext<T> {
    fn op(self, op: &str, operands: &[(&str, &Tensor)]) -> Result<T>;
}

impl<T> OpContext<T> for tensor::Result<T> {
    fn op(self, op: &str, operands: &[(&str, &Tensor)]) -> Result<T> {
        self.map_err(|e| Error::op(op, operands, e))
    }
}

/// The same for candle's own result, in the code that reaches past the facade into candle (the CPU fast paths).
impl<T> OpContext<T> for candle_core::Result<T> {
    fn op(self, op: &str, operands: &[(&str, &Tensor)]) -> Result<T> {
        self.map_err(|e| Error::op(op, operands, e))
    }
}
