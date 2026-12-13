//! Shared wire protocol and transports for Folio collaboration.
#![deny(missing_docs)]

pub mod device;
pub mod envelope;
pub mod frame;
pub mod handshake;
pub mod key_file;
pub mod login;
pub mod registration;
pub mod relay;
pub mod session;
pub mod tls;
pub mod transport;
pub mod websocket;
