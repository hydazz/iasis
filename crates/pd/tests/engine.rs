//! PD engine behaviour used by the firmware when a sink never answers.

use std::{
    cell::Cell,
    future::pending,
    pin::pin,
    task::{Context, Poll, Waker},
};

use usbpd::{
    protocol_layer::message::data::request::PowerSource,
    source::{
        device_policy_manager::{
            DevicePolicyManager, DrpDevicePolicyManager, EprDevicePolicyManager, SourceDpm,
        },
        policy_engine::Source,
    },
    timers::Timer,
};
use usbpd_traits::{Driver, DriverRxError, DriverTxError};

struct NoDelay;

impl Timer for NoDelay {
    async fn after_millis(_: u64) {}
}

/// A line where nothing answers. It blocks the engine after 200 offers.
struct Line<'a> {
    offers: &'a Cell<u32>,
}

impl Driver for Line<'_> {
    const HAS_AUTO_GOOD_CRC: bool = true;
    const HAS_AUTO_RETRY: bool = true;

    async fn wait_for_vbus(&mut self) {}

    async fn receive(&mut self, _: &mut [u8]) -> Result<usize, DriverRxError> {
        pending().await
    }

    async fn transmit(&mut self, _: &[u8]) -> Result<(), DriverTxError> {
        if self.offers.get() == 200 {
            pending::<()>().await;
        }
        self.offers.set(self.offers.get() + 1);
        Err(DriverTxError::Discarded)
    }

    async fn transmit_hard_reset(&mut self) -> Result<(), DriverTxError> {
        panic!("sent a Hard Reset");
    }
}

struct Policy<'a> {
    /// What `transition_power` returns once the engine gives up.
    result: Result<(), ()>,
    resets: &'a Cell<u32>,
}

impl DevicePolicyManager for Policy<'_> {
    async fn transition_power(&mut self, _: &PowerSource) -> Result<(), ()> {
        self.result
    }

    async fn hard_reset(&mut self) -> Result<(), ()> {
        self.resets.set(self.resets.get() + 1);
        Ok(())
    }
}

impl EprDevicePolicyManager for Policy<'_> {}
impl DrpDevicePolicyManager for Policy<'_> {}
impl SourceDpm for Policy<'_> {}

/// Offers sent and `hard_reset` calls before the engine blocks.
fn run(result: Result<(), ()>) -> (u32, u32) {
    let (offers, resets) = (Cell::new(0), Cell::new(0));
    let line = Line { offers: &offers };
    let policy = Policy {
        result,
        resets: &resets,
    };
    let mut source = Source::<_, NoDelay, _>::new(line, policy, false);
    let polled = pin!(source.run()).poll(&mut Context::from_waker(Waker::noop()));
    assert!(matches!(polled, Poll::Pending));
    (offers.get(), resets.get())
}

#[test]
fn an_error_after_unanswered_offers_starts_them_again_without_a_hard_reset() {
    assert_eq!(run(Ok(())), (51, 0));
    assert_eq!(run(Err(())), (200, 3));
}
