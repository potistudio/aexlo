//! `include/aexlo.h` is generated from this crate. This test regenerates it
//! and fails when the checked-in copy differs.
//!
//! To update the header after changing the API:
//! `AEXLO_CAPI_UPDATE_HEADER=1 cargo test -p aexlo-capi --test header`

use std::path::Path;

/// cbindgen writes a negative constant as `#define NAME -1`, and an
/// expression such as `x -NAME` then becomes `x --1`, which does not
/// compile. Wrap each such value in parentheses.
fn parenthesize_negative_defines(header: &str) -> String {
	let mut out = String::with_capacity(header.len());
	for line in header.split_inclusive('\n') {
		let (text, newline) = line.split_at(line.trim_end_matches(['\r', '\n']).len());
		match text.strip_prefix("#define ").and_then(|rest| rest.split_once(' ')) {
			Some((name, value)) if value.starts_with('-') => {
				out.push_str(&format!("#define {name} ({value})"));
			}
			_ => out.push_str(text),
		}
		out.push_str(newline);
	}
	out
}

#[test]
fn negative_defines_get_parentheses() {
	let header = "#define A -1\n#define B 2\n#define C (-3)\nint x;\n";
	assert_eq!(
		parenthesize_negative_defines(header),
		"#define A (-1)\n#define B 2\n#define C (-3)\nint x;\n"
	);
}

#[test]
fn header_matches_the_crate() {
	let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
	let config = cbindgen::Config::from_file(dir.join("cbindgen.toml")).expect("cbindgen.toml");
	let bindings = cbindgen::Builder::new()
		.with_crate(dir)
		.with_config(config)
		.generate()
		.expect("cbindgen could not generate the header");
	let mut generated = Vec::new();
	bindings.write(&mut generated);
	let generated = String::from_utf8(generated).expect("UTF-8 header");
	let generated = parenthesize_negative_defines(&generated);

	let path = dir.join("include/aexlo.h");
	if std::env::var_os("AEXLO_CAPI_UPDATE_HEADER").is_some() {
		std::fs::create_dir_all(path.parent().unwrap()).unwrap();
		std::fs::write(&path, &generated).unwrap();
		return;
	}
	let checked_in = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
	assert!(
		checked_in == generated,
		"include/aexlo.h is out of date; run \
		 `AEXLO_CAPI_UPDATE_HEADER=1 cargo test -p aexlo-capi --test header`"
	);
}
