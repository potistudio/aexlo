use aexlo::PluginInstance;

fn main() -> Result<(), Box<dyn std::error::Error>> {
	let path = std::path::PathBuf::from(std::env!("CARGO_MANIFEST_DIR"))
		.parent()
		.unwrap()
		.parent()
		.unwrap()
		.join("fixtures/plugins/macos/SDK_Noise.plugin/Contents/MacOS/SDK_Noise");

	let mut instance = PluginInstance::load(path)?;
	let info = instance.info();
	println!("Plugin version: {}", info.version());
	println!("Plugin out_flags: {:?}", info.out_flags());
	println!("Plugin out_flags2: {:?}", info.out_flags2());
	println!("Plugin about: {}", instance.about()?);

	Ok(())
}
