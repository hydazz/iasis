//! Cable identity over SOP′. A cable's marker answers Discover Identity while the port
//! powers it from VCONN. See the cable VDOs in Linux's
//! [pd_vdo.h](https://github.com/torvalds/linux/blob/master/include/linux/usb/pd_vdo.h).

/// What the attached cable lets a port offer. USB PD allows more than 3 A only at 20 V
/// through a 5 A cable.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Cable {
    /// Unmarked, silent, marked for 3 A, or an active cable that doesn't carry VBUS.
    #[default]
    Standard,
    FiveAmp,
}

/// What a cable's marker says it carries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rating {
    pub active: bool,
    /// Iasis supplies VCONN only for discovery. Only a passive cable
    /// with termination type 00b permits that (PD 2.0, Cable VDO).
    pub supported: bool,
    /// 0 for an active cable that doesn't carry VBUS, or none for a reserved code.
    pub milliamps: Option<u16>,
    pub usb: Option<UsbRating>,
}

/// The USB signalling rate per lane in a PD 2.0 Cable VDO.
/// This field doesn't establish lane count, USB4 or Thunderbolt throughput.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsbRating {
    Usb2Only,
    Gen1,
    Gen2,
}

/// Read a Discover Identity reply's ID Header, Cert Stat, Product and Cable VDOs.
pub fn identity(header: u16, objects: &[u32]) -> Option<[u32; 4]> {
    const VENDOR_DEFINED: u16 = 15;
    const FROM_CABLE: u16 = 1 << 8;
    let [IDENTITY_ACK, id, cert, product, cable, ..] = *objects else {
        return None;
    };
    let data = header & 0x801f == VENDOR_DEFINED
        && header & FROM_CABLE != 0
        && usize::from((header >> 12) & 7) == objects.len();
    data.then_some([id, cert, product, cable])
}

impl Rating {
    /// Passive and active cable VDOs share the current and speed fields, and only an active
    /// cable can leave VBUS out.
    pub fn read([id, _, _, cable]: [u32; 4]) -> Option<Self> {
        const PASSIVE_CABLE: u32 = 0b011;
        const ACTIVE_CABLE: u32 = 0b100;
        const VBUS_THROUGH: u32 = 1 << 4;
        let active = match (id >> 27) & 7 {
            PASSIVE_CABLE => false,
            ACTIVE_CABLE => true,
            _ => return None,
        };
        let milliamps = match (cable >> 5) & 3 {
            _ if active && cable & VBUS_THROUGH == 0 => Some(0),
            0b01 => Some(3000),
            0b10 => Some(5000),
            _ => None,
        };
        let usb = match cable & 7 {
            0 => Some(UsbRating::Usb2Only),
            1 => Some(UsbRating::Gen1),
            2 => Some(UsbRating::Gen2),
            _ => None,
        };
        Some(Self {
            active,
            supported: !active && (cable >> 11) & 3 == 0,
            milliamps,
            usb,
        })
    }
}

impl From<[u32; 4]> for Cable {
    fn from(identity: [u32; 4]) -> Self {
        match Rating::read(identity) {
            Some(Rating {
                supported: true,
                milliamps: Some(5000),
                ..
            }) => Self::FiveAmp,
            _ => Self::Standard,
        }
    }
}

impl Cable {
    /// The port stage's limit through a 5 A cable.
    pub const MAX_MA: u16 = 4000;

    /// Most current the port offers on a rail.
    pub const fn limit_ma(self, mv: u16) -> u16 {
        match (self, mv) {
            (Self::FiveAmp, 20_000) => Self::MAX_MA,
            _ => 3000,
        }
    }
}

/// Structured VDM for the PD SID: Discover Identity.
const DISCOVER_IDENTITY: u32 = 0xff00_8001;
const IDENTITY_ACK: u32 = DISCOVER_IDENTITY | 1 << 6;

/// Header and data object of a PD 2.0 Discover Identity request, without SOP′ or CRC.
/// SOP′ messages from a port leave the role bits clear.
pub fn discover_identity(id: u8) -> [u8; 6] {
    const HEADER: u16 = 1 << 12 | 1 << 6 | 15;
    let header = HEADER | u16::from(id & 7) << 9;
    let mut message = [0; 6];
    message[..2].copy_from_slice(&header.to_le_bytes());
    message[2..].copy_from_slice(&DISCOVER_IDENTITY.to_le_bytes());
    message
}

