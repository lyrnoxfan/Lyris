//! Per-QUIC-connection, per-direction DATAGRAM codec. Never feed a reliable stream
//! through it. A source is usable immediately, even if no repair ever arrives.
//! See docs/fec.md for the interoperability rules.
mod decoder;
mod encoder;
mod settings;

pub use decoder::Decoder;
pub use encoder::Encoder;
pub use settings::{Congestion, Custom, Mode, Settings};

use anyhow::Result;
use reed_solomon_turbo::ReedSolomon;

const RAW: u8 = 0;
const SOURCE: u8 = 1;
const REPAIR: u8 = 2;
const MAX_DATA: u8 = 16;
const MAX_PACKET: usize = 2048;
const MAX_MESSAGE: usize = u16::MAX as usize;
const GROUP_HEADER: usize = 12;
const FRAGMENT_HEADER: usize = 12;

/// Reuse the hot code matrix without an unbounded cache keyed by peer input.
#[derive(Default)]
struct Codec {
    matrix: Option<ReedSolomon>,
    patterns: Vec<u32>,
}

impl Codec {
    fn get(&mut self, k: usize, p: usize, erasures: u32) -> Result<&ReedSolomon> {
        // The backend memoizes distinct recovery plans. Never let peer-selected
        // loss masks retain an unbounded number of plans, even for k=16.
        let rebuild = self
            .matrix
            .as_ref()
            .is_none_or(|rs| rs.data_shards() != k || rs.parity_shards() != p)
            || (self.patterns.len() >= 32 && !self.patterns.contains(&erasures));
        if rebuild {
            self.matrix = Some(ReedSolomon::new(k, p)?.with_max_threads(1));
            self.patterns.clear();
        }
        if erasures != 0 && !self.patterns.contains(&erasures) {
            self.patterns.push(erasures);
        }
        Ok(self.matrix.as_ref().expect("codec initialized"))
    }
}
