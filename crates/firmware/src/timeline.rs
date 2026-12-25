//! Recent VBUS readings and power agreements on every port.

use heapless::Vec;
use iasis_protocol::{self as protocol, Malformed, PowerSample};

pub const INTERVAL_MS: u64 = 10;
/// 250 ms of history fits a single management transfer even at the largest encoding.
const SAMPLES: usize = 25;

#[derive(Default)]
pub struct Timeline {
    samples: Vec<PowerSample, SAMPLES>,
}

impl Timeline {
    pub fn push(&mut self, sample: PowerSample) {
        if self.samples.is_full() {
            self.samples.remove(0);
        }
        let _ = self.samples.push(sample);
    }

    /// Fill a reply to [`protocol::GET_TIMELINE`].
    pub fn reply<'a>(&self, boot: u32, buffer: &'a mut [u8]) -> Result<&'a [u8], Malformed> {
        let samples = self.samples.as_slice();
        protocol::encode(&protocol::Timeline { boot, samples }, buffer)
    }
}
