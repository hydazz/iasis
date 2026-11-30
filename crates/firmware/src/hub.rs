//! USB7206C register access follows section 4 of Microchip
//! [AN2935](https://ww1.microchip.com/downloads/aemDocuments/documents/UNG/ApplicationNotes/ApplicationNotes/AN2935-Configuration-of-USB7206-USB7206C-USB7216-USB7216C-USB7252-USB7252C-00002935.pdf).

use core::fmt;

use iasis_protocol::{Link, PORT_COUNT};

pub const ADDRESS: u8 = 0x2d;
/// USB2_HUB_NRD, indexed by physical port. The RP2354B is on port 6.
pub const USB2_NON_REMOVABLE: u32 = 0xbf80_3009;
pub const MANAGEMENT_PORT: u8 = 1 << 6;
/// H_MAXP_S and HC_MAXP_S, the USB 2 configuration and hub descriptor currents.
pub const USB2_MAX_POWER: u32 = 0xbf80_300c;
pub const USB2_CONTROLLER_CURRENT: u32 = 0xbf80_300e;
/// USB3_HUB_MAX_POWER, the SuperSpeed configuration's bMaxPower byte.
pub const USB3_MAX_POWER: u32 = 0xbfd2_e560;
/// USB2_DN_SPEED41 and USB2_DN_SPEED75 use 2 bits per physical port.
pub const USB2_SPEEDS: u32 = 0xbf80_3195;
/// USB30_HUB_DN_SPEED_IND1 and IND2, laid out the same way.
pub const USB3_SPEEDS: u32 = 0xbf80_3852;
/// USB2_LINK_STATE1 and USB2_LINK_STATE2 use 2 bits per physical port. Port 0 is upstream.
pub const USB2_LINK_STATES: u32 = 0xbf80_3100;
/// USB2_HUB_STAT, USB2_DN_SPEED41, USB2_DN_SPEED75 and USB2_SUSP_IND.
pub const USB2_STATUS: u32 = 0xbf80_3194;
/// USB30_HUB_STAT, followed by the 2 bytes at [`USB3_SPEEDS`]. Only its host bit is used.
pub const USB3_STATUS: u32 = 0xbf80_3851;
/// The low byte of RUNTIME_FLAGS.
pub const RUNTIME_FLAGS: u32 = 0xbfd2_3400;
/// Keeps the slave interface clocked while the upstream port is suspended.
pub const BYPASS_MCU_SUSPEND: u8 = 0x40;
/// I2S_FEAT_SEL defaults to USB audio. Write zero because Iasis has no I²S hardware.
pub const I2S_FEATURES: u32 = 0xbfd2_3412;
pub const ACCESS: [u8; 3] = [0x99, 0x37, 0x00];
/// USB Attach with SMBus Runtime Access.
pub const ATTACH: [u8; 3] = [0xaa, 0x56, 0x00];
/// Where a read leaves its count byte and data in the hub's memory.
pub const RESULT: [u8; 2] = [0x00, 0x06];

pub fn read_block(register: u32, count: u8) -> [u8; 9] {
    let a = register.to_be_bytes();
    [0x00, 0x00, 0x06, 0x01, count, a[0], a[1], a[2], a[3]]
}

pub fn write_block(register: u32, value: u8) -> [u8; 10] {
    let a = register.to_be_bytes();
    [0x00, 0x00, 0x07, 0x00, 0x01, a[0], a[1], a[2], a[3], value]
}

/// Any nonzero speed field indicates a link. A port can also report USB 2 alongside
/// SuperSpeed.
pub fn links(usb2: [u8; 2], usb3: [u8; 2]) -> [Link; PORT_COUNT] {
    let field = |pair: [u8; 2], port: usize| (u16::from_le_bytes(pair) >> (port * 2)) & 3;
    core::array::from_fn(|port| {
        if field(usb3, port) != 0 {
            Link::Usb3
        } else if field(usb2, port) != 0 {
            Link::Usb2
        } else {
            Link::Down
        }
    })
}

