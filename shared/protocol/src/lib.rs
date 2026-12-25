//! WaveLink shared wire protocol v1 (`WLKP/1`).
//!
//! Shared normative data types, binary framing, and strict validation rules
//! interoperable byte-for-byte with the Android Kotlin `core/protocol` module.

pub mod constants;
pub mod error;
pub mod framing;
pub mod messages;
pub mod types;

pub use constants::*;
pub use error::{ProtocolError, Result};
pub use framing::{
    AudioPacketHeader, ControlFrame, ControlHeader, DiscoveryFrame, DiscoveryHeader,
};
pub use messages::*;
pub use types::*;