/// The CRC a PD message carries after its header and data objects.
pub fn crc32(message: &[u8]) -> u32 {
    const CRC: crc::Crc<u32, crc::NoTable> =
        crc::Crc::<u32, crc::NoTable>::new(&crc::CRC_32_ISO_HDLC);
    CRC.checksum(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: u16 = 0x514f;
    /// Passive cables as ports received them: a USB4 cable, a UGREEN cable and an Apple
    /// 240 W cable marked for 5 A, and a USB 3.2 cable marked for 3 A.
    const USB4: [u32; 5] = [
        0xff00_8041,
        0x1c60_315c,
        0x0000_1094,
        0x0002_0002,
        0x110a_4052,
    ];
    const UGREEN: [u32; 5] = [0xff00_8041, 0x1800_2c5d, 0, 0, 0x0008_2042];
    const APPLE: [u32; 5] = [0xff00_8041, 0x1c00_05ac, 0, 0x7206_0100, 0x1108_2050];
    const THREE_AMP: [u32; 5] = [
        0xff00_8041,
        0x1800_2095,
        0x0000_0975,
        0x0008_0300,
        0x1108_47b1,
    ];

    fn limit(header: u16, objects: &[u32]) -> Cable {
        identity(header, objects).map_or(Cable::Standard, Cable::from)
    }

    fn bytes(header: u16, objects: &[u32]) -> heapless::Vec<u8, 30> {
        let words = objects.iter().flat_map(|object| object.to_le_bytes());
        header.to_le_bytes().into_iter().chain(words).collect()
    }

    #[test]
    fn the_request_matches_the_one_cables_answered() {
        assert_eq!(discover_identity(0), bytes(0x104f, &[0xff00_8001])[..]);
        assert_eq!(discover_identity(9)[..2], 0x124f_u16.to_le_bytes());
    }

    #[test]
    fn received_frames_carry_this_crc() {
        assert_eq!(crc32(&bytes(HEADER, &USB4)), 0xbb52_8b78);
        assert_eq!(crc32(&bytes(HEADER, &UGREEN)), 0x6fb8_1704);
        assert_eq!(crc32(&bytes(0x0141, &[])), 0xdfbc_5c2d);
        assert_ne!(crc32(&bytes(HEADER, &USB4[..4])), 0xbb52_8b78);
    }

    #[test]
    fn only_a_five_amp_marker_raises_the_limit() {
        assert_eq!(limit(HEADER, &THREE_AMP), Cable::Standard);
        for cable in [USB4, UGREEN, APPLE] {
            assert_eq!(limit(HEADER, &cable), Cable::FiveAmp);
            // Every other current code, including the reserved ones.
            for current in [0b00, 0b01, 0b11] {
                let mut other = cable;
                other[4] = other[4] & !(3 << 5) | current << 5;
                assert_eq!(limit(HEADER, &other), Cable::Standard);
            }
            // A port partner's product types and reserved ones.
            for product in [0b000, 0b001, 0b010, 0b101, 0b110, 0b111] {
                let mut other = cable;
                other[1] = other[1] & !(7 << 27) | product << 27;
                assert_eq!(limit(HEADER, &other), Cable::Standard);
            }
            // NAK, BUSY, a request, another command and another SVID.
            for vdm in [
                0xff00_8081,
                0xff00_80c1,
                0xff00_8001,
                0xff00_8042,
                0x05ac_8041,
                0xff00_0041,
            ] {
                let mut other = cable;
                other[0] = vdm;
                assert_eq!(limit(HEADER, &other), Cable::Standard);
            }
            // A truncated reply, one sent by a port, another message type and an extended
            // message.
            assert_eq!(limit(0x414f, &cable[..4]), Cable::Standard);
            assert_eq!(limit(HEADER, &cable[..4]), Cable::Standard);
            for header in [HEADER & !(1 << 8), HEADER & !0x1f | 1, HEADER | 0x8000] {
                assert_eq!(limit(header, &cable), Cable::Standard);
            }
        }
        assert_eq!(limit(0x0141, &[]), Cable::Standard);
        // A longer reply keeps the cable VDO in the same place.
        let mut longer = heapless::Vec::<u32, 6>::from_slice(&USB4).unwrap();
        longer.push(0).unwrap();
        assert_eq!(limit(0x614f, &longer), Cable::FiveAmp);
    }

    #[test]
    fn a_rating_reads_what_each_cable_declares() {
        for (cable, milliamps, usb) in [
            (USB4, 5000, UsbRating::Gen2),
            (APPLE, 5000, UsbRating::Usb2Only),
            (THREE_AMP, 3000, UsbRating::Gen1),
        ] {
            assert_eq!(
                identity(HEADER, &cable).and_then(Rating::read),
                Some(Rating {
                    active: false,
                    supported: true,
                    milliamps: Some(milliamps),
                    usb: Some(usb),
                })
            );
        }
    }

    #[test]
    fn reserved_usb_codes_say_nothing_about_speed() {
        for code in 3..=7 {
            let mut cable = USB4;
            cable[4] = (cable[4] & !7) | code;
            let rating = identity(HEADER, &cable).and_then(Rating::read).unwrap();
            assert_eq!(rating.usb, None);
            assert_eq!(rating.milliamps, Some(5000));
        }
    }

    #[test]
    fn only_passive_cables_that_can_lose_vconn_qualify_for_higher_current() {
        let mut passive = UGREEN;
        assert_eq!(limit(HEADER, &passive), Cable::FiveAmp);
        for code in 1..=3 {
            passive[4] = UGREEN[4] | (code << 11);
            assert_eq!(limit(HEADER, &passive), Cable::Standard);
            let rating = identity(HEADER, &passive).and_then(Rating::read).unwrap();
            assert!(!rating.supported);
            assert_eq!(rating.milliamps, Some(5000));
        }
    }

    #[test]
    fn an_active_cable_still_reports_its_rating_but_never_raises_the_limit() {
        const ACTIVE: u32 = 0b100 << 27;
        // Active Cable VDO 1: one end active, 5 A, VBUS through the cable, SOP″ present, USB4.
        let mut active = [0xff00_8041, ACTIVE | 0x05ac, 0, 0, 0x1188_505b];
        let rating = identity(HEADER, &active).and_then(Rating::read).unwrap();
        assert!(!rating.supported);
        assert_eq!(rating.milliamps, Some(5000));
        assert_eq!(limit(HEADER, &active), Cable::Standard);
        active[4] &= !(1 << 4);
        assert_eq!(limit(HEADER, &active), Cable::Standard);
        let rating = identity(HEADER, &active).and_then(Rating::read).unwrap();
        assert_eq!((rating.active, rating.milliamps), (true, Some(0)));
        active[4] |= 1 << 4;
        active[4] = active[4] & !(3 << 5) | 0b01 << 5;
        assert_eq!(limit(HEADER, &active), Cable::Standard);
    }
}
