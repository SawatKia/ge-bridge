//! Shared code for the tray app (`ge-bridge.exe`) and the console CLI (`ge-bridge-cli.exe`).

pub mod acp;
pub mod config;
pub mod harness;
pub mod http_client;
pub mod images;
pub mod integrations;
pub mod link;
pub mod logfile;
pub mod logview;
pub mod notify;
pub mod omb;
pub mod recovery;
pub mod server;
pub mod state;
pub mod stream;
#[cfg(windows)]
pub mod tray;
