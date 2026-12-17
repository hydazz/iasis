//! Apple debug discovery, commands and USB routing on an attached port.

use embassy_time::{Duration, Instant, Timer};
use iasis_firmware::request::{self, Tracker, Tx};
use iasis_pd::apple::{self, Discovery};
use iasis_protocol::{
    AppleMode, CommandError, CommandResult, DebugActions, PortAction, PortCommand, PortError, Usb,
};

use super::{Policy, Port, now_ms};
use crate::log::log;

/// Report no Apple debug actions without a contract by then. Keep offering in case the sink
/// is slow.
const PD_SILENT: Duration = Duration::from_secs(1);
/// Apple sinks can request again about 100 ms after PS_RDY. Leave a quiet interval before
/// Apple debug traffic.
const DEBUG_QUIET: Duration = Duration::from_millis(300);
const ACTION_ASK_SPACING: Duration = Duration::from_millis(250);

pub(super) enum Exchange {
    Command(PortCommand),
    Discover,
}

impl Policy<'_, '_> {
    /// A queued command takes priority. Discovery needs only a quiet contract and can
    /// identify actions before a device enumerates on USB.
    pub(super) fn next_debug_exchange(&self) -> Option<(Instant, Exchange)> {
        let port = self.port;
        let quiet = port.quiet.get() + DEBUG_QUIET;
        if let Some((command, _)) = port.shared.action.get() {
            return Some((quiet, Exchange::Command(command)));
        }
        if port.status().command_result == CommandResult::Pending
            || !matches!(port.discovery.get(), Discovery::Asking { .. })
        {
            return None;
        }
        Some((quiet.max(self.ask_due), Exchange::Discover))
    }

    pub(super) async fn exchange(&mut self, exchange: Exchange) -> Result<(), PortError> {
        match exchange {
            Exchange::Command(command) => self.port.dispatch(command).await,
            Exchange::Discover => {
                self.port.discover().await?;
                self.ask_due = Instant::now() + ACTION_ASK_SPACING;
                Ok(())
            }
        }
    }
}

impl Port<'_> {
    pub(super) fn reset_debug_discovery(&self) {
        self.discovery.set(Discovery::START);
        self.update(|status| status.debug_actions = DebugActions::Pending);
    }

    pub(super) fn debug_silence_deadline(&self) -> Option<Instant> {
        if self.contract.get().is_some() || self.status().debug_actions != DebugActions::Pending {
            return None;
        }
        let due = self.quiet.get() + PD_SILENT;
        if Instant::now() < due {
            return Some(due);
        }
        self.update(|status| status.debug_actions = DebugActions::Silent);
        None
    }

    /// A reboot out of Debug USB DFU can leave the USB 2 pair mapped to the debug
    /// controller. Reattach only after the host sees DFU end.
    pub(super) fn debug_usb_held(&self) -> bool {
        if !self.leave_debug_dfu.get() {
            return false;
        }
        let port = self.shared.snapshot();
        if port.operating()
            || !port.request.is_some_and(|request| {
                request.action == PortAction::Reboot && request.pending(now_ms())
            })
        {
            self.leave_debug_dfu.set(false);
            return false;
        }
        port.observed
            .is_some_and(|seen| seen.usb == Usb::Apple(AppleMode::Kis))
    }

    async fn discover(&self) -> Result<(), PortError> {
        let (sent, reply) = self
            .phy
            .ask_debug(&apple::ACTION_LIST, apple::Reply::Actions, true)
            .await?;
        let listed = reply.as_deref().and_then(apple::actions);
        let discovery = self
            .discovery
            .get()
            .take(!matches!(sent, Tx::Collision | Tx::NotSent), listed);
        self.discovery.set(discovery);
        let result = match discovery {
            Discovery::Asking { .. } => return Ok(()),
            Discovery::Listed(list) => DebugActions::Listed(list),
            Discovery::Silent => DebugActions::Silent,
        };
        log!(Info, port self.index, "Apple debug actions: {result}");
        self.update(|status| status.debug_actions = result);
        Ok(())
    }

    async fn dispatch(&self, command: PortCommand) -> Result<(), PortError> {
        if command.action != PortAction::Reboot {
            self.phy.send_debug(&apple::PROBE).await?;
            Timer::after_millis(20).await;
        }
        if self.status().command_id == command.id && self.shared.action.take().is_some() {
            self.send_action.signal(command);
        }
        Ok(())
    }

    // Ready can be interrupted by SOP traffic. Once dispatched, the port owns the action
    // through the PHY response or deadline.
    pub(super) async fn send_actions(&self) -> PortError {
        loop {
            let command = self.send_action.wait().await;
            self.transmitting.set(Some(command));
            if let Err(error) = self.signal(command).await {
                return error;
            }
            self.transmitting.set(None);
            self.shared.reoffer.signal(());
        }
    }

    async fn signal(&self, command: PortCommand) -> Result<(), PortError> {
        let action = command.action;
        let words: &[u32] = match action {
            PortAction::Dfu => &apple::DFU,
            PortAction::MapDebugUsb => &apple::MAP_DEBUG_USB,
            PortAction::UnmapDebugUsb => &apple::UNMAP_DEBUG_USB,
            PortAction::Reboot => &apple::REBOOT,
            PortAction::Enable
            | PortAction::Disable
            | PortAction::Reconnect
            | PortAction::Charge(_) => {
                self.update(|status| {
                    request::complete(
                        status,
                        command.id,
                        CommandResult::Failed(CommandError::Unsupported),
                    );
                });
                return Ok(());
            }
        };
        let mapping = matches!(action, PortAction::MapDebugUsb | PortAction::UnmapDebugUsb);
        let leave_debug_dfu = action == PortAction::Reboot
            && self
                .shared
                .snapshot()
                .observed
                .is_some_and(|seen| seen.usb == Usb::Apple(AppleMode::KisDfu));
        let tracker = self.shared.tracker.get();
        if !mapping {
            self.shared
                .tracker
                .set(Tracker::sent(action, command.generation, now_ms()));
        }
        let (sent, reply) = self
            .phy
            .ask_debug(words, apple::Reply::Performed, mapping)
            .await?;
        let result = sent.result(action, reply.as_deref());
        log!(Info, port self.index, "{action} command: {result}");
        self.update(|status| request::complete(status, command.id, result));
        self.leave_debug_dfu
            .set(leave_debug_dfu && sent == Tx::Sent);
        if matches!(result, CommandResult::Failed(_)) {
            self.shared.tracker.set(tracker);
        }
        Ok(())
    }
}
