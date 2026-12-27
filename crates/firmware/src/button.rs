//! Button selection, local PD commands and physical confirmation of a host erase.

use heapless::{Deque, Vec};
use iasis_protocol::{ButtonEvent, Gesture, Port, PortAction, RestoreSelection, Status};

use crate::panel;

/// DFU and restart run on the board. Restore asks the host to identify the devices first.
pub fn command(gesture: Gesture) -> Option<PortAction> {
    match gesture {
        Gesture::Dfu => Some(PortAction::Dfu),
        Gesture::Restart => Some(PortAction::Restart),
        Gesture::Restore => None,
    }
}

/// Timestamped GPIO edges, oldest first.
#[derive(Default)]
pub struct Edges(Deque<(bool, u64), 8>);

impl Edges {
    /// If bounce fills the queue, keep the most recent edge so the final level stays
    /// correct.
    pub fn record(&mut self, down: bool, at_ms: u64) {
        if self.0.is_full() {
            self.0.pop_front();
        }
        let _ = self.0.push_back((down, at_ms));
    }
}

const DEBOUNCE_MS: u64 = 30;
const HOLD_MS: u64 = 500;
const CONFIRM_MS: u64 = 3000;
const EGG_MS: u64 = 10_000;
/// Untouched choices close after this long, so a later hold can't act on one. The screen
/// sleeps after the same time without a wake event, so it never hides an open choice.
pub const IDLE_MS: u64 = 120_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Action(ButtonEvent),
    Confirmed(RestoreSelection),
}

#[derive(Clone, Copy, Default)]
enum RestorePrompt {
    #[default]
    Closed,
    Identifying,
    Confirm(RestoreSelection),
}

#[derive(Default, PartialEq, Eq)]
enum Press {
    #[default]
    Ready,
    OpeningActions,
    Consumed,
}

#[derive(Default)]
pub struct Button {
    pub selected: Option<Port>,
    session: Option<u32>,
    restore: RestorePrompt,
    /// Target masks in Gesture::ALL order.
    targets: [u8; 3],
    action: Option<Gesture>,
    raw: bool,
    raw_since: u64,
    pressed: bool,
    pressed_since: u64,
    press: Press,
    next_id: u32,
    notice: Option<(&'static str, u64)>,
    egg: Option<u64>,
    touched: u64,
}

impl Button {
    pub fn confirmation(&self) -> Option<RestoreSelection> {
        match self.restore {
            RestorePrompt::Confirm(selection) => Some(selection),
            _ => None,
        }
    }

    pub fn identifying(&self) -> bool {
        matches!(self.restore, RestorePrompt::Identifying)
    }

    pub fn action(&self) -> Option<Gesture> {
        self.action
    }

    pub fn actions(&self) -> impl Iterator<Item = Gesture> + '_ {
        Gesture::ALL
            .into_iter()
            .filter(|&action| self.targets[action as usize] != 0 || self.action == Some(action))
    }

    fn next_action(&self) -> Option<Gesture> {
        let after = self.action.map_or(0, |action| action as usize + 1);
        self.actions().find(|action| *action as usize >= after)
    }

    /// Ports to highlight during selection, action browsing or erase confirmation.
    pub fn marked(&self, status: &Status) -> u8 {
        if let Some(selection) = self.confirmation() {
            let mut mask = 0;
            for (i, port) in status.ports.iter().enumerate() {
                if port
                    .ecid
                    .is_some_and(|id| id != 0 && selection.ecids.contains(&id))
                {
                    mask |= 1 << i;
                }
            }
            mask
        } else if let Some(gesture) = self.action {
            self.targets[gesture as usize]
        } else {
            self.selected_mask() & panel::mask(status)
        }
    }

    pub fn showing_targets(&self) -> bool {
        self.action.is_some() || self.confirmation().is_some()
    }

