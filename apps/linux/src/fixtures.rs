//! The test state: one hub whose ports cover an empty port, a Mac in DFU, an
//! iPad restoring, a restored Mac and a faulted port.

use iasis_api::{Reply, State};

const STATE: &str = include_str!("../../../crates/api/fixtures/bench.json");

pub fn state() -> State {
    match serde_json::from_str(STATE).expect("the fixture is a state reply") {
        Reply::State(state) => *state,
        reply => panic!("the fixture is {reply:?}"),
    }
}
