#![no_std]

//! Iasis power budgets, fixed PD offers and Apple debug messages for the usbpd policy
//! engine.

pub mod apple;
pub mod cable;
pub mod input;
pub mod power;
mod source;
pub mod strikes;

pub use cable::{Cable, Rating};
pub use source::{
    Contract, Funding, Offers, Refusal, RequestError, advertisement, evaluate, fixed_contract,
    fixed_offers, host_offers, max_port_cost_mw, nominal_limit_ma, offer_budget_mw, setpoint_mv,
    valid_window, voltage_window, write_current, write_power, write_voltage,
};
