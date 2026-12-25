//! Apple debug messages over SOP″ Debug. Action values follow the [Asahi Linux
//! notes](https://asahilinux.org/docs/hw/soc/usb-pd/) and [RestoreKit
//! firmware](https://github.com/fcjr/restorekit/blob/3cf86558a2f721ff956c99eebc132a022291ddb5/crates/dongle-lite-fw/src/main.rs).

use heapless::Vec;
use usbpd::{
    DataRole, PowerRole,
    protocol_layer::message::header::{Header, SpecificationRevision},
};

/// DFU hold via Set Action.
pub const DFU: [u32; 3] = [0x05ac_8012, 0x0106, 0x8001_0000];
pub const RESTART: [u32; 3] = [0x05ac_8012, 0x0105, 0x8000_0000];
/// Route Debug USB to primary D+/D− (pin set 1), leave conflicting modes and retain the
/// mapping through soft reset. Matches macvdmtool's debugusb.
pub const MAP_DEBUG_USB: [u32; 2] = [0x05ac_8012, 0x0182_4606];
/// Perform Action 0x4606 on pin set 1 with the exit bit.
pub const UNMAP_DEBUG_USB: [u32; 2] = [0x05ac_8012, 0x0202_4606];
const PERFORM_REPLY: u32 = 0x05ac_8052;
pub const PIN_SETS: usize = 7;
/// Targets can require an empty vendor header before a DFU or pin-mapping request.
pub const PROBE: [u32; 1] = [0];
/// Get Action List reports only the connected port's capabilities.
pub const ACTION_LIST: [u32; 1] = [0x05ac_8010];
const ACTION_LIST_REPLY: u32 = 0x05ac_8050;
/// Each of the 6 reply objects can carry 2 action IDs.
pub const MAX_ACTIONS: usize = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reply {
    Actions,
    Performed,
}

impl Reply {
    fn header(self) -> u32 {
        match self {
            Self::Actions => ACTION_LIST_REPLY,
            Self::Performed => PERFORM_REPLY,
        }
    }
}

/// A Perform Action response describes the pins but doesn't echo our request ID.
#[derive(Default)]
pub struct Replies {
    query: Option<(Reply, u8)>,
    acknowledged: bool,
    attributable: bool,
    outstanding: u32,
    last_vendor_id: [Option<u8>; 2],
    pub reported_mapping: Option<bool>,
}

impl Replies {
    pub fn begin(&mut self, kind: Reply, id: u8) {
        self.query = Some((kind, id));
        self.acknowledged = false;
        self.attributable = kind != Reply::Performed || self.outstanding == 0;
        if kind == Reply::Performed {
            self.outstanding = self.outstanding.saturating_add(1);
        }
    }

    pub fn acknowledged(&self) -> bool {
        self.acknowledged
    }

    pub fn good_crc(&mut self, id: u8) {
        if self.query.is_some_and(|(_, sent)| sent == id) {
            self.acknowledged = true;
        }
    }

    pub fn vendor(&mut self, double_prime: bool, id: u8, words: &[u32]) -> bool {
        let Some(&header) = words.first() else {
            return false;
        };
        let last = &mut self.last_vendor_id[usize::from(double_prime)];
        if last.replace(id) == Some(id) {
            return false;
        }
        if let Some(mapped) = debug_usb_mapping(words) {
            self.reported_mapping = Some(mapped);
        }
        if header == PERFORM_REPLY {
            self.outstanding = self.outstanding.saturating_sub(1);
        }
        if self.query.is_some_and(|(kind, _)| header == kind.header())
            && self.acknowledged
            && self.attributable
        {
            self.query = None;
            return true;
        }
        false
    }

    pub fn close(&mut self, unsent: bool) {
        if unsent && self.query.is_some_and(|(kind, _)| kind == Reply::Performed) {
            self.outstanding = self.outstanding.saturating_sub(1);
        }
        self.query = None;
    }
}

pub fn action(words: &[u32]) -> u16 {
    words[1] as u16
}

/// Perform Action replies start with 1 state word, then an action ID per pin set. Each
/// object holds 2 words, high half first.
pub fn pin_actions(reply: &[u32]) -> Option<[u16; PIN_SETS]> {
    let (&header, objects) = reply.split_first()?;
    if header != PERFORM_REPLY || objects.len() < 4 {
        return None;
    }
    let mut pins = [0; PIN_SETS];
    let units = objects
        .iter()
        .flat_map(|object| [(object >> 16) as u16, *object as u16])
        .skip(1);
    for (slot, unit) in pins.iter_mut().zip(units) {
        *slot = unit;
    }
    Some(pins)
}

