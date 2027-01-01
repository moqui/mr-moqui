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

//! The vision tower where the plan put it ([`Vision`]), and an image through it: named and sized first, so a prompt can
//! be laid out and its kept part found, and encoded only if it has to run.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::prepare::{prepare, ImageLimits, Prepared};
use super::tower::{Encoding, Tower, TowerOptions};
use super::{Body, EncodedImage};
use crate::error::{Error, OpContext, Result};
use crate::ops::qwen4::placement::{image_work, VisionPlace};
use crate::tensor::{DType, Device, Tensor};

const OP: &str = "qwen4.vision";

/// The images whose names are remembered, so a conversation's earlier ones are not decoded again at each turn.
const REMEMBERED: usize = 512;

/// An image's identity and grid, by the SHA-256 of its bytes.
type Named = ([u8; 32], ([u8; 32], (usize, usize)));

/// An image's encoding, as far as it is ([`Vision::turn`]).
pub struct Work {
    state: State,
    tokens: usize,
    spent: Duration,
}

enum State {
    /// Named, its pixels here where naming it decoded them.
    Named(Option<Prepared>),
    Running(Encoding),
}

impl Work {
    pub fn new(prepared: Option<Prepared>) -> Work {
        Work {
            state: State::Named(prepared),
            tokens: 0,
            spent: Duration::ZERO,
        }
    }
}

/// The tower of a model, at its place.
pub struct Vision {
    place: VisionPlace,
    path: PathBuf,
    limits: ImageLimits,
    /// Loaded with the model where it is kept on a GPU, else at the first image.
    tower: OnceLock<Tower>,
    loading: Mutex<()>,
    named: Mutex<VecDeque<Named>>,
    pace: Pace,
}

/// An image named: its identity and grid, and its pixels where they were just prepared.
pub struct NamedImage {
    pub hash: [u8; 32],
    pub grid: (usize, usize),
    pub prepared: Option<Prepared>,
}

impl Vision {
    /// The tower of the `mmproj` at `path`, at `place`.
    pub fn load(path: &Path, place: VisionPlace) -> Result<Vision> {
        let vision = Vision {
            place,
            path: path.to_path_buf(),
            limits: ImageLimits::default(),
            tower: OnceLock::new(),
            loading: Mutex::new(()),
            named: Mutex::default(),
            pace: Pace::default(),
        };
        if matches!(vision.place, VisionPlace::Kept(_)) {
            vision.tower()?;
        }
        Ok(vision)
    }

    /// Refuses a tower of another model than `body`'s, before either loads.
    pub fn check(path: &Path, body: &Body) -> Result<()> {
        Tower::check_file(path, body)
    }

    pub fn place(&self) -> &VisionPlace {
        &self.place
    }

    /// The GPU its tower is kept on and the tower's bytes there.
    pub fn kept_on(&self) -> Option<(String, u64)> {
        match (&self.place, self.tower.get()) {
            (VisionPlace::Kept(device), Some(tower)) => Some((device.clone(), tower.bytes())),
            _ => None,
        }
    }

    fn tower(&self) -> Result<&Tower> {
        let _one = self.loading.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tower) = self.tower.get() {
            return Ok(tower);
        }
        let options = match &self.place {
            VisionPlace::Kept(device) => TowerOptions::on(&open(device)?),
            VisionPlace::Copied { .. } => TowerOptions {
                device: Device::Cpu,
                dtype: Some(DType::F16),
            },
            VisionPlace::Cpu => TowerOptions::on(&Device::Cpu),
        };
        let tower = Tower::load(&self.path, &options)?;
        Ok(self.tower.get_or_init(|| tower))
    }

    /// The image `bytes` named, its bytes and its pixels within the limits.
    ///
    /// # Errors
    ///
    /// It is no image the tower takes, or a larger one than it may be.
    pub fn name(&self, bytes: &[u8]) -> Result<NamedImage> {
        let key: [u8; 32] = Sha256::digest(bytes).into();
        let find = |named: &VecDeque<Named>| named.iter().find(|(k, _)| *k == key).map(|(_, found)| *found);
        let lock = || self.named.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((hash, grid)) = find(&lock()) {
            return Ok(NamedImage {
                hash,
                grid,
                prepared: None,
            });
        }
        let prepared = prepare(bytes, &self.limits)?;
        let (hash, grid) = (self.tower()?.hash(&prepared), prepared.grid());
        let mut named = lock();
        if named.len() >= REMEMBERED {
            named.pop_front();
        }
        named.push_back((key, (hash, grid)));
        Ok(NamedImage {
            hash,
            grid,
            prepared: Some(prepared),
        })
    }

    /// A turn of `work`, the encoding of the image `bytes`: the image once it is done, `None` while there is more to do. A
    /// turn lasts `turn` and the part of the tower that passes it; an image a tower is copied to a GPU for is done in
    /// one, as it has the decoder's working area there. The embeddings are in the host's memory, whatever the tower's
    /// place: a prompt's piece takes its part of them to the GPU, within that area. `make_room` frees that many bytes of a
    /// GPU ([`super::super::Qwen4::make_room`]), for a tower that is copied there.
    pub fn turn(
        &self,
        bytes: &[u8],
        work: &mut Work,
        turn: Option<Duration>,
        make_room: &mut dyn FnMut(&Device, u64) -> Result<()>,
    ) -> Result<Option<EncodedImage>> {
        let started = Instant::now();
        let tower = self.tower()?;
        let copied = match &self.place {
            VisionPlace::Copied { device, .. } => Some(open(device)?),
            _ => None,
        };
        let watch: &mut dyn FnMut(&str, &Tensor) -> Result<()> = &mut |_, _| Ok(());
        let begun = matches!(work.state, State::Running(_));
        if !begun {
            let prepared = match std::mem::replace(&mut work.state, State::Named(None)) {
                State::Named(Some(prepared)) => prepared,
                _ => prepare(bytes, &self.limits)?,
            };
            if let Some(device) = &copied {
                make_room(
                    device,
                    tower.bytes() + image_work(prepared.tokens(), device.is_vulkan()),
                )?;
                let encoded = tower.copied_to(device)?.encode(&prepared)?;
                return on_host(encoded).map(Some);
            }
            work.tokens = prepared.tokens();
            work.state = State::Running(tower.begin(&prepared, watch)?);
        }
        let State::Running(encoding) = &mut work.state else {
            return Err(Error::op(OP, &[], "an encoding that did not begin"));
        };
        let encoded = tower.go_on(encoding, turn.map(|turn| started + turn), watch)?;
        work.spent += started.elapsed();
        let Some(encoded) = encoded else { return Ok(None) };
        if self.place == VisionPlace::Cpu {
            self.pace.took(work.tokens, work.spent);
        }
        on_host(encoded).map(Some)
    }

    /// About how long an image of `tokens` takes where the tower runs on the CPU, by the last one it encoded here; `None`
    /// on a GPU, where it is a second or two.
    pub fn seconds(&self, tokens: usize) -> Option<f64> {
        (self.place == VisionPlace::Cpu).then(|| self.pace.seconds(tokens))
    }
}

