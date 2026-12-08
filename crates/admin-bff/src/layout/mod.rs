//! Adaptive layout of storefront pages: rules over named token steps, compiled to custom
//! properties in cascade layers. See `docs/layout.md`.

pub mod api;
pub mod compile;
pub mod guard;
pub mod journal;
pub mod model;
pub mod release;
pub mod resolve;
pub mod slots;