pub fn debug_usb_mapping(reply: &[u32]) -> Option<bool> {
    Some(pin_actions(reply)?[1] == action(&MAP_DEBUG_USB))
}

/// Get Action List packs IDs high half first. Zero terminates the list.
pub fn actions(reply: &[u32]) -> Option<[u16; MAX_ACTIONS]> {
    let (&header, objects) = reply.split_first()?;
    if header != ACTION_LIST_REPLY {
        return None;
    }
    let mut list = [0; MAX_ACTIONS];
    let ids = objects
        .iter()
        .flat_map(|object| [(object >> 16) as u16, *object as u16])
        .take_while(|id| *id != 0);
    for (slot, id) in list.iter_mut().zip(ids) {
        *slot = id;
    }
    Some(list)
}

/// Some devices return an empty list before their actions become available. Retry empty
/// replies and count only queries that reached the wire.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Discovery {
    Asking { left: u8, empty: bool },
    Listed([u16; MAX_ACTIONS]),
    Silent,
}

impl Discovery {
    pub const ASKS: u8 = 3;
    pub const START: Self = Self::Asking {
        left: Self::ASKS,
        empty: false,
    };

    pub fn take(self, sent: bool, reply: Option<[u16; MAX_ACTIONS]>) -> Self {
        let Self::Asking { left, empty } = self else {
            return self;
        };
        match reply {
            Some(list) if list[0] != 0 => return Self::Listed(list),
            None if !sent => return self,
            _ => {}
        }
        let empty = empty || reply.is_some();
        match left - 1 {
            0 if empty => Self::Listed([0; MAX_ACTIONS]),
            0 => Self::Silent,
            left => Self::Asking { left, empty },
        }
    }
}

