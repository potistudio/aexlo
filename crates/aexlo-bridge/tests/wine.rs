//! Drives Windows fixtures through the bridge under Wine.
//!
//! Skipped unless `AEXLO_BRIDGE_SERVER` names a Windows build of
//! `aexlo-bridge` and `wine` runs it. `WINEPREFIX` is passed through. See
//! docs/wine.md.

#![cfg(unix)]

use std::path::PathBuf;

use aexlo::{AnyLayer, ParamValue, PixelDepthKind};
use aexlo_bridge::{Bridge, BridgeConfig, Error};

fn server() -> Option<PathBuf> {
	let Some(server) = std::env::var_os("AEXLO_BRIDGE_SERVER") else {
		eprintln!("skipped: set AEXLO_BRIDGE_SERVER to a Windows build of aexlo-bridge");
		return None;
	};
	Some(server.into())
}

fn fixture(name: &str) -> Option<PathBuf> {
	let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
		.join("../../fixtures/plugins/windows")
		.join(name);
	if path.is_file() {
		Some(path)
	} else {
		eprintln!("skipped: {} is not installed", path.display());
		None
	}
}

#[test]
fn renders_a_plugin_and_reads_its_output() {
	let (Some(server), Some(plugin)) = (server(), fixture("FillColor.aex")) else {
		return;
	};
	let bridge = Bridge::spawn(BridgeConfig::wine(server)).unwrap();
	let mut fx = bridge.load(&plugin).unwrap();
	assert!(fx.param_count() > 1);
	assert!(fx.supports_depth(PixelDepthKind::U8));

	fx.set_input_layer(AnyLayer::filled(PixelDepthKind::U8, 64, 48, [1.0, 0.0, 0.0, 1.0]))
		.unwrap();
	assert_eq!(fx.input_size(), (64, 48));
	// The output size is the instance's own, as with `PluginInstance`.
	fx.set_render_size(64, 48).unwrap();
	assert_eq!(fx.output_size(), (64, 48));
	fx.render_frame().unwrap();
	let output = fx.output();
	assert_eq!(
		(output.width(), output.height(), output.kind()),
		(64, 48, PixelDepthKind::U8)
	);
	let first = output.unit_rgba(0).unwrap();

	// A different input renders a different output.
	fx.set_input_layer(AnyLayer::filled(PixelDepthKind::U8, 64, 48, [1.0, 1.0, 1.0, 0.0]))
		.unwrap();
	fx.render_frame().unwrap();
	assert_ne!(fx.output().unit_rgba(0).unwrap(), first);
}

#[test]
fn a_rejected_call_leaves_the_instance_usable() {
	let (Some(server), Some(plugin)) = (server(), fixture("FillColor.aex")) else {
		return;
	};
	let bridge = Bridge::spawn(BridgeConfig::wine(server)).unwrap();
	let mut fx = bridge.load(&plugin).unwrap();
	let error = fx.set_param(9999, ParamValue::Float(1.0)).unwrap_err();
	assert!(matches!(error, Error::Plugin(_)), "{error:?}");
	fx.render_frame().unwrap();
}

#[test]
fn a_crash_while_loading_ends_the_bridge() {
	let (Some(server), Some(plugin)) = (server(), fixture("Stardust_panel.aex")) else {
		return;
	};
	let bridge = Bridge::spawn(BridgeConfig::wine(server)).unwrap();
	let error = bridge.load(&plugin).unwrap_err();
	assert!(matches!(error, Error::Crashed { .. }), "{error:?}");
	assert!(!bridge.is_alive());
	let Some(other) = fixture("FillColor.aex") else { return };
	assert!(matches!(bridge.load(other), Err(Error::Crashed { .. })));
}
