//! The bridge server: answers one client on stdin/stdout. See the crate docs.

fn main() {
	if let Err(e) = aexlo_bridge::server::serve() {
		eprintln!("aexlo-bridge: {e}");
		std::process::exit(1);
	}
}
