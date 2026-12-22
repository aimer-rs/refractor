//! Support for `Cargo.toml`: reading a manifest, and what the Cargo manifest schema says of it.

pub mod check;
pub mod complete;
pub mod crates;
pub mod features;
pub mod format;
pub mod highlight;
pub mod intel;
mod local;
pub mod model;
pub mod navigate;
pub mod package;
mod registry;
pub mod scan;
pub mod schema;
pub mod source;
