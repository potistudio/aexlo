//! Load a plugin through the bridge and time a preview loop: change a
//! parameter, render, read the output.
//!
//! ```sh
//! cargo xwin build --target x86_64-pc-windows-msvc -p aexlo-bridge --release
//! cargo run -p aexlo-bridge --example preview --release -- \
//!     target/x86_64-pc-windows-msvc/release/aexlo-bridge.exe MyEffect.aex [WIDTHxHEIGHT] [8|16|32]
//! ```
//!
//! `WINEPREFIX` is passed through.

#[cfg(not(unix))]
fn main() {
	eprintln!("the bridge client runs on Unix; run this example on Linux");
}

#[cfg(unix)]
use std::time::{Duration, Instant};

#[cfg(unix)]
use aexlo::{AnyLayer, ParamKind, ParamValue, PixelDepthKind};
#[cfg(unix)]
use aexlo_bridge::{Bridge, BridgeConfig};

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
	let args: Vec<String> = std::env::args().collect();
	let [_, server, plugin, rest @ ..] = args.as_slice() else {
		return Err("usage: preview <aexlo-bridge.exe> <plugin> [WIDTHxHEIGHT] [8|16|32]".into());
	};
	let (width, height) = match rest.first() {
		Some(size) => {
			let (w, h) = size.split_once('x').ok_or("size is WIDTHxHEIGHT")?;
			(w.parse()?, h.parse()?)
		}
		None => (1920, 1080),
	};
	let depth = match rest.get(1).map(String::as_str) {
		None | Some("8") => PixelDepthKind::U8,
		Some("16") => PixelDepthKind::U16,
		Some("32") => PixelDepthKind::F32,
		Some(other) => return Err(format!("unknown depth {other}").into()),
	};

	let started = Instant::now();
	let bridge = Bridge::spawn(BridgeConfig::wine(server))?;
	let mut fx = bridge.load(plugin)?;
	println!("spawn + load      {:?}", started.elapsed());
	for index in 0..fx.param_count() {
		println!(
			"  #{index:<3} {:<32} {:?}",
			fx.param_name(index).unwrap_or(""),
			fx.param_kind(index)
		);
	}

	let input = AnyLayer::filled(depth, width, height, [1.0, 0.25, 0.5, 0.75]);
	let t = Instant::now();
	fx.set_input_layer(input)?;
	println!("set input         {:?} ({width}x{height}, {depth:?})", t.elapsed());

	// Sweep the first slider-like parameter, if any, so each render differs.
	let swept = (0..fx.param_count()).find_map(|index| match fx.param_kind(index)? {
		ParamKind::FloatSlider | ParamKind::Slider | ParamKind::FixedSlider | ParamKind::Angle => Some((
			index,
			fx.param_kind(index)?,
			fx.param_slider_range(index).unwrap_or((0.0, 100.0)),
		)),
		_ => None,
	});
	if let Some((index, _, range)) = swept {
		println!(
			"sweeping          #{index} {} over {range:?}",
			fx.param_name(index).unwrap_or("")
		);
	}

	let mut set = Vec::new();
	let mut render = Vec::new();
	for i in 0..30 {
		if let Some((index, kind, (lo, hi))) = swept {
			let v = lo + (hi - lo) * f64::from(i) / 29.0;
			let value = match kind {
				ParamKind::FloatSlider => ParamValue::Float(v),
				ParamKind::FixedSlider => ParamValue::Fixed(v as f32),
				ParamKind::Angle => ParamValue::Angle(v as f32),
				_ => ParamValue::Slider(v as i32),
			};
			let t = Instant::now();
			fx.set_param(index, value)?;
			set.push(t.elapsed());
		}
		let t = Instant::now();
		fx.render_frame()?;
		render.push(t.elapsed());
	}
	report("set_param", set);
	report("render + output", render);
	let output = fx.output();
	println!(
		"output            {}x{} {:?}",
		output.width(),
		output.height(),
		output.kind()
	);
	println!("first pixel       {:?}", output.unit_rgba(0));
	Ok(())
}

#[cfg(unix)]
fn report(name: &str, mut samples: Vec<Duration>) {
	if samples.is_empty() {
		return;
	}
	samples.sort();
	println!(
		"{name:<17} median {:?}, max {:?} (n={})",
		samples[samples.len() / 2],
		samples[samples.len() - 1],
		samples.len()
	);
}
