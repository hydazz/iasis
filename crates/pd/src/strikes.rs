//! A sliding window for repeated port failures.

pub const STRIKES: usize = 3;
pub const WINDOW_MS: u64 = 30_000;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Strikes([Option<u64>; STRIKES - 1]);

impl Strikes {
    /// Returns true on the third failure within the window and clears the history.
    pub fn strike(&mut self, now_ms: u64) -> bool {
        if let Some(first) = self.0[0]
            && now_ms.saturating_sub(first) <= WINDOW_MS
        {
            *self = Self::default();
            return true;
        }
        self.0.rotate_left(1);
        self.0[STRIKES - 2] = Some(now_ms);
        false
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_failures_within_thirty_seconds_hold_the_port_off() {
        let cases: [(&[u64], &[bool]); 5] = [
            (&[0, 10_000, 30_000], &[false, false, true]),
            (&[0, 10_000, 30_001], &[false, false, false]),
            (&[0, 25_000, 50_000, 75_000], &[false; 4]),
            (&[0, 25_000, 35_000, 40_000], &[false, false, false, true]),
            (
                &[0, 1000, 2000, 3000, 4000, 5000],
                &[false, false, true, false, false, true],
            ),
        ];
        for (times, held) in cases {
            let mut strikes = Strikes::default();
            let got = times.iter().map(|&at| strikes.strike(at));
            assert!(got.eq(held.iter().copied()), "{times:?}");
        }
    }
}
