//! Direct thermistor dividers and the RP2354 die sensor.

/// The direct divider excitation is also the RP ADC reference.
pub fn adc_ratio_ppm(raw: u16) -> Option<u32> {
    (1..4095)
        .contains(&raw)
        .then(|| u32::from(raw) * 1_000_000 / 4095)
}

pub fn rp_die_mc(raw: u16) -> i32 {
    let uv = i64::from(raw) * 3_300_000 / 4096;
    (27_000 - (uv - 706_000) * 1000 / 1721) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_dividers_reject_rails_and_scale_to_the_excitation() {
        assert_eq!(adc_ratio_ppm(0), None);
        assert_eq!(adc_ratio_ppm(4095), None);
        assert_eq!(adc_ratio_ppm(1365), Some(333333));
    }

    #[test]
    fn die_temperature_uses_the_rp2354_slope() {
        // RP2350 datasheet example at nominal 3.3 V.
        assert!((rp_die_mc(891) - 20100).abs() < 100);
    }
}
