//! PD messages as log text.

use core::fmt;

use iasis_protocol::Milli;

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

/// Shows the objects of power messages only. Vendor and extended messages can identify a
/// device, so they give just their type and size.
pub struct Message<'a> {
    pub header: u16,
    pub body: &'a [u8],
}

impl Message<'_> {
    /// A control message has no objects, and its type numbers have other meanings.
    fn power(&self) -> bool {
        self.header & 0x8000 == 0
            && (self.header >> 12) & 7 != 0
            && matches!(self.header & 0x1f, 1..=4)
    }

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
        let (chunks, _) = self.body.as_chunks::<4>();
        if !self.power() {
            return match chunks.len() {
                0 => Ok(()),
                1 => f.write_str(" (1 object)"),
                count => write!(f, " ({count} objects)"),
            };
        }
        let mut objects = [0; 7];
        let count = chunks.len().min(objects.len());
        for (object, chunk) in objects.iter_mut().zip(chunks) {
            *object = u32::from_le_bytes(*chunk);
        }
        f.write_str(" ")?;
        match (kind, objects[0]) {
            (1 | 4, _) => write!(f, "{}", Pdos(&objects[..count])),
            (2, request) => {
                hex(f, &objects[..count])?;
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
            _ => hex(f, &objects[..count]),
        }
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
    use std::string::ToString;

    fn message(kind: u16, objects: &[u32], extended: bool) -> std::string::String {
        let count = objects.len() as u16;
        let header = kind | 3 << 9 | count << 12 | u16::from(extended) << 15;
        let body: std::vec::Vec<_> = objects.iter().flat_map(|o| o.to_le_bytes()).collect();
        Message {
            header,
            body: &body,
        }
        .to_string()
    }

    fn text(kind: u16, objects: usize, extended: bool) -> std::string::String {
        message(kind, &[0x1234_5678; 7][..objects], extended)
    }

    #[test]
    fn power_objects_are_shown_and_other_contents_are_not() {
        assert_eq!(text(6, 0, false), "PS_RDY id 3");
        assert_eq!(text(3, 0, false), "Accept id 3");
        // 5 V / 3 A, 20 V / 3.25 A and a PPS object.
        let offers = [0x0801_912c, 0x0006_4145, 0xc1a4_2132];
        assert_eq!(
            message(1, &offers, false),
            "Source_Capabilities id 3 [0801912c 00064145 c1a42132]: 5.00V/3.00A 20.00V/3.25A"
        );
        assert_eq!(
            message(2, &[0x2404_b0a0], false),
            "Request id 3 [2404b0a0]: PDO 2, 3.00 A, maximum 1.60 A, capability mismatch"
        );
        assert_eq!(text(3, 1, false), "BIST id 3 [12345678]");
        assert_eq!(text(15, 4, false), "Vendor_Defined id 3 (4 objects)");
        assert_eq!(text(6, 1, false), "Alert id 3 (1 object)");
        assert_eq!(text(13, 1, false), "message 13 id 3 (1 object)");
        assert_eq!(text(25, 0, false), "message 25 id 3");
        // An extended message's type numbers have other meanings.
        for kind in [1, 2, 4] {
            let text = text(kind, 2, true);
            assert_eq!(
                text,
                std::format!("extended message {kind} id 3 (2 objects)")
            );
        }
        for kind in (0..32).filter(|kind| !matches!(kind, 1..=4)) {
            assert!(!text(kind, 7, false).contains("12345678"));
        }
    }

    #[test]
    fn the_longest_message_fits_an_entry_with_its_port() {
        // Only a list of voltages can be cut short. The objects always fit.
        let prefix = "999999999999 I port 5: RX SOP Debug ";
        let objects = [0x0006_41f4; 7];
        for kind in 0..32 {
            let text = message(kind, &objects, false);
            let (shown, _) = text.split_once("]: ").unwrap_or((&text, ""));
            assert!(prefix.len() + shown.len() < iasis_protocol::LOG_ENTRY_MAX);
        }
    }
}
