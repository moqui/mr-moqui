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

//! A LoRa packet's time on air, and the size of a MeshCore text packet (plans/archive/Chat-Mesh.md §4.4, CM4): what the
//! server's airtime budget is estimated from when the radio does not count its own airtime (stats need protocol v8).
//!
//! - **The formula** is Semtech's (SX1276/77/78/79 datasheet rev. 7, §4.1.1.7 "Time on air"; AN1200.13 "LoRa Modem
//!   Designer's Guide"): a symbol is `2^SF / BW`; the preamble is `n + 4.25` symbols; the payload is
//!   `8 + max(ceil((8·PL − 4·SF + 28 + 16·CRC − 20·IH) / (4·(SF − 2·DE))) · (CR + 4), 0)` symbols, with `IH` 1 for an
//!   implicit header and `DE` 1 for low data rate optimisation.
//! - **MeshCore's radio settings**: a 16-symbol preamble, an explicit header and a CRC (its RadioLib set-up); low data
//!   rate optimisation as RadioLib turns it on by itself, when a symbol lasts 16 ms or more (SF11 and SF12 at 125 kHz,
//!   SF10 and up at 62.5 kHz). The region preset (frequency, bandwidth, spreading factor, coding rate) is the radio's
//!   own, from its self info. To be checked on a radio (CM0).
//! - **A MeshCore text packet** ([`direct_text_bytes`], [`channel_text_bytes`]): a 1-byte header and a 1-byte path
//!   length, then the path (a byte a hop: none for a flood from its sender, the route for a direct send), then the
//!   payload: the destination and source hashes (1 byte each; a channel's hash alone), a 2-byte MAC and the AES-128
//!   ciphertext of a 4-byte timestamp, a flags byte and the text, padded to 16-byte blocks. The text is what the radio
//!   sends: for a channel its own name, `: ` and the text. The repeaters' sends of a flood are their airtime, not this
//!   radio's.

use std::time::Duration;

/// A LoRa radio's modulation settings, as far as time on air goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoraPreset {
    /// 5 to 12.
    pub spreading_factor: u8,
    pub bandwidth_hz: u32,
    /// The coding rate's denominator, 5 to 8 (4/5 to 4/8), as MeshCore reports it; 1 to 4 is read as 4/5 to 4/8.
    pub coding_rate: u8,
    /// Preamble symbols.
    pub preamble: u16,
    pub explicit_header: bool,
    pub crc: bool,
    /// Low data rate optimisation; `None` as RadioLib does it, on when a symbol lasts 16 ms or more.
    pub low_data_rate: Option<bool>,
}

/// MeshCore's preamble length (its RadioLib set-up of the SX126x and SX127x).
pub const MESHCORE_PREAMBLE: u16 = 16;
/// A symbol at or past this many microseconds turns low data rate optimisation on (RadioLib's automatic rule).
const LDRO_SYMBOL_US: f64 = 16_000.0;

impl LoraPreset {
    /// A MeshCore radio's preset: its spreading factor, bandwidth and coding rate, with MeshCore's preamble, an
    /// explicit header and a CRC.
    pub fn meshcore(spreading_factor: u8, bandwidth_hz: u32, coding_rate: u8) -> LoraPreset {
        LoraPreset {
            spreading_factor,
            bandwidth_hz,
            coding_rate,
            preamble: MESHCORE_PREAMBLE,
            explicit_header: true,
            crc: true,
            low_data_rate: None,
        }
    }

    /// A symbol's length in microseconds (0 for a preset with no bandwidth).
    pub fn symbol_us(&self) -> f64 {
        if self.bandwidth_hz == 0 {
            return 0.0;
        }
        f64::from(1u32 << self.spreading_factor.clamp(5, 12)) * 1_000_000.0 / f64::from(self.bandwidth_hz)
    }

    fn low_data_rate_on(&self) -> bool {
        self.low_data_rate.unwrap_or_else(|| self.symbol_us() >= LDRO_SYMBOL_US)
    }

    /// The coding rate as the formula's `CR`, 1 (4/5) to 4 (4/8).
    fn cr(&self) -> i64 {
        let rate = i64::from(self.coding_rate);
        if rate >= 5 {
            (rate - 4).clamp(1, 4)
        } else {
            rate.clamp(1, 4)
        }
    }

    /// The time on air of a packet of `payload_bytes` (the LoRa payload: everything after the PHY header).
    pub fn time_on_air(&self, payload_bytes: usize) -> Duration {
        let symbol = self.symbol_us();
        let sf = i64::from(self.spreading_factor.clamp(5, 12));
        let bytes = i64::try_from(payload_bytes).unwrap_or(i64::MAX / 16);
        let numerator =
            8 * bytes - 4 * sf + 28 + if self.crc { 16 } else { 0 } - if self.explicit_header { 0 } else { 20 };
        let denominator = 4 * (sf - if self.low_data_rate_on() { 2 } else { 0 });
        let blocks = if numerator > 0 && denominator > 0 {
            (numerator + denominator - 1) / denominator
        } else {
            0
        };
        let payload_symbols = 8 + blocks * (self.cr() + 4);
        let preamble_symbols = f64::from(self.preamble) + 4.25;
        let micros = (preamble_symbols + payload_symbols as f64) * symbol;
        Duration::from_micros(micros.round() as u64)
    }
}

