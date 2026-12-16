use aexlo::PluginLoader;

fn main() -> Result<(), Box<dyn std::error::Error>> {
	let path = std::path::PathBuf::from(std::env!("CARGO_MANIFEST_DIR"))
		.parent()
		.unwrap()
		.parent()
		.unwrap()
		.join("fixtures/plugins/macos/SDK_Noise.plugin/Contents/MacOS/SDK_Noise");

	let instance = PluginLoader::load(path)?;
	println!("Plugin about: {}", instance.about()?);

	Ok(())
}
