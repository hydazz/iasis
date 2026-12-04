//! PD messages as log text.

use core::fmt;

use iasis_pd::apple;
use iasis_protocol::{DebugActions, Milli};

/// Power objects in hex, then the voltage and current of each fixed supply.
pub struct Pdos<'a>(pub &'a [u32]);

impl fmt::Display for Pdos<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        hex(f, self.0)?;
        let mut before = ":";
        for &pdo in self.0.iter().filter(|pdo| **pdo != 0 && **pdo >> 30 == 0) {
            let (volts, amps) = (Milli((pdo >> 10 & 0x3ff) * 50), Milli((pdo & 0x3ff) * 10));
            write!(f, "{before} {volts}V/{amps}A")?;
            before = "";
        }
        Ok(())
    }
}

fn hex(f: &mut fmt::Formatter<'_>, objects: &[u32]) -> fmt::Result {
    let mut before = "[";
    for object in objects {
        write!(f, "{before}{object:08x}")?;
        before = " ";
    }
    f.write_str("]")
}

/// Decode power data and known Apple debug operations. Other payloads can identify a device.
pub struct Message<'a> {
    pub debug: bool,
    pub header: u16,
    pub body: &'a [u8],
}

impl Message<'_> {
    fn name(&self) -> Option<&'static str> {
        let kind = usize::from(self.header & 0x1f);
        let names: &[&str] = match (self.header & 0x8000 != 0, (self.header >> 12) & 7) {
            (true, _) => &[],
            (false, 0) => &CONTROL,
            (false, _) => &DATA,
        };
        names.get(kind).copied().filter(|name| !name.is_empty())
    }
}

impl fmt::Display for Message<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = self.header & 0x1f;
        match (self.name(), self.header & 0x8000 != 0) {
            (Some(name), _) => f.write_str(name)?,
            (None, true) => write!(f, "extended message {kind}")?,
            (None, false) => write!(f, "message {kind}")?,
        }
        write!(f, " id {}", (self.header >> 9) & 7)?;
        let (chunks, tail) = self.body.as_chunks::<4>();
        let count = usize::from((self.header >> 12) & 7);
        let data =
            self.header & 0x8000 == 0 && count != 0 && chunks.len() == count && tail.is_empty();
        if data && (matches!(kind, 1..=4) || (self.debug && kind == 15)) {
            let objects: heapless::Vec<u32, 7> =
                chunks.iter().copied().map(u32::from_le_bytes).collect();
            let objects = objects.as_slice();
            if kind != 15 {
                return power_data(f, kind, objects);
            }
            for (payload, name) in [
                (apple::PROBE.as_slice(), "probe"),
                (&apple::ACTION_LIST, "Get Action List"),
                (&apple::DFU, "DFU"),
                (&apple::REBOOT, "reboot"),
                (&apple::MAP_DEBUG_USB, "map Debug USB"),
                (&apple::UNMAP_DEBUG_USB, "unmap Debug USB"),
            ] {
                if objects == payload {
                    return write!(f, " Apple {name}");
                }
            }
            if let Some(list) = apple::actions(objects) {
                return write!(f, " Apple action list [{}]", DebugActions::Listed(list));
            }
            if let Some(pins) = apple::pin_actions(objects) {
                return write!(f, " Apple Perform Action reply, pin sets {pins:04x?}");
            }
        }
        match chunks.len() {
            0 => Ok(()),
            1 => f.write_str(" (1 object)"),
            count => write!(f, " ({count} objects)"),
        }
    }
}

fn power_data(f: &mut fmt::Formatter<'_>, kind: u16, objects: &[u32]) -> fmt::Result {
    f.write_str(" ")?;
    match (kind, objects[0]) {
        (1 | 4, _) => write!(f, "{}", Pdos(objects)),
        (2, request) => {
            hex(f, objects)?;
            write!(
                f,
                ": PDO {}, {} A, maximum {} A{}",
                request >> 28,
                Milli((request >> 10 & 0x3ff) * 10),
                Milli((request & 0x3ff) * 10),
                if request & 1 << 26 != 0 {
                    ", capability mismatch"
                } else {
                    ""
                }
            )
        }
        _ => hex(f, objects),
    }
}

