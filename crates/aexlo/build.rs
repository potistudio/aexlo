fn main() {
	println!("cargo:rerun-if-env-changed=DOCS_RS");
	// Don't use `#[cfg(windows)]` here because we want to compile the C++ file even when cross-compiling from
	// non-windows targets.
	if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
		// docs.rs cross-compiles the Windows docs on a Linux host and has no `<windows.h>` for the shim.
		// `cargo doc` does not link, so leaving it out only loses the symbol, not the documentation.
		if std::env::var_os("DOCS_RS").is_some() {
			return;
		}
		cc::Build::new().file("src/seh_call.cpp").cpp(true).compile("aexlo_seh");
		println!("cargo:rerun-if-changed=src/seh_call.cpp");
	}
}