    pub fn notice(&self, now: u64) -> Option<&'static str> {
        self.notice
            .filter(|(_, expiry)| now < *expiry)
            .map(|(text, _)| text)
    }

    pub fn egg(&self, now: u64) -> Option<u64> {
        self.egg.map(|since| now.saturating_sub(since))
    }

    /// The last press, release or answer to one.
    pub fn touched(&self) -> u64 {
        self.touched
    }

    fn selected_mask(&self) -> u8 {
        self.selected.map_or(0x1f, |port| 1 << port.index())
    }

    fn tell(&mut self, text: &'static str, now: u64) {
        self.notice = Some((text, now + 2500));
    }

    pub fn sample(
        &mut self,
        status: &Status,
        identified: Option<RestoreSelection>,
        down: bool,
        dark: bool,
        now: u64,
    ) -> Option<Event> {
        let session = status.restore_session();
        if down != self.raw {
            self.raw = down;
            self.raw_since = now;
        }
        let busy = down || self.pressed;
        if session != self.session {
            if !matches!(self.restore, RestorePrompt::Closed) {
                self.restore = RestorePrompt::Closed;
                self.tell("Host disconnected", now);
            }
            self.action = None;
            if busy {
                self.press = Press::Consumed;
            }
            self.session = session;
        }
        if !busy && !self.identifying() && now.saturating_sub(self.touched) >= IDLE_MS {
            self.selected = None;
            self.action = None;
            self.restore = RestorePrompt::Closed;
            self.egg = None;
        }
        let mut decision = None;
        // An open action keeps its port, so the next hold can't reach ports it never showed.
        if let Some(port) = self.selected
            && !panel::present(&status.ports[port.index()])
            && !busy
            && self.action.is_none()
            && matches!(self.restore, RestorePrompt::Closed)
        {
            self.selected = None;
        }
        self.targets = Gesture::ALL.map(|gesture| {
            let candidates = match command(gesture) {
                Some(action) => status.signal_targets(action),
                None => status.restore_targets(),
            };
            self.selected_mask() & candidates
        });
        let fault = status.i2c_root_fault || status.input_fault;
        if fault {
            if busy && self.showing_targets() {
                self.press = Press::Consumed;
            }
            self.action = None;
        }

        if let Some(selection) = identified
            && self.identifying()
            && self.session == Some(selection.session)
            && self.next_id == selection.request
        {
            if busy {
                self.press = Press::Consumed;
            }
            self.touched = now;
            if selection.ecids.iter().any(|&id| id != 0) {
                self.restore = RestorePrompt::Confirm(selection);
                self.notice = None;
            } else {
                self.restore = RestorePrompt::Closed;
                self.tell("Preparation failed\nCheck the app", now);
            }
        }

        // The release edge can cross the hold threshold. Exclude the time spent debouncing
        // it.
        let held_until = if down { now } else { self.raw_since };
        let held_ms = held_until.saturating_sub(self.pressed_since);
        if let Some(selection) = self.confirmation()
            && self.pressed
            && self.press == Press::Ready
            && held_ms >= CONFIRM_MS
        {
            self.restore = RestorePrompt::Closed;
            self.press = Press::Consumed;
            self.tell("Restore requested", now);
            return Some(Event::Confirmed(selection));
        }
        if !matches!(self.restore, RestorePrompt::Closed) || fault {
            self.egg = None;
        } else if self.pressed && self.press != Press::Consumed {
            if held_ms >= EGG_MS && (self.action.is_none() || self.press == Press::OpeningActions) {
                self.press = Press::Consumed;
                self.action = None;
                self.notice = None;
                self.egg = Some(now);
            } else if held_ms >= HOLD_MS && self.press == Press::Ready {
                if let Some(action) = self.action.take() {
                    self.press = Press::Consumed;
                    if self.targets[action as usize] == 0 {
                        self.tell("No eligible devices", now);
                    } else if self.targets[action as usize] & !status.ready_mask() == 0 {
                        decision = Some(self.run(action, status, now));
                    } else {
                        self.tell("Target busy", now);
                    }
                } else {
                    self.press = Press::OpeningActions;
                    self.action = self.next_action();
                    if self.action.is_none() {
                        self.tell("No actions available", now);
                    }
                }
            }
        }
        if down != self.pressed && now.saturating_sub(self.raw_since) >= DEBOUNCE_MS {
            self.pressed = down;
            self.touched = now;
            if down {
                self.pressed_since = self.raw_since;
                self.notice = None;
                // A press on a dark screen only wakes it.
                if self.egg.take().is_some() || dark {
                    self.press = Press::Consumed;
                }
            } else if self.press == Press::Ready
                && (!matches!(self.restore, RestorePrompt::Closed) || held_ms < HOLD_MS)
            {
                self.tap(status, now);
            }
        }
        if !down && !self.pressed {
            self.press = Press::Ready;
        }
        decision
    }

    /// Replay edges at their timestamps so a short press between polls still counts.
    pub fn replay(
        &mut self,
        status: &Status,
        identified: Option<RestoreSelection>,
        edges: &mut Edges,
        dark: bool,
        now: u64,
    ) -> Vec<Event, 4> {
        let mut events = Vec::new();
        while let Some((down, at)) = edges.0.pop_front() {
            for level in [!down, down] {
                if let Some(event) = self.sample(status, None, level, dark, at.min(now)) {
                    let _ = events.push(event);
                }
            }
        }
        if let Some(event) = self.sample(status, identified, self.raw, dark, now) {
            let _ = events.push(event);
        }
        events
    }

    fn tap(&mut self, status: &Status, now: u64) {
        if !matches!(self.restore, RestorePrompt::Closed) {
            self.restore = RestorePrompt::Closed;
            self.tell("Restore cancelled", now);
            return;
        }
        if self.action.is_some() {
            self.action = self.next_action();
            return;
        }
        let after = self.selected.map_or(0, |port| port.index() + 1);
        self.selected = Port::ALL[after..]
            .iter()
            .copied()
            .find(|port| panel::present(&status.ports[port.index()]));
    }

    fn run(&mut self, gesture: Gesture, status: &Status, now: u64) -> Event {
        match gesture {
            Gesture::Dfu => self.tell("DFU requested", now),
            Gesture::Restart => self.tell("Restart requested", now),
            Gesture::Restore => self.restore = RestorePrompt::Identifying,
        }
        self.next_id = self.next_id.wrapping_add(1).max(1);
        Event::Action(ButtonEvent {
            id: self.next_id,
            gesture,
            ports: self.targets[gesture as usize],
            generations: status.ports.map(|port| port.generation),
            session: if gesture == Gesture::Restore {
                self.session
            } else {
                None
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iasis_protocol::{DebugActions, HostSession, OperationPhase, OperationStatus, PortState};

    const DFU_PORT: DebugActions =
        DebugActions::Listed([0x4606, 0x0606, 0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0]);

    struct Rig {
        button: Button,
        status: Status,
        session: Option<u32>,
        pending: Option<RestoreSelection>,
        dark: bool,
        now: u64,
    }

    impl Rig {
        fn new(occupied: u8) -> Self {
            let mut rig = Self {
                button: Button::default(),
                status: Status::default(),
                session: None,
                pending: None,
                dark: false,
                now: 0,
            };
            for (i, port) in rig.status.ports.iter_mut().enumerate() {
                port.generation = 1;
                port.debug_actions = DFU_PORT;
                port.restore_access = iasis_protocol::RestoreAccess::EnterDfu;
                port.state = if occupied & (1 << i) != 0 {
                    PortState::Contract
                } else {
                    PortState::Unattached
                };
            }
            rig.sample(false, 1);
            rig
        }

        fn sample(&mut self, down: bool, elapsed: u64) -> Option<Event> {
            self.now += elapsed;
            self.status.host = self.session.map(|id| HostSession {
                id,
                restore_ready: true,
                internet_sharing: false,
                restore_remaining_secs: None,
            });
            self.button
                .sample(&self.status, self.pending.take(), down, self.dark, self.now)
        }

        fn press(&mut self) {
            assert_eq!(self.sample(true, 10), None);
            assert_eq!(self.sample(true, DEBOUNCE_MS), None);
        }

        fn release(&mut self) -> Option<Event> {
            assert_eq!(self.sample(false, 10), None);
            self.sample(false, DEBOUNCE_MS)
        }

        fn tap(&mut self) -> Option<Event> {
            self.press();
            self.release()
        }

        fn hold(&mut self) -> Option<Event> {
            self.press();
            let event = self.sample(true, HOLD_MS);
            assert_eq!(self.release(), None);
            event
        }

        fn run(&mut self, gesture: Gesture) -> Option<Event> {
            assert_eq!(self.button.action(), None);
            assert_eq!(self.hold(), None);
            while let Some(offered) = self.button.action() {
                if offered == gesture {
                    return self.hold();
                }
                assert_eq!(self.tap(), None);
            }
            panic!("action was not offered: {gesture:?}");
        }

        fn selected(&self) -> Option<u8> {
            self.button.selected.map(Port::number)
        }

        fn identify(&mut self) -> RestoreSelection {
            self.session = Some(7);
            self.sample(false, 10);
            let Some(Event::Action(event)) = self.run(Gesture::Restore) else {
                panic!("identification was not requested")
            };
            RestoreSelection {
                session: 7,
                request: event.id,
                ecids: [42, 0, 17, 0, 0],
            }
        }
    }

    fn action(gesture: Gesture, ports: u8, session: Option<u32>) -> impl Fn(Option<Event>) -> bool {
        move |event| {
            matches!(
                event,
                Some(Event::Action(e)) if e.gesture == gesture && e.ports == ports && e.session == session
            )
        }
    }

    #[test]
    fn a_press_shorter_than_the_sampling_cycle_still_counts() {
        let mut r = Rig::new(0b01010);
        let mut edges = Edges::default();
        edges.record(true, r.now + 20);
        edges.record(false, r.now + 20 + DEBOUNCE_MS + 10);
        r.now += 100;
        assert!(
            r.button
                .replay(&r.status, None, &mut edges, false, r.now)
                .is_empty()
        );
        assert_eq!(r.selected(), Some(2));
        edges.record(true, r.now + 5);
        edges.record(false, r.now + 10);
        r.now += 100;
        assert!(
            r.button
                .replay(&r.status, None, &mut edges, false, r.now)
                .is_empty()
        );
        assert_eq!(r.selected(), Some(2));
        edges.record(true, r.now + 1);
        edges.record(false, r.now + 1 + HOLD_MS + 10);
        r.now += HOLD_MS + 100;
        assert!(
            r.button
                .replay(&r.status, None, &mut edges, false, r.now)
                .is_empty()
        );
        assert_eq!(r.button.action(), Some(Gesture::Dfu));
        edges.record(true, r.now + 1);
        edges.record(false, r.now + 1 + HOLD_MS);
        r.now += HOLD_MS + 100;
        let events = r.button.replay(&r.status, None, &mut edges, false, r.now);
        assert_eq!(events.len(), 1);
        assert!(action(Gesture::Dfu, 0b00010, None)(events.first().copied()));
    }

    #[test]
    fn taps_visit_all_and_each_occupied_port_without_signalling() {
        let mut r = Rig::new(0b01010);
        for expected in [Some(2), Some(4), None, Some(2)] {
            assert_eq!(r.tap(), None);
            assert_eq!(r.selected(), expected);
        }
        assert_eq!(r.button.marked(&r.status), 0b00010);
        r.button.selected = None;
        assert_eq!(r.button.marked(&r.status), 0b01010);

        let mut empty = Rig::new(0);
        assert_eq!(empty.tap(), None);
        assert_eq!(empty.selected(), None);
        assert_eq!(empty.hold(), None);
        assert!(empty.button.notice(empty.now).is_some());
    }

    #[test]
    fn a_self_powered_usb_link_can_be_selected_without_becoming_an_action_target() {
        use iasis_protocol::{Link, PortAction};

        let mut r = Rig::new(0b01000);
        r.status.ports[1].enabled = true;
        r.status.ports[1].link = Some(Link::Usb2);
        assert_eq!(r.button.marked(&r.status), 0b01010);
        assert_eq!(r.status.ready_mask(), 0b01000);
        assert_eq!(r.status.signal_targets(PortAction::Restart), 0b01000);
        assert_eq!(r.tap(), None);
        assert_eq!(r.selected(), Some(2));
        assert_eq!(r.hold(), None);
        assert_eq!(r.button.action(), None);
        r.status.ports[1].link = Some(Link::Down);
        r.sample(false, 10);
        assert_eq!(r.selected(), None);
    }

    #[test]
    fn a_command_needs_the_action_its_message_performs() {
        use iasis_pd::apple;
        use iasis_protocol::PortAction;
        for (command, words) in [
            (PortAction::Dfu, &apple::DFU[..]),
            (PortAction::Restart, &apple::RESTART[..]),
            (PortAction::MapDebugUsb, &apple::MAP_DEBUG_USB[..]),
            (PortAction::UnmapDebugUsb, &apple::UNMAP_DEBUG_USB[..]),
        ] {
            assert_eq!(command.debug_action(), Some(apple::action(words)));
        }
    }

    #[test]
    fn a_hold_offers_only_what_the_selected_targets_list() {
        let mut r = Rig::new(0b01111);
        // Cases below cover a silent cable, an unrelated action list and a restart-only
        // port.
        r.status.ports[1].debug_actions = DebugActions::Silent;
        r.status.ports[2].debug_actions =
            DebugActions::Listed([0x0302, 0x0501, 0x0301, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        r.status.ports[3].debug_actions =
            DebugActions::Listed([0x0105, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        r.sample(false, 10);
        assert_eq!(r.button.marked(&r.status), 0b01111);
        assert!(action(Gesture::Dfu, 0b00001, None)(r.run(Gesture::Dfu)));
        assert!(action(Gesture::Restart, 0b01001, None)(
            r.run(Gesture::Restart)
        ));

        r.tap();
        r.tap();
        r.sample(false, 10);
        assert_eq!(r.selected(), Some(2));
        r.press();
        r.sample(true, HOLD_MS);
        assert_eq!(r.button.action(), None);
        assert_eq!(r.release(), None);
        assert!(r.button.notice(r.now).is_some());
        r.status.ports[1].state = PortState::Ready;
        r.status.ports[1].restore_access = iasis_protocol::RestoreAccess::InDfu;
        r.status.ports[1].ecid = Some(42);
        r.status.ports[1].observed = Some(iasis_protocol::Observed {
            usb: iasis_protocol::Usb::Apple(iasis_protocol::AppleMode::Dfu),
            ecid: Some(42),
        });
        r.session = Some(7);
        r.sample(false, 10);
        assert!(action(Gesture::Restore, 0b00010, Some(7))(
            r.run(Gesture::Restore)
        ));

        r.tap();
        assert!(!r.button.identifying());
        assert_eq!(r.selected(), Some(2));
        r.tap();
        r.tap();
        r.sample(false, 10);
        assert_eq!(r.selected(), Some(4));
        assert!(action(Gesture::Restart, 0b01000, None)(
            r.run(Gesture::Restart)
        ));

        r.session = None;
        r.status.ports[3].debug_actions = DebugActions::Pending;
        r.sample(false, 10);
        assert_eq!(r.hold(), None);
        assert_eq!(r.button.action(), None);
    }

    #[test]
    fn the_first_hold_opens_actions_taps_advance_and_a_fresh_hold_runs_one() {
        let mut r = Rig::new(0b11111);
        for (i, phase) in [
            OperationPhase::Preparing,
            OperationPhase::Running,
            OperationPhase::Preparing,
        ]
        .into_iter()
        .enumerate()
        {
            r.status.ports[i].operation = Some(OperationStatus {
                kind: iasis_protocol::JobKind::Restore,
                ecid: 1,
                phase,
                progress: 1,
            });
        }
        r.session = Some(7);
        r.sample(false, 1);
        r.press();
        assert_eq!(r.button.action(), None);
        assert_eq!(r.sample(true, HOLD_MS), None);
        assert_eq!(r.button.action(), Some(Gesture::Dfu));
        assert_eq!(r.button.marked(&r.status), 0b11000);
        assert_eq!(r.sample(true, 4000), None);
        assert_eq!(r.release(), None);
        assert_eq!(r.sample(false, 12_000), None);
        assert_eq!(r.button.action(), Some(Gesture::Dfu));
        assert_eq!(r.tap(), None);
        assert_eq!(r.button.action(), Some(Gesture::Restart));
        assert!(action(Gesture::Restart, 0b11000, None)(r.hold()));
        assert_eq!(r.button.action(), None);

        for _ in 0..4 {
            assert_eq!(r.tap(), None);
        }
        assert_eq!(r.selected(), Some(4));
        assert_eq!(r.hold(), None);
        for displayed in [Some(Gesture::Restart), Some(Gesture::Restore), None] {
            assert_eq!(r.tap(), None);
            assert_eq!(r.button.action(), displayed);
        }
        assert_eq!(r.selected(), Some(4));
        assert!(action(Gesture::Restore, 0b01000, Some(7))(
            r.run(Gesture::Restore)
        ));
    }

    #[test]
    fn an_emptied_selection_returns_to_all() {
        let mut r = Rig::new(0b00110);
        r.tap();
        assert_eq!(r.selected(), Some(2));
        r.status.ports[1].state = PortState::Unattached;
        r.sample(false, 10);
        assert_eq!(r.selected(), None);
        assert_eq!(r.button.marked(&r.status), 0b00100);
    }

    #[test]
    fn an_open_port_action_never_widens_to_all_ports() {
        let mut r = Rig::new(0b11);
        r.tap();
        r.hold();
        r.status.ports[0].state = PortState::Unattached;
        r.sample(false, 60_000);
        assert_eq!(r.selected(), Some(1));
        assert_eq!(r.button.action(), Some(Gesture::Dfu));
        assert_eq!(r.hold(), None);
        assert!(r.button.notice(r.now).is_some());
    }

    #[test]
    fn a_contract_update_keeps_the_menu_but_cannot_take_an_action() {
        let mut r = Rig::new(0b11);
        assert_eq!(r.hold(), None);
        r.status.ports[0].pd_transition = true;
        r.sample(false, 10);
        assert_eq!(r.button.action(), Some(Gesture::Dfu));
        assert_eq!(r.button.marked(&r.status), 0b11);
        assert_eq!(r.hold(), None);
        assert!(r.button.notice(r.now).is_some());
        r.status.ports[0].pd_transition = false;
        assert!(action(Gesture::Dfu, 0b11, None)(r.run(Gesture::Dfu)));
    }

    #[test]
    fn actions_follow_the_live_ports_and_run_only_on_a_deliberate_hold() {
        let mut r = Rig::new(0b11111);
        assert_eq!(r.sample(true, 2), None);
        assert_eq!(r.sample(false, 9), None);
        assert_eq!(r.sample(false, DEBOUNCE_MS), None);
        assert_eq!(r.selected(), None);

        assert_eq!(r.hold(), None);
        r.status.ports[0].generation = 2;
        assert_eq!(r.sample(false, 10), None);
        assert_eq!(r.button.action(), Some(Gesture::Dfu));
        assert_eq!(r.button.notice(r.now), None);

        r.press();
        r.status.ports[4].state = PortState::Unattached;
        let Some(Event::Action(event)) = r.sample(true, HOLD_MS) else {
            panic!("the held action should run on the remaining ports");
        };
        assert_eq!(event.gesture, Gesture::Dfu);
        assert_eq!(event.ports, 0b01111);
        assert_eq!(event.generations[0], 2);
        assert_eq!(r.release(), None);

        assert_eq!(r.hold(), None);
        r.press();
        r.session = Some(3);
        assert_eq!(r.sample(true, HOLD_MS), None);
        assert_eq!(r.button.action(), None);
        assert_eq!(r.release(), None);
    }

    #[test]
    fn an_identification_reply_needs_a_fresh_three_second_hold() {
        let mut r = Rig::new(0b11111);
        let selection = r.identify();
        assert!(r.button.identifying());
        r.sample(true, 2);
        r.pending = Some(selection);
        assert_eq!(r.sample(true, 2), None);
        assert_eq!(r.button.confirmation(), Some(selection));
        assert_eq!(r.sample(true, CONFIRM_MS + 100), None);
        assert_eq!(r.release(), None);
        r.press();
        assert_eq!(r.sample(true, CONFIRM_MS - DEBOUNCE_MS - 1), None);
        assert_eq!(r.sample(true, 1), Some(Event::Confirmed(selection)));
        assert_eq!(r.sample(true, 9000), None);
        assert_eq!(r.release(), None);
        assert_eq!(r.button.confirmation(), None);
    }

    #[test]
    fn the_prompt_keeps_its_devices_across_unplug_replacement_moves_and_delays() {
        let mut r = Rig::new(0b11111);
        let selection = r.identify();
        r.pending = Some(selection);
        r.sample(false, 1);
        r.status.ports = Default::default();
        r.sample(false, 90_000);
        assert_eq!(r.button.confirmation(), Some(selection));
        assert_eq!(r.button.marked(&r.status), 0);
        r.status.ports[0].ecid = Some(99);
        r.status.ports[1].ecid = Some(17);
        r.status.ports[4].ecid = Some(42);
        r.sample(false, 10);
        assert_eq!(r.button.marked(&r.status), 0b10010);
        r.press();
        r.sample(true, CONFIRM_MS - DEBOUNCE_MS - 5);
        assert_eq!(r.sample(false, 5), Some(Event::Confirmed(selection)));
        assert_eq!(r.sample(false, DEBOUNCE_MS), None);
    }

    #[test]
    fn cancellation_and_session_loss_discard_the_prompt_and_late_replies() {
        for disconnect in [false, true] {
            for waiting in [false, true] {
                let mut r = Rig::new(1);
                let selection = r.identify();
                if !waiting {
                    r.pending = Some(selection);
                    r.sample(false, 1);
                }
                if disconnect {
                    r.session = None;
                    r.sample(false, 1);
                } else {
                    r.press();
                    r.sample(true, CONFIRM_MS - DEBOUNCE_MS - 11);
                    assert_eq!(r.release(), None);
                }
                r.pending = Some(selection);
                r.sample(false, 1);
                assert_eq!(r.button.confirmation(), None);
                assert!(!r.button.identifying());
            }
        }
    }

    #[test]
    fn an_empty_identification_result_leaves_nothing_to_confirm() {
        let mut r = Rig::new(1);
        let mut selection = r.identify();
        selection.ecids = [0; 5];
        r.pending = Some(selection);
        r.sample(false, 1);
        assert_eq!(r.button.confirmation(), None);
        assert!(!r.button.identifying());
        assert!(r.button.notice(r.now).is_some());
        assert_eq!(r.button.notice(r.now + 2500), None);
    }

    #[test]
    fn untouched_choices_close_but_identification_waits_for_the_host() {
        let mut r = Rig::new(0b00011);
        r.tap();
        assert_eq!(r.hold(), None);
        assert_eq!(r.sample(false, IDLE_MS - 1), None);
        assert_eq!(r.button.action(), Some(Gesture::Dfu));
        assert_eq!(r.sample(false, 1), None);
        assert_eq!(r.button.action(), None);
        assert_eq!(r.selected(), None);
        assert_eq!(r.hold(), None);
        assert_eq!(r.button.marked(&r.status), 0b00011);

        let selection = r.identify();
        assert_eq!(r.sample(false, 2 * IDLE_MS), None);
        assert!(r.button.identifying());
        r.pending = Some(selection);
        r.sample(false, 1);
        assert_eq!(r.sample(false, IDLE_MS - 1), None);
        assert_eq!(r.button.confirmation(), Some(selection));
        assert_eq!(r.sample(false, 1), None);
        assert_eq!(r.button.confirmation(), None);
        r.press();
        assert_eq!(r.sample(true, CONFIRM_MS), None);
        assert_eq!(r.release(), None);

        let mut r = Rig::new(0);
        r.press();
        r.sample(true, EGG_MS);
        r.release();
        r.sample(false, IDLE_MS - 1);
        assert!(r.button.egg(r.now).is_some());
        r.sample(false, 1);
        assert_eq!(r.button.egg(r.now), None);
    }

    #[test]
    fn a_press_on_a_dark_screen_only_wakes_it() {
        let mut r = Rig::new(0b00011);
        r.dark = true;
        assert_eq!(r.tap(), None);
        assert_eq!(r.hold(), None);
        assert_eq!(r.selected(), None);
        assert_eq!(r.button.action(), None);
        assert_eq!(r.button.touched(), r.now);
        r.dark = false;
        assert_eq!(r.tap(), None);
        assert_eq!(r.selected(), Some(1));
    }

    #[test]
    fn a_ten_second_hold_starts_the_easter_egg_and_its_release_does_nothing() {
        for occupied in [0b00011, 0] {
            let mut r = Rig::new(occupied);
            r.press();
            assert_eq!(r.sample(true, EGG_MS - DEBOUNCE_MS - 1), None);
            assert_eq!(r.button.egg(r.now), None);
            assert_eq!(r.sample(true, 1), None);
            assert_eq!(r.button.egg(r.now), Some(0));
            assert_eq!(r.button.action(), None);
            assert_eq!(r.sample(true, 250), None);
            assert_eq!(r.button.egg(r.now), Some(250));
            assert_eq!(r.release(), None);
            assert_eq!(r.button.notice(r.now), None);
            assert_eq!(r.selected(), None);
            assert_eq!(r.sample(false, 5000), None);
            assert!(r.button.egg(r.now).is_some());
        }
    }

    #[test]
    fn the_next_press_ends_the_easter_egg_and_does_nothing_else() {
        let mut r = Rig::new(0b00011);
        for hold in [0, HOLD_MS, EGG_MS] {
            r.press();
            r.sample(true, EGG_MS);
            r.release();
            assert_eq!(r.sample(true, 10), None);
            assert!(r.button.egg(r.now).is_some());
            assert_eq!(r.sample(true, DEBOUNCE_MS), None);
            assert_eq!(r.button.egg(r.now), None);
            assert_eq!(r.sample(true, hold), None);
            assert_eq!(r.button.action(), None);
            assert_eq!(r.button.egg(r.now), None);
            assert_eq!(r.release(), None);
            assert_eq!(r.selected(), None);
            assert_eq!(r.button.notice(r.now), None);
        }
        assert_eq!(r.tap(), None);
        assert_eq!(r.selected(), Some(1));
        assert!(action(Gesture::Dfu, 0b00001, None)(r.run(Gesture::Dfu)));
    }

    #[test]
    fn a_hub_fault_ends_the_easter_egg_and_keeps_it_away() {
        let mut r = Rig::new(0b11111);
        r.press();
        r.sample(true, EGG_MS);
        r.release();
        assert!(r.button.egg(r.now).is_some());
        r.status.input_fault = true;
        assert_eq!(r.sample(false, 10), None);
        assert_eq!(r.button.egg(r.now), None);
        r.press();
        assert_eq!(r.sample(true, EGG_MS), None);
        assert_eq!(r.button.egg(r.now), None);
        assert_eq!(r.release(), None);
    }
}