/// A MeshCore packet's header and path length bytes.
const HEADER_BYTES: usize = 2;
/// The bytes before a text packet's ciphertext: two hashes and a MAC for a direct message, one hash and a MAC for a
/// channel's.
const DIRECT_PREFIX: usize = 4;
const CHANNEL_PREFIX: usize = 3;
/// The ciphertext's timestamp and flags bytes, before the text.
const INNER_HEADER: usize = 5;
/// The AES block the ciphertext is padded to.
const BLOCK: usize = 16;

fn padded(bytes: usize) -> usize {
    bytes.div_ceil(BLOCK) * BLOCK
}

/// The bytes on air of a MeshCore direct text message of `text_bytes`, sent along a path of `hops` (0 for a flood).
pub fn direct_text_bytes(text_bytes: usize, hops: usize) -> usize {
    HEADER_BYTES + hops + DIRECT_PREFIX + padded(INNER_HEADER + text_bytes)
}

/// The bytes on air of a MeshCore channel message whose text, as the radio sends it (`name: text`), is `text_bytes`.
pub fn channel_text_bytes(text_bytes: usize) -> usize {
    HEADER_BYTES + CHANNEL_PREFIX + padded(INNER_HEADER + text_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LoRaWAN's preset (8 preamble symbols, explicit header, CRC), as the published examples use.
    fn lorawan(sf: u8) -> LoraPreset {
        LoraPreset {
            preamble: 8,
            ..LoraPreset::meshcore(sf, 125_000, 5)
        }
    }

    #[test]
    fn the_time_on_air_matches_the_published_values() {
        // The Things Network's airtime calculator (avbentem.github.io/airtime-calculator, EU868, from the Semtech
        // formula): a 13-byte packet (an empty LoRaWAN uplink) is 46.3 ms at SF7 and 1155.1 ms at SF12 (low data rate
        // optimisation on); 51 bytes is 102.7 ms at SF7 and 2465.8 ms at SF12
        assert_eq!(lorawan(7).time_on_air(13), Duration::from_micros(46_336));
        assert_eq!(lorawan(12).time_on_air(13), Duration::from_micros(1_155_072));
        assert_eq!(lorawan(7).time_on_air(51), Duration::from_micros(102_656));
        assert_eq!(lorawan(12).time_on_air(51), Duration::from_micros(2_465_792));
        // without the optimisation SF12 packs more bits a symbol: 53 payload symbols for 51 bytes, not 63
        let forced_off = LoraPreset {
            low_data_rate: Some(false),
            ..lorawan(12)
        };
        assert_eq!(forced_off.time_on_air(51), Duration::from_micros(2_138_112));
        // the coding rate as MeshCore gives it (8: 4/8) and as the formula's 4 are the same
        let cr8 = LoraPreset::meshcore(8, 62_500, 8);
        assert_eq!(
            cr8.time_on_air(50),
            LoraPreset { coding_rate: 4, ..cr8 }.time_on_air(50)
        );
    }

    #[test]
    fn low_data_rate_optimisation_is_on_from_a_16_ms_symbol() {
        assert!(!LoraPreset::meshcore(10, 125_000, 5).low_data_rate_on());
        assert!(LoraPreset::meshcore(11, 125_000, 5).low_data_rate_on());
        assert!(LoraPreset::meshcore(10, 62_500, 5).low_data_rate_on());
        assert!(!LoraPreset::meshcore(9, 62_500, 5).low_data_rate_on());
    }

    #[test]
    fn a_meshcore_text_packet_counts_its_header_hashes_mac_and_padding() {
        // 2 + 4 + 16 (5 + 10 padded)
        assert_eq!(direct_text_bytes(10, 0), 22);
        // 5 + 11 fills one block; one more byte takes another
        assert_eq!(direct_text_bytes(11, 0), 22);
        assert_eq!(direct_text_bytes(12, 2), 40);
        assert_eq!(channel_text_bytes(150), 2 + 3 + 160);
        // MeshCore's EU narrow preset, SF8 at 62.5 kHz and 4/8: a full direct message (184 bytes) is 1.66 s
        assert_eq!(direct_text_bytes(158, 2), 184);
        let full = LoraPreset::meshcore(8, 62_500, 8).time_on_air(184);
        assert_eq!(full, Duration::from_micros(1_655_808));
    }
}
