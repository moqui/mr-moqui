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

//! Device names and build flags (plans/archive/Machine-Learning.md §2.1.4, `ml@device`; plans/archive/ML-Helper.md
//! §2.1): which device a caller asks for ([`DeviceKind`]) and what a binary was built with ([`BuiltWith`]). Opening a
//! device is
//! `moqui_ml::device`'s, which re-exports these.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Which device a caller asks for, as `ml@device` and `ec.ml`'s `{device}` name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    Cpu,
    Metal(usize),
    Cuda(usize),
    /// A Vulkan GPU: candle's (discrete GPUs numbered first, then integrated ones), or Burn's in a burn-vulkan build.
    Vulkan(usize),
    /// The best device the engine has: on candle CUDA if built and present, then Metal, then a discrete Vulkan GPU, then
    /// an integrated one that won its probe against the CPU, then the CPU; on Burn CUDA, then Vulkan's discrete GPU,
    /// then Flex.
    Auto,
}

/// A device name that does not parse. It shows as `moqui_ml::Error::Device` does, which it becomes there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceError(pub String);

impl fmt::Display for DeviceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "device: {}", self.0)
    }
}

impl std::error::Error for DeviceError {}

impl DeviceKind {
    /// Parses `cpu`, `metal`, `metal:1`, `cuda`, `cuda:1`, `vulkan`, `vulkan:1` or `auto`.
    pub fn parse(text: &str) -> Result<Self, DeviceError> {
        let text = text.trim();
        let (name, ordinal) = match text.split_once(':') {
            Some((name, n)) => {
                let Ok(n) = n.parse::<usize>() else {
                    return Err(DeviceError(format!("bad device ordinal in '{text}'")));
                };
                (name, n)
            }
            None => (text, 0),
        };
        match name.to_ascii_lowercase().as_str() {
            "cpu" => Ok(DeviceKind::Cpu),
            "metal" | "mps" => Ok(DeviceKind::Metal(ordinal)),
            "cuda" | "gpu" => Ok(DeviceKind::Cuda(ordinal)),
            "vulkan" => Ok(DeviceKind::Vulkan(ordinal)),
            "auto" | "" => Ok(DeviceKind::Auto),
            _ => Err(DeviceError(format!(
                "unknown device '{text}': cpu, metal, cuda, vulkan or auto"
            ))),
        }
    }

    /// A model's device as its row names it (plans/archive/ML-Helper.md H7): a name [`DeviceKind::parse`] reads, or one
    /// of Burn's named with its engine as the catalog's device classes are (`burn-cpu`, also `flex`: Burn's CPU;
    /// `burn-cuda`, `burn-metal`, with an ordinal as `cuda:1`), which asks for the `burn` engine (the second value).
    pub fn parse_with_engine(text: &str) -> Result<(Self, Option<&'static str>), DeviceError> {
        let trimmed = text.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower == "flex" {
            return Ok((DeviceKind::Cpu, Some("burn")));
        }
        if let Some(rest) = lower.strip_prefix("burn-") {
            return match DeviceKind::parse(rest)? {
                DeviceKind::Auto => Err(DeviceError(format!(
                    "unknown device '{trimmed}': burn-cpu, burn-cuda, burn-metal or vulkan"
                ))),
                kind => Ok((kind, Some("burn"))),
            };
        }
        DeviceKind::parse(trimmed).map(|kind| (kind, None))
    }

    /// The name [`DeviceKind::parse`] reads back: `cpu`, `metal:0`, `cuda:1`, `vulkan:0`, `auto`.
    pub fn name(self) -> String {
        match self {
            DeviceKind::Cpu => "cpu".to_string(),
            DeviceKind::Metal(n) => format!("metal:{n}"),
            DeviceKind::Cuda(n) => format!("cuda:{n}"),
            DeviceKind::Vulkan(n) => format!("vulkan:{n}"),
            DeviceKind::Auto => "auto".to_string(),
        }
    }
}

/// Written and read as its name (`cuda:1`), as the conf gives it.
impl Serialize for DeviceKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.name())
    }
}

impl<'de> Deserialize<'de> for DeviceKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        DeviceKind::parse(&text).map_err(serde::de::Error::custom)
    }
}

/// What a binary was built with: the CPU always, and each optional backend of each engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltWith {
    pub cpu: bool,
    pub metal: bool,
    pub cuda: bool,
    /// candle's Vulkan (plans/Candle-Vulkan.md).
    pub vulkan: bool,
    pub accelerate: bool,
    /// Burn, on Flex.
    pub burn: bool,
    pub burn_cuda: bool,
    pub burn_vulkan: bool,
    pub burn_metal: bool,
}

impl BuiltWith {
    /// The names of what is built in, in a fixed order (`cpu`, `metal`, `cuda`, `vulkan`, `accelerate`, `burn`,
    /// `burn-cuda`, `burn-vulkan`, `burn-metal`).
    pub fn names(&self) -> Vec<&'static str> {
        let all = [
            ("cpu", self.cpu),
            ("metal", self.metal),
            ("cuda", self.cuda),
            ("vulkan", self.vulkan),
            ("accelerate", self.accelerate),
            ("burn", self.burn),
            ("burn-cuda", self.burn_cuda),
            ("burn-vulkan", self.burn_vulkan),
            ("burn-metal", self.burn_metal),
        ];
        all.iter().filter(|(_, on)| *on).map(|(name, _)| *name).collect()
    }

    /// Whether candle's Vulkan is the build's Vulkan: built, and Burn's not. In a build with both (no package has
    /// them; plans/Candle-Vulkan.md V6 drops Burn's from the packages) Vulkan stays Burn's, as its hello lists Burn's
    /// GPUs and numbering, and candle's is refused.
    pub fn candle_vulkan(&self) -> bool {
        self.vulkan && !self.burn_vulkan
    }

    /// The flags of `names` as [`BuiltWith::names`] gives them (a helper's hello); a name not known is left out.
    pub fn from_names<S: AsRef<str>>(names: &[S]) -> BuiltWith {
        let has = |name: &str| names.iter().any(|n| n.as_ref() == name);
        BuiltWith {
            cpu: has("cpu"),
            metal: has("metal"),
            cuda: has("cuda"),
            vulkan: has("vulkan"),
            accelerate: has("accelerate"),
            burn: has("burn"),
            burn_cuda: has("burn-cuda"),
            burn_vulkan: has("burn-vulkan"),
            burn_metal: has("burn-metal"),
        }
    }
}

#[cfg(test)]
#[path = "device_tests.rs"]
mod tests;
