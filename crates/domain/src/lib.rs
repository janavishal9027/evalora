//! Domain rules and API types shared by the Evalora server and clients.
//!
//! Nothing here performs I/O, so every rule can be tested without a database,
//! a network or a screen, and the crate compiles for every platform.

pub mod api;
pub mod enums;
pub mod flow;
pub mod rbac;
pub mod scoring;
pub mod templates;
pub mod validate;
pub mod whiteboard;

pub use enums::*;
pub use validate::{ValidationErrors, Validator};
