//! Legacy source location for the low-level client.
//!
//! The compiled implementation lives in `core.rs`; keeping a re-export here
//! avoids maintaining a second startup path with divergent shard behavior.

pub use super::core::Client;