/// What the status registers held when they were read.
#[derive(Clone, Copy)]
pub struct State {
    pub links: [u8; 2],
    pub usb2: [u8; 4],
    pub usb3: [u8; 3],
}

pub struct Usb2(pub State);
pub struct Usb3(pub State);

fn field(pair: [u8; 2], at: usize) -> usize {
    (usize::from(u16::from_le_bytes(pair)) >> at) & 3
}

fn detected(status: u8) -> &'static str {
    if status & 1 != 0 { "host" } else { "no host" }
}

impl fmt::Display for Usb2 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [status, speed41, speed75, suspended] = self.0.usb2;
        write!(
            f,
            "{}, {}, upstream L{}, connected",
            detected(status),
            if suspended & 1 != 0 {
                "inactive"
            } else {
                "active"
            },
            field(self.0.links, 0)
        )?;
        if status & 0x7e == 0 {
            f.write_str(" none")?;
        }
        for port in 1..=6 {
            if status & (1 << port) != 0 {
                let speed = ["-", "LS", "FS", "HS"][field([speed41, speed75], (port - 1) * 2)];
                write!(f, " {port}:{speed}/L{}", field(self.0.links, port * 2))?;
            }
        }
        Ok(())
    }
}

impl fmt::Display for Usb3 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [status, low, high] = self.0.usb3;
        write!(f, "{}, linked", detected(status))?;
        if [low, high] == [0; 2] {
            f.write_str(" none")?;
        }
        for port in 1..=PORT_COUNT {
            let speed = field([low, high], (port - 1) * 2);
            if speed != 0 {
                write!(f, " {port}:{}", ["", "5G", "10G", "20G"][speed])?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use std::string::ToString;

    #[test]
    fn command_blocks_match_the_application_note() {
        // AN2935 example 4-2 reads the product ID.
        assert_eq!(
            read_block(0xbf80_3002, 2),
            [0x00, 0x00, 0x06, 0x01, 0x02, 0xbf, 0x80, 0x30, 0x02]
        );
        // AN2935 example 4-1, shortened to the low byte of the vendor ID.
        assert_eq!(
            write_block(0xbf80_3000, 0x34),
            [0x00, 0x00, 0x07, 0x00, 0x01, 0xbf, 0x80, 0x30, 0x00, 0x34]
        );
    }

    #[test]
    fn a_state_shows_connected_ports_and_names_both_sides() {
        // Ports 3 and 6 are connected and port 4 is gone. The upstream port is suspended.
        let state = State {
            links: [0b00_11_11_10, 0b11_00_11_11],
            usb2: [0b0100_1001, 0b00_11_00_00, 0b00_00_10_00, 1],
            usb3: [1, 0b00_10_00_00, 1],
        };
        assert_eq!(
            Usb2(state).to_string(),
            "host, inactive, upstream L2, connected 3:HS/L0 6:FS/L0"
        );
        assert_eq!(Usb3(state).to_string(), "host, linked 3:10G 5:5G");
        let state = State {
            links: [0xff; 2],
            usb2: [0xfe, 0xff, 0xff, 0],
            usb3: [0xfe, 0, 0],
        };
        assert_eq!(
            Usb2(state).to_string(),
            "no host, active, upstream L3, connected 1:HS/L3 2:HS/L3 3:HS/L3 4:HS/L3 5:HS/L3 \
             6:HS/L3"
        );
        assert_eq!(Usb3(state).to_string(), "no host, linked none");
    }

    #[test]
    fn speed_fields_become_one_link_for_each_target_port() {
        // Port 4 reports both USB 2 and SuperSpeed. Port 6 is the RP2354.
        let usb2 = [0b10_00_00_11, 0b00_00_11_01];
        let usb3 = [0b01_00_10_00, 0b00_00_00_00];
        assert_eq!(
            links(usb2, usb3),
            [Link::Usb2, Link::Usb3, Link::Down, Link::Usb3, Link::Usb2]
        );
        assert_eq!(links([0; 2], [0; 2]), [Link::Down; 5]);
        assert_eq!(links([0; 2], [0, 0b10]), {
            let mut links = [Link::Down; 5];
            links[4] = Link::Usb3;
            links
        });
    }
}
