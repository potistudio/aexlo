//! Drive After Effects plugins that aexlo hosts in another process.
//!
//! The main use is a Linux program that drives Windows plugins: the server
//! (`aexlo-bridge`, built for Windows) runs under Wine and hosts the plugins
//! with aexlo, and the program talks to it through `Bridge` and
//! `RemoteInstance`. Requests travel over the server's stdin and stdout;
//! frames travel through shared memory files that both sides map.
//!
//! The client side is Unix-only: the server binary is what runs on Windows.
//!
//! ```no_run
//! # #[cfg(unix)] {
//! use aexlo::{Depth8, Layer, ParamValue};
//! use aexlo_bridge::{Bridge, BridgeConfig};
//!
//! let bridge = Bridge::spawn(BridgeConfig::wine("aexlo-bridge.exe"))?;
//! let mut fx = bridge.load("MyEffect.aex")?;
//! fx.set_input_layer(Layer::<Depth8>::black(1920, 1080))?;
//! fx.set_param(1, ParamValue::Float(0.5))?;
//! fx.render_frame()?;
//! let output = fx.output();
//! # }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

pub mod protocol;
pub mod server;
mod shm;

#[cfg(unix)]
mod client;

#[cfg(unix)]
pub use client::{Bridge, BridgeConfig, Error, RemoteInstance, Result};
pub use protocol::{Description, ParamDescription, Sizes};