const CONTROL: [&str; 25] = [
    "",
    "GoodCRC",
    "GotoMin",
    "Accept",
    "Reject",
    "Ping",
    "PS_RDY",
    "Get_Source_Cap",
    "Get_Sink_Cap",
    "DR_Swap",
    "PR_Swap",
    "VCONN_Swap",
    "Wait",
    "Soft_Reset",
    "Data_Reset",
    "Data_Reset_Complete",
    "Not_Supported",
    "Get_Source_Cap_Extended",
    "Get_Status",
    "FR_Swap",
    "Get_PPS_Status",
    "Get_Country_Codes",
    "Get_Sink_Cap_Extended",
    "Get_Source_Info",
    "Get_Revision",
];

const DATA: [&str; 16] = [
    "",
    "Source_Capabilities",
    "Request",
    "BIST",
    "Sink_Capabilities",
    "Battery_Status",
    "Alert",
    "Get_Country_Info",
    "Enter_USB",
    "EPR_Request",
    "EPR_Mode",
    "Source_Info",
    "Revision",
    "",
    "",
    "Vendor_Defined",
];

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use iasis_protocol::LOG_ENTRY_MAX;
    use std::string::{String, ToString};

    fn message(kind: u16, objects: &[u32], extended: bool, debug: bool) -> String {
        let count = objects.len() as u16;
        let header = kind | 3 << 9 | count << 12 | u16::from(extended) << 15;
        let body: std::vec::Vec<_> = objects.iter().flat_map(|o| o.to_le_bytes()).collect();
        Message {
            debug,
            header,
            body: &body,
        }
        .to_string()
    }

    /// A Get Action List reply with 12 actions.
    const LONGEST_LIST: [u32; 7] = [
        0x05ac_8050,
        0x4606_0606,
        0x0106_0105,
        0x0303_0803,
        0x0809_0103,
        0x0102_0304,
        0x0506_0708,
    ];
    const PIN_REPLY: [u32; 5] = [0x05ac_8052, 0x910c_0000, 0x4606_0000, 0, 0];

    #[test]
    fn power_data_and_apple_debug_are_decoded_and_other_payloads_stay_out() {
        // 5 V / 3 A, 20 V / 3.25 A and a PPS object.
        let offers = message(1, &[0x0801_912c, 0x0006_4145, 0xc1a4_2132], false, false);
        assert!(offers.ends_with("]: 5.00V/3.00A 20.00V/3.25A"), "{offers}");
        let request = message(2, &[0x2404_b0a0], false, false);
        assert!(
            request.ends_with(": PDO 2, 3.00 A, maximum 1.60 A, capability mismatch"),
            "{request}"
        );
        let list = message(15, &LONGEST_LIST[..3], false, true);
        assert!(list.ends_with("[4606 0606 0106 0105]"), "{list}");
        assert!(message(15, &PIN_REPLY, false, true).contains("4606"));
        // Outside SOP Debug the same words belong to another protocol.
        for words in [&LONGEST_LIST[..3], &PIN_REPLY] {
            assert!(!message(15, words, false, false).contains("4606"));
        }
        // Other payloads can identify a device.
        for extended in [false, true] {
            for debug in [false, true] {
                for kind in (0..32).filter(|kind| extended || !matches!(kind, 1..=4)) {
                    let text = message(kind, &[0x1234_5678; 7], extended, debug);
                    assert!(!text.contains("12345678"), "{text}");
                }
            }
        }
    }

    #[test]
    fn every_message_fits_a_log_entry_with_its_port_and_result() {
        // Only decoded voltages or a decoded request can be cut short. The objects always
        // fit.
        let prefix = "18446744073709551615 I port 5: TX SOP Debug ";
        let suffix = ", result unknown, Hard Reset received\n";
        let contents: [&[u32]; 4] = [&[0x0006_41f4; 7], &apple::DFU, &LONGEST_LIST, &PIN_REPLY];
        for extended in [false, true] {
            for debug in [false, true] {
                for kind in 0..32 {
                    for objects in contents {
                        let text = message(kind, objects, extended, debug);
                        let (shown, _) = text.split_once("]: ").unwrap_or((&text, ""));
                        assert!(
                            prefix.len() + shown.len() + suffix.len() <= LOG_ENTRY_MAX,
                            "{text}"
                        );
                    }
                }
            }
        }
    }
}