/// Header and data objects of one debug message, without SOP or CRC.
pub fn message(id: u8, objects: &[u32]) -> Vec<u8, 14> {
    const VENDOR_DEFINED: u8 = 15;
    let header = Header(0)
        .with_message_type_raw(VENDOR_DEFINED)
        .with_port_data_role(DataRole::Dfp)
        .with_spec_revision(SpecificationRevision::R2_0)
        .with_port_power_role(PowerRole::Source)
        .with_message_id(id & 7)
        .with_num_objects(objects.len() as u8);
    let mut bytes = Vec::new();
    let words = objects.iter().flat_map(|object| object.to_le_bytes());
    bytes.extend(header.0.to_le_bytes().into_iter().chain(words).take(14));
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_untagged_response_cannot_confirm_a_later_mapping() {
        let mut replies = Replies::default();
        replies.begin(Reply::Performed, 1);
        replies.close(false);
        replies.begin(Reply::Performed, 2);
        replies.good_crc(2);
        // Both pin reports arrive after the second request's GoodCRC.
        let mapped = [PERFORM_REPLY, 0x910c_0000, 0x4606_0000, 0, 0];
        let unmapped = [PERFORM_REPLY, 0x9100_0000, 0, 0, 0];
        assert!(!replies.vendor(true, 4, &mapped));
        assert_eq!(replies.reported_mapping, Some(true));
        assert!(!replies.vendor(true, 4, &mapped));
        assert!(!replies.vendor(true, 5, &unmapped));
        assert_eq!(replies.reported_mapping, Some(false));
        replies.close(false);

        replies.begin(Reply::Performed, 3);
        replies.good_crc(2);
        assert!(!replies.acknowledged());
        replies.good_crc(3);
        assert!(!replies.vendor(true, 6, &[ACTION_LIST_REPLY]));
        assert!(replies.vendor(true, 7, &[PERFORM_REPLY]));
    }

    #[test]
    fn a_late_reply_before_the_next_request_leaves_that_request_attributable() {
        let mut replies = Replies::default();
        replies.begin(Reply::Performed, 3);
        replies.good_crc(3);
        replies.close(false);
        assert!(!replies.vendor(true, 1, &[PERFORM_REPLY]));
        replies.begin(Reply::Performed, 4);
        replies.close(true);
        replies.begin(Reply::Performed, 5);
        replies.good_crc(5);
        assert!(replies.vendor(true, 2, &[PERFORM_REPLY]));
    }

    #[test]
    fn debug_messages_carry_the_action_after_a_source_vendor_header() {
        assert_eq!(
            message(5, &DFU).as_slice(),
            &[
                0x6f, 0x3b, 0x12, 0x80, 0xac, 0x05, 0x06, 0x01, 0x00, 0x00, 0x00, 0x00, 0x01, 0x80
            ]
        );
        assert_eq!(message(8, &PROBE).as_slice(), &[0x6f, 0x11, 0, 0, 0, 0]);
        assert_eq!(
            message(2, &MAP_DEBUG_USB).as_slice(),
            &[0x6f, 0x25, 0x12, 0x80, 0xac, 0x05, 0x06, 0x46, 0x82, 0x01]
        );
    }

    #[test]
    fn a_perform_action_reply_names_each_pin_set() {
        // A MacBook Neo's replies to MAP_DEBUG_USB and UNMAP_DEBUG_USB.
        let mapped = [0x05ac_8052, 0x910c_0000, 0x4606_0000, 0, 0];
        assert_eq!(pin_actions(&mapped), Some([0, 0x4606, 0, 0, 0, 0, 0]));
        let unmapped = [0x05ac_8052, 0x9100_0000, 0, 0, 0];
        assert_eq!(pin_actions(&unmapped), Some([0; PIN_SETS]));
        // Asahi's debug UART example uses pin set 2.
        assert_eq!(
            pin_actions(&[0x05ac_8052, 0x4474_0000, 0x306, 0, 0]),
            Some([0, 0, 0x306, 0, 0, 0, 0])
        );
        assert_eq!(pin_actions(&[0x05ac_8050, 0x4606_0606]), None);
    }

    #[test]
    fn an_action_list_reply_unpacks_to_its_ids() {
        // M1 Mac mini DFU port, from the Asahi Linux notes.
        let reply = [
            0x05ac_8050,
            0x4606_0606,
            0x0206_0301,
            0x0306_0106,
            0x0105_0303,
            0x0803_0809,
            0x0103_0000,
        ];
        let list = actions(&reply).unwrap();
        assert_eq!(
            list,
            [
                0x4606, 0x0606, 0x0206, 0x0301, 0x0306, 0x0106, 0x0105, 0x0303, 0x0803, 0x0809,
                0x0103, 0
            ]
        );
        assert!(list.contains(&action(&DFU)) && list.contains(&action(&RESTART)));
        let plain = actions(&[0x05ac_8050, 0x0302_0501, 0x0301_0000, 0x0106_0000]).unwrap();
        assert_eq!(plain[..4], [0x0302, 0x0501, 0x0301, 0]);
        assert_eq!(actions(&[0x05ac_8050]), Some([0; MAX_ACTIONS]));
        assert_eq!(actions(&[0x05ac_8052, 0x0106_0000]), None);
        assert_eq!(actions(&[]), None);
    }

    #[test]
    fn an_empty_list_is_asked_again_until_the_last_ask() {
        const EMPTY: [u16; MAX_ACTIONS] = [0; MAX_ACTIONS];
        let mut list = EMPTY;
        list[..2].copy_from_slice(&[0x0106, 0x0105]);

        let first = Discovery::START.take(true, Some(EMPTY));
        assert_eq!(
            first,
            Discovery::Asking {
                left: 2,
                empty: true
            }
        );
        assert_eq!(first.take(true, Some(list)), Discovery::Listed(list));

        let last = (0..3).fold(Discovery::START, |d, _| d.take(true, Some(EMPTY)));
        assert_eq!(last, Discovery::Listed(EMPTY));
        let quiet = first.take(true, None).take(true, None);
        assert_eq!(quiet, Discovery::Listed(EMPTY));
    }

    #[test]
    fn a_target_that_never_answers_is_silent_and_a_busy_line_is_no_ask() {
        let busy = (0..5).fold(Discovery::START, |d, _| d.take(false, None));
        assert_eq!(busy, Discovery::START);
        let unanswered = (0..3).fold(Discovery::START, |d, _| d.take(true, None));
        assert_eq!(unanswered, Discovery::Silent);
        assert_eq!(
            unanswered.take(true, Some([1; MAX_ACTIONS])),
            Discovery::Silent
        );
    }
}
