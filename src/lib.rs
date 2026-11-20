//! Funade: deploy to a server you own. One command.
//!
//! The engine is one pure decision function, [`reconcile::next`], called in a
//! loop by [`engine::Engine`]. It talks to the server only through the traits
//! in [`ports`], so it never names Docker or Caddy.

pub mod adapters;
pub mod cli;
pub mod command;
pub mod compile;
pub mod config;
pub mod contract;
pub mod daemon;
pub mod engine;
pub mod host;
pub mod model;
pub mod ports;
pub mod reconcile;
pub mod release;
pub mod scenario;
pub mod sim;
