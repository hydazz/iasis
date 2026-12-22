//! Board thermistors and the RP2354 die sensor.

/// Resistance of an NCU18XH103 every 5 °C from -40 °C, from Murata's [NTC model library]
/// with 10 kΩ at 25 °C.
///
/// [NTC model library]: https://www.murata.com/en-us/tool/data/librarydata/library-ltspice
const OHMS: [u32; 34] = [
    196_459, 149_168, 114_303, 88_351, 68_859, 54_091, 42_810, 34_124, 27_387, 22_124, 17_984,
    14_705, 12_094, 10_000, 8_312, 6_944, 5_829, 4_916, 4_164, 3_542, 3_026, 2_595, 2_234, 1_930,
    1_674, 1_456, 1_271, 1_113, 978, 861, 761, 674, 599, 533,
];

/// A thermistor to ground under a 10 kΩ pull-up to the ADC reference.
pub fn adc_ohms(raw: u16) -> Option<u32> {
    let raw = u32::from(raw);
    (10_000 * raw).checked_div(4095 - raw)
}

/// An open or shorted thermistor is outside the table.
pub fn thermistor_mc(ohms: u32) -> Option<i32> {
    let index = OHMS
        .windows(2)
        .position(|step| (step[1]..=step[0]).contains(&ohms))?;
    let (cold, hot) = (OHMS[index], OHMS[index + 1]);
    Some(-40_000 + index as i32 * 5000 + ((cold - ohms) * 5000 / (cold - hot)) as i32)
}

pub fn rp_die_mc(raw: u16) -> i32 {
    let uv = i64::from(raw) * 3_300_000 / 4096;
    (27_000 - (uv - 706_000) * 1000 / 1721) as i32
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;

    #[test]
    fn thermistors_follow_the_library_model() {
        let model = |celsius: f64| {
            let k = (celsius + 273.15).recip();
            -13.4216650868196
                + k * (4776.99089973359 + k * (-263775.610373273 + k * 9623280.8300004))
        };
        for mc in (-39_900..125_000).step_by(100) {
            let ohms = 10_000.0 * (model(f64::from(mc) / 1000.0) - model(25.0)).exp();
            let error = thermistor_mc(ohms.round() as u32).unwrap() - mc;
            assert!(error.abs() < 200, "{mc}: {error}");
        }
    }

    #[test]
    fn thermistors_follow_the_datasheet() {
        // Rated resistance, B25/50 of 3380 K and the reference B25/100 of 3455 K.
        for (ohms, celsius) in [(10_000, 25), (4_161, 50), (974, 100)] {
            let mc = thermistor_mc(ohms).unwrap();
            assert!((mc - celsius * 1000).abs() < 200, "{ohms} ohms: {mc}");
        }
    }

    #[test]
    fn open_and_shorted_thermistors_have_no_temperature() {
        let read = |raw| adc_ohms(raw).and_then(thermistor_mc);
        for raw in [0, 20, 4075, 4095] {
            assert_eq!(read(raw), None);
        }
        assert!((read(2048).unwrap() - 25_000).abs() < 50);
    }

    #[test]
    fn die_temperature_uses_the_rp2354_slope() {
        // RP2350 datasheet example at nominal 3.3 V.
        assert!((rp_die_mc(891) - 20100).abs() < 100);
    }
}