/// How long a tower's images take on this CPU: by [`cpu_seconds`], and how many times that its last one took. The scripts
/// refuse no call with one image by it, so that a time measured while the machine was busy is measured again.
pub(crate) struct Pace(Mutex<f64>);

impl Default for Pace {
    fn default() -> Pace {
        Pace(Mutex::new(1.0))
    }
}

impl Pace {
    /// That of a tower which does `times` the work of Qwen4's, until its first image is measured.
    pub(crate) fn of(times: f64) -> Pace {
        Pace(Mutex::new(times))
    }

    /// An image of `tokens` took `spent`. A small one's time is mostly not the tower's blocks: it says only that a large
    /// one's is no longer than by that.
    pub(crate) fn took(&self, tokens: usize, spent: Duration) {
        let mut pace = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let measured = spent.as_secs_f64() / cpu_seconds(tokens.max(1));
        *pace = if tokens >= PACE_TOKENS {
            measured
        } else {
            pace.min(measured)
        };
    }

    /// About how long one of `tokens` takes.
    pub(crate) fn seconds(&self, tokens: usize) -> f64 {
        cpu_seconds(tokens) * *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The least image (of 640 by 480) whose time tells how long others take.
const PACE_TOKENS: usize = 300;

/// The seconds an image of `tokens` took on the reference box's CPU (plans/archive/Qwen4-Local.md §8: 2 for 300 tokens, 7 for
/// 1,000, 26 for 2,040).
fn cpu_seconds(tokens: usize) -> f64 {
    let n = tokens as f64;
    5.3e-3 * n + 3.6e-6 * n * n
}

fn on_host(image: EncodedImage) -> Result<EncodedImage> {
    let embeds = image
        .embeds
        .to_device(&Device::Cpu)
        .op(OP, &[("embeds", &image.embeds)])?;
    EncodedImage::laid_out(image.hash, image.layout, embeds)
}

fn open(device: &str) -> Result<Device> {
    let kind = moqui_ml_meta::device::DeviceKind::parse(device).map_err(|e| Error::Device(e.to_string()))?;
    crate::device::device(kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pace_is_that_of_the_last_large_image_and_no_slower_than_a_small_one() {
        let pace = Pace::of(4.0);
        let near = |seconds: f64, times: f64| (seconds / cpu_seconds(1000) - times).abs() < 1e-3;
        assert!(near(pace.seconds(1000), 4.0));
        pace.took(1000, Duration::from_secs_f64(cpu_seconds(1000) * 50.0));
        assert!(near(pace.seconds(1000), 50.0));
        // a small one which took longer for its size says nothing, a faster one does
        pace.took(100, Duration::from_secs_f64(cpu_seconds(100) * 90.0));
        assert!(near(pace.seconds(1000), 50.0));
        pace.took(100, Duration::from_secs_f64(cpu_seconds(100) * 3.0));
        assert!(near(pace.seconds(1000), 3.0));
        pace.took(1000, Duration::from_secs_f64(cpu_seconds(1000) * 1.5));
        assert!(near(pace.seconds(1000), 1.5));
    }
}
