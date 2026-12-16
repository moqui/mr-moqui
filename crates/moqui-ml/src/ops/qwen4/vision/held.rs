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

use sha2::{Digest, Sha256};

use super::prepare::{prepare, ImageLimits, Prepared};
use super::tower::{Tower, TowerOptions};
use super::{Body, EncodedImage};
use crate::error::{Error, OpContext, Result};
use crate::ops::qwen4::placement::{image_work, VisionPlace};
use crate::tensor::{DType, Device};

const OP: &str = "qwen4.vision";

/// The images whose names are remembered, so a conversation's earlier ones are not decoded again at each turn.
const REMEMBERED: usize = 512;

/// An image's identity and grid, by the SHA-256 of its bytes.
type Named = ([u8; 32], ([u8; 32], (usize, usize)));

/// The tower of a model, at its place.
pub struct Vision {
    place: VisionPlace,
    path: PathBuf,
    limits: ImageLimits,
    /// Loaded with the model where it is kept on a GPU, else at the first image.
    tower: OnceLock<Tower>,
    loading: Mutex<()>,
    named: Mutex<VecDeque<Named>>,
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

    /// The image `bytes` encoded, from its pixels where [`Self::name`] gave them. Its embeddings are in the host's
    /// memory, whatever the tower's place: a prompt's piece takes its part of them to the GPU, within the decoder's
    /// working area. `make_room` frees that many bytes of a GPU ([`super::super::Qwen4::make_room`]), for a tower that
    /// is copied there.
    pub fn encode(
        &self,
        bytes: &[u8],
        prepared: Option<Prepared>,
        make_room: &mut dyn FnMut(&Device, u64) -> Result<()>,
    ) -> Result<EncodedImage> {
        let prepared = match prepared {
            Some(prepared) => prepared,
            None => prepare(bytes, &self.limits)?,
        };
        let tower = self.tower()?;
        let encoded = match &self.place {
            VisionPlace::Kept(_) | VisionPlace::Cpu => tower.encode(&prepared)?,
            VisionPlace::Copied { device, .. } => {
                let device = open(device)?;
                make_room(
                    &device,
                    tower.bytes() + image_work(prepared.tokens(), device.is_vulkan()),
                )?;
                tower.copied_to(&device)?.encode(&prepared)?
            }
        };
        let embeds = encoded
            .embeds
            .to_device(&Device::Cpu)
            .op(OP, &[("embeds", &encoded.embeds)])?;
        EncodedImage::new(encoded.hash, encoded.grid, embeds)
    }
}

fn open(device: &str) -> Result<Device> {
    let kind = moqui_ml_meta::device::DeviceKind::parse(device).map_err(|e| Error::Device(e.to_string()))?;
    crate::device::device(kind)
}
