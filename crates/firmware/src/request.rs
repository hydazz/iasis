//! Port command delivery and the subsequent USB observation of DFU or reboot.

use iasis_protocol::{
    Charging, CommandError, CommandResult, DebugActions, PortAction, PortCommand, PortState,
    PortStatus, Request, Usb,
};

pub fn accept(port: &mut PortStatus, command: PortCommand) -> bool {
    if port.command_result == CommandResult::Pending || command.id != port.next_command_id() {
        return false;
    }
    port.command_id = command.id;
    port.command_generation = match command.action {
        PortAction::Enable => port.generation,
        _ => command.generation,
    };
    port.command_result = CommandResult::Pending;
    true
}

pub fn complete(port: &mut PortStatus, id: u32, result: CommandResult) {
    if port.command_id == id && port.command_result == CommandResult::Pending {
        port.command_result = result;
    }
}

pub fn check_device_action(port: &PortStatus, command: PortCommand) -> Result<(), CommandError> {
    if port.generation != command.generation {
        return Err(CommandError::StaleAttachment);
    }
    // Debug USB routing is dispatched by the PD engine after the link is quiet.
    if port.restoring()
        || (port.pd_transition && matches!(command.action, PortAction::Dfu | PortAction::Reboot))
    {
        return Err(CommandError::Busy);
    }
    if !matches!(port.state, PortState::Ready | PortState::Contract) {
        return Err(CommandError::NotReady);
    }
    if !port.offers(command.action) {
        return Err(match port.debug_actions {
            DebugActions::Pending => CommandError::NotReady,
            _ => CommandError::Unsupported,
        });
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tx {
    Sent,
    Unanswered,
    Collision,
    NotSent,
}

impl Tx {
    pub fn offer_reservation(self, previous: Option<u32>, proposed: u32) -> Option<u32> {
        match self {
            Self::Sent => Some(proposed),
            // A sink that answered an earlier offer may have seen the new list.
            Self::Unanswered => previous.map(|mw| mw.max(proposed)),
            Self::Collision | Self::NotSent => previous,
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::Sent => "GoodCRC received",
            Self::Unanswered => "no GoodCRC",
            Self::Collision => "collision",
            Self::NotSent => "FIFO write rejected",
        }
    }

    pub fn result(self, action: PortAction, reply: Option<&[u32]>) -> CommandResult {
        match self {
            Self::Sent => match (action, reply.and_then(iasis_pd::apple::debug_usb_mapping)) {
                (PortAction::MapDebugUsb, Some(true))
                | (PortAction::UnmapDebugUsb, Some(false)) => CommandResult::Complete,
                (PortAction::MapDebugUsb | PortAction::UnmapDebugUsb, Some(_)) => {
                    CommandResult::Failed(CommandError::Mapping)
                }
                _ => CommandResult::Acknowledged,
            },
            Self::Unanswered => CommandResult::Unconfirmed,
            Self::NotSent | Self::Collision => CommandResult::Failed(CommandError::Transmission),
        }
    }
}

/// A reboot can disconnect the target for about 1 second. Allow time for it to return.
pub const VACANT_MS: u64 = 3000;

/// An empty port can be set up before plugging a device in. Once attached,
/// keep the setting across short CC breaks, including an explicit reconnect.
#[derive(Clone, Copy, Default)]
pub struct ChargeSetting {
    pub charging: Charging,
    expires: u64,
    last_attached: Option<u64>,
}

impl ChargeSetting {
    pub fn new(charging: Charging, attached: bool, now: u64) -> Self {
        Self {
            charging,
            expires: now + 600_000,
            last_attached: attached.then_some(now),
        }
    }

    pub fn update(&mut self, port: &PortStatus, now: u64) {
        if self.charging == Charging::Automatic {
            return;
        }
        if port.orientation.is_some() {
            self.last_attached = Some(now);
        }
        if !port.enabled
            || now >= self.expires
            || self
                .last_attached
                .is_some_and(|at| now.saturating_sub(at) >= VACANT_MS)
        {
            *self = Self::default();
        }
    }
}

pub fn check_power(port: &PortStatus, now: u64, command: PortCommand) -> Result<(), CommandError> {
    if port.generation != command.generation {
        return Err(CommandError::StaleAttachment);
    }
    if !port.can_switch(now) {
        return Err(CommandError::Busy);
    }
    if command.action == PortAction::Disable {
        return Ok(());
    }
    if !port.enabled || port.error.is_some() {
        return Err(CommandError::NotReady);
    }
    match command.action {
        PortAction::Reconnect if !port.powered_attachment() || port.pd_transition => {
            Err(CommandError::NotReady)
        }
        PortAction::Charge(Charging::Limit(w) | Charging::Priority(w))
            if !(5..=60).contains(&w) =>
        {
            Err(CommandError::Unsupported)
        }
        _ => Ok(()),
    }
}

#[derive(Clone, Copy, Default)]
pub struct Tracker {
    request: Option<Request>,
    generation: u32,
    /// Attachment generation after the target has had time to reattach.
    settled: Option<u32>,
    vacant_since: Option<u64>,
}

impl Tracker {
    pub fn sent(action: PortAction, generation: u32, now: u64) -> Self {
        Self {
            request: Some(Request { action, at_ms: now }),
            generation,
            ..Self::default()
        }
    }

    pub fn holds_feed(&self, generation: u32, now: u64) -> bool {
        self.generation == generation && self.request.is_some_and(|r| r.pending(now))
    }

    pub fn request(&self) -> Option<Request> {
        self.request
    }

    pub fn update(&mut self, port: &PortStatus, now: u64) {
        let Some(request) = self.request else { return };
        let dfu = request.action == PortAction::Dfu;
        let seen_dfu = dfu && port.observed.is_some_and(|seen| seen.dfu());
        let unplugged = if port.occupied() {
            self.vacant_since = None;
            false
        } else {
            now.saturating_sub(*self.vacant_since.get_or_insert(now)) >= VACANT_MS
        };
        let done =
            if port.error.is_some() || !port.enabled || port.restoring() || seen_dfu || unplugged {
                true
            } else if request.pending(now) {
                false
            } else if !dfu || port.observed.is_some_and(|seen| seen.usb != Usb::Absent) {
                true
            } else {
                // Keep an unverified DFU request on its settled attachment.
                match self.settled {
                    Some(generation) => generation != port.generation,
                    None if port.occupied() => {
                        self.settled = Some(port.generation);
                        false
                    }
                    None => true,
                }
            };
        if done {
            *self = Self::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iasis_protocol::{
        AppleMode, DEBUG_USB, DFU_USB, Observed, OperationPhase, OperationStatus, PortError,
        REQUEST_MS,
    };

    #[test]
    fn each_port_keeps_its_command_pending_until_the_exchange_ends() {
        let [first, other, ..] = iasis_protocol::Port::ALL;
        let command = PortCommand {
            id: 1,
            port: first,
            generation: 3,
            action: PortAction::MapDebugUsb,
        };
        let next = PortCommand { id: 2, ..command };
        let mut first = attached(3);
        let mut other_port = attached(3);
        assert!(accept(&mut first, command));
        assert!(!accept(&mut first, next));
        assert_eq!(first.command_result, CommandResult::Pending);
        assert!(accept(
            &mut other_port,
            PortCommand {
                port: other,
                ..command
            }
        ));
        complete(&mut other_port, 1, Tx::Sent.result(PortAction::Dfu, None));
        assert_eq!(other_port.command_result, CommandResult::Acknowledged);

        let pins = [0x05ac_8052, 0x910c_0000, 0x4606_0000, 0, 0];
        complete(&mut first, 1, Tx::Sent.result(command.action, Some(&pins)));
        assert_eq!(first.command_result, CommandResult::Complete);
        complete(&mut first, 1, CommandResult::Unconfirmed);
        assert_eq!(first.command_result, CommandResult::Complete);
        assert!(!accept(&mut first, command));
        assert!(accept(&mut first, next));
        complete(&mut first, 1, CommandResult::Complete);
        assert_eq!(first.command_result, CommandResult::Pending);
        complete(&mut first, 2, Tx::Unanswered.result(next.action, None));
        first.generation += 1;
        assert_eq!(first.attachment_result(), CommandResult::Idle);
        assert_eq!(
            (first.command_id, first.command_result),
            (2, CommandResult::Unconfirmed)
        );
    }

    #[test]
    fn debug_usb_mapping_can_queue_during_pd_negotiation() {
        let mut port = attached(3);
        port.pd_transition = true;
        port.debug_actions =
            DebugActions::Listed([DEBUG_USB, DFU_USB, 0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0]);
        let mut command = PortCommand {
            id: 1,
            port: iasis_protocol::Port::ALL[0],
            generation: 3,
            action: PortAction::MapDebugUsb,
        };
        for action in [PortAction::MapDebugUsb, PortAction::UnmapDebugUsb] {
            command.action = action;
            assert_eq!(check_device_action(&port, command), Ok(()));
        }
        for action in [PortAction::Dfu, PortAction::Reboot] {
            command.action = action;
            assert_eq!(check_device_action(&port, command), Err(CommandError::Busy));
        }
        command.action = PortAction::MapDebugUsb;
        port.operation = Some(OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 1,
            phase: OperationPhase::Running,
            progress: 0,
        });
        assert_eq!(check_device_action(&port, command), Err(CommandError::Busy));
        command.generation += 1;
        assert_eq!(
            check_device_action(&port, command),
            Err(CommandError::StaleAttachment)
        );
    }

    #[test]
    fn mapping_distinguishes_pin_state_delivery_and_failure_to_send() {
        let action = PortAction::UnmapDebugUsb;
        let mapped = [0x05ac_8052, 0x910c_0000, 0x4606_0000, 0, 0];
        assert_eq!(
            Tx::Sent.result(action, Some(&mapped)),
            CommandResult::Failed(CommandError::Mapping)
        );
        assert_eq!(
            Tx::Sent.result(action, Some(&mapped[..1])),
            CommandResult::Acknowledged
        );
        assert_eq!(
            Tx::Unanswered.result(action, None),
            CommandResult::Unconfirmed
        );
        for sent in [Tx::Collision, Tx::NotSent] {
            assert_eq!(
                sent.result(action, None),
                CommandResult::Failed(CommandError::Transmission)
            );
        }
    }

    fn attached(generation: u32) -> PortStatus {
        PortStatus {
            enabled: true,
            state: PortState::Contract,
            generation,
            ..PortStatus::default()
        }
    }

    #[test]
    fn charge_settings_survive_brief_breaks_and_expire_even_on_an_empty_port() {
        let empty = PortStatus {
            enabled: true,
            ..Default::default()
        };
        let connected = PortStatus {
            orientation: Some(iasis_protocol::Orientation::Cc1),
            ..attached(1)
        };
        let setting = Charging::Priority(30);
        let mut policy = ChargeSetting::new(setting, false, 0);
        policy.update(&empty, 30_000);
        assert_eq!(policy.charging, setting);
        policy.update(&connected, 31_000);
        policy.update(&empty, 31_100);
        policy.update(&connected, 31_200);
        policy.update(&empty, 32_000);
        assert_eq!(policy.charging, setting);
        policy.update(&empty, 35_000 + VACANT_MS);
        assert_eq!(policy.charging, Charging::Automatic);
        let mut policy = ChargeSetting::new(setting, false, 100);
        policy.update(&empty, 600_100);
        assert_eq!(policy.charging, Charging::Automatic);
    }

    #[test]
    fn reconnect_requires_the_same_ready_idle_attachment() {
        let mut port = attached(3);
        let command = PortCommand {
            port: iasis_protocol::Port::ALL[0],
            generation: 3,
            id: 1,
            action: PortAction::Reconnect,
        };
        assert_eq!(check_power(&port, 0, command), Ok(()));
        assert_eq!(
            check_power(
                &port,
                0,
                PortCommand {
                    generation: 2,
                    ..command
                }
            ),
            Err(CommandError::StaleAttachment)
        );
        port.request = dfu().request();
        assert_eq!(check_power(&port, 1000, command), Err(CommandError::Busy));
        assert_eq!(check_power(&port, 1000 + REQUEST_MS, command), Ok(()));
        port.request = None;
        port.pd_transition = true;
        assert_eq!(check_power(&port, 0, command), Err(CommandError::NotReady));
        port.pd_transition = false;
        port.faults = Some(iasis_protocol::PortFaults {
            cc: true,
            power: false,
        });
        assert_eq!(check_power(&port, 0, command), Err(CommandError::NotReady));
        port.faults = None;
        port.state = PortState::Unattached;
        assert_eq!(check_power(&port, 0, command), Err(CommandError::NotReady));
        assert_eq!(
            check_power(
                &port,
                0,
                PortCommand {
                    action: PortAction::Charge(Charging::Limit(4)),
                    ..command
                }
            ),
            Err(CommandError::Unsupported)
        );
    }

    fn seen(mode: AppleMode) -> Option<Observed> {
        Some(Observed {
            usb: Usb::Apple(mode),
            ecid: Some(1),
        })
    }

    fn dfu() -> Tracker {
        Tracker::sent(PortAction::Dfu, 3, 1000)
    }

    #[test]
    fn a_host_that_sees_dfu_settles_the_request_at_once() {
        for mode in [AppleMode::Dfu, AppleMode::KisDfu] {
            let mut tracker = dfu();
            let mut port = attached(3);
            tracker.update(&port, 1100);
            assert!(tracker.holds_feed(3, 1100));
            assert!(!tracker.holds_feed(4, 1100));
            assert!(!tracker.holds_feed(3, 1000 + REQUEST_MS));
            port.observed = seen(mode);
            tracker.update(&port, 1200);
            assert!(!tracker.holds_feed(3, 1200));
            assert_eq!(tracker.request(), None);
        }
    }

    #[test]
    fn another_mode_counts_only_once_the_target_has_had_time_to_act() {
        for mode in [AppleMode::Booted, AppleMode::Kis, AppleMode::PortDfu] {
            let mut tracker = dfu();
            let mut port = attached(3);
            port.observed = seen(mode);
            tracker.update(&port, 1000 + REQUEST_MS - 1);
            assert!(tracker.request().is_some());
            tracker.update(&port, 1000 + REQUEST_MS);
            assert_eq!(tracker.request(), None);
        }
    }

    #[test]
    fn dfu_nobody_can_see_stays_unverified_for_its_attachment() {
        let absent = Some(Observed {
            usb: Usb::Absent,
            ecid: None,
        });
        for observed in [None, absent] {
            let mut tracker = dfu();
            let mut port = attached(5);
            port.observed = observed;
            tracker.update(&port, 1000 + REQUEST_MS);
            tracker.update(&port, 600_000);
            assert!(tracker.request().is_some());
            assert!(!tracker.request().unwrap().pending(600_000));
            port.generation = 6;
            tracker.update(&port, 600_001);
            assert_eq!(tracker.request(), None);
        }
    }

    #[test]
    fn an_unplugged_target_takes_its_request_with_it() {
        let mut tracker = dfu();
        let mut port = attached(3);
        tracker.update(&port, 1100);
        port.state = PortState::Unattached;
        tracker.update(&port, 1200);
        tracker.update(&port, 2200);
        port = attached(5);
        tracker.update(&port, 2300);
        assert!(tracker.request().is_some());
        port.state = PortState::Unattached;
        tracker.update(&port, 3000);
        tracker.update(&port, 5999);
        assert!(tracker.request().is_some());
        tracker.update(&port, 6000);
        assert_eq!(tracker.request(), None);
    }

    #[test]
    fn a_reboot_lasts_as_long_as_the_target_takes() {
        let mut tracker = Tracker::sent(PortAction::Reboot, 3, 1000);
        let mut port = attached(3);
        port.observed = seen(AppleMode::Dfu);
        tracker.update(&port, 1000 + REQUEST_MS - 1);
        assert!(tracker.request().is_some());
        tracker.update(&port, 1000 + REQUEST_MS);
        assert_eq!(tracker.request(), None);
    }

    #[test]
    fn a_fault_a_disabled_port_or_a_running_restore_ends_the_request() {
        let changes: [fn(&mut PortStatus); 3] = [
            |port| port.error = Some(PortError::Voltage),
            |port| port.enabled = false,
            |port| {
                port.operation = Some(OperationStatus {
                    kind: iasis_protocol::JobKind::Restore,
                    ecid: 1,
                    phase: OperationPhase::Running,
                    progress: 0,
                })
            },
        ];
        for change in changes {
            let mut tracker = dfu();
            let mut port = attached(3);
            change(&mut port);
            tracker.update(&port, 1001);
            assert_eq!(tracker.request(), None);
        }
    }

    #[test]
    fn a_restore_being_prepared_keeps_the_request_it_sent() {
        let mut tracker = dfu();
        let mut port = attached(3);
        port.operation = Some(OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 1,
            phase: OperationPhase::Preparing,
            progress: 0,
        });
        tracker.update(&port, 1001);
        assert!(tracker.request().is_some());
    }
}
#[test]
fn an_unanswered_offer_to_an_established_sink_stays_funded() {
    let no_charging = Tx::Sent.offer_reservation(None, 0);
    assert_eq!(no_charging, Some(0));
    let uncertain = Tx::Unanswered.offer_reservation(no_charging, 16_740);
    assert_eq!(uncertain, Some(16_740));
    assert_eq!(
        Tx::Unanswered.offer_reservation(uncertain, 4_720),
        uncertain
    );
    assert_eq!(
        Tx::Collision.offer_reservation(uncertain, 20_000),
        uncertain
    );
    assert_eq!(Tx::Sent.offer_reservation(uncertain, 4_720), Some(4_720));
    assert_eq!(Tx::Unanswered.offer_reservation(None, 16_740), None);
}
