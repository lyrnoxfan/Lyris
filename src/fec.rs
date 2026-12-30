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
use reed_solomon_erasure::galois_8::ReedSolomon;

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
struct Codec(Option<ReedSolomon>);

impl Codec {
    fn get(&mut self, k: usize, p: usize) -> Result<&ReedSolomon> {
        if self
            .0
            .as_ref()
            .is_none_or(|rs| rs.data_shard_count() != k || rs.parity_shard_count() != p)
        {
            self.0 = Some(ReedSolomon::new(k, p).map_err(anyhow::Error::msg)?);
        }
        Ok(self.0.as_ref().expect("codec initialized"))
    }
}
