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

    fn run(times: &[u64]) -> [bool; 8] {
        let mut strikes = Strikes::default();
        let mut held = [false; 8];
        for (slot, &at) in held.iter_mut().zip(times) {
            *slot = strikes.strike(at);
        }
        held
    }

    #[test]
    fn three_failures_within_thirty_seconds_hold_the_port_off() {
        assert_eq!(run(&[0, 10_000, 30_000])[..3], [false, false, true]);
        assert_eq!(run(&[0, 10_000, 30_001])[..3], [false, false, false]);
        assert_eq!(run(&[0, 25_000, 50_000, 75_000])[..4], [false; 4]);
        assert_eq!(
            run(&[0, 25_000, 35_000, 40_000])[..4],
            [false, false, false, true]
        );
        assert_eq!(
            run(&[0, 1000, 2000, 3000, 4000, 5000])[..6],
            [false, false, true, false, false, true]
        );
    }
}
