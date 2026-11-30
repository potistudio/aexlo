//! The client: starts a server and drives the plugins it loads.

use std::fmt;
use std::io::{self, BufRead, BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use aexlo::{AnyLayer, ParamKind, ParamValue, PixelDepthKind, Time};

use crate::protocol::{self, Call, Description, Frame, Reply, Request, Response, bytes_per_pixel};
use crate::shm::Mapping;

/// Why a bridge call failed.
#[derive(Debug)]
pub enum Error {
	/// The server could not be started.
	Spawn(io::Error),
	/// The server is gone: it crashed (usually inside a plugin) or was
	/// killed. Every later call on the same [`Bridge`] fails the same way.
	Crashed {
		/// How it ended, as far as the client can tell.
		reason: String,
		/// What it wrote to stderr.
		logs: String,
	},
	/// The plugin or aexlo rejected the call. The instance is still usable.
	Plugin(String),
	/// A shared memory file could not be made, or the server answered
	/// something the client did not expect.
	Bridge(String),
}

impl fmt::Display for Error {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Spawn(e) => write!(f, "starting the bridge server: {e}"),
			Self::Crashed { reason, logs } if logs.trim().is_empty() => write!(f, "the bridge server {reason}"),
			Self::Crashed { reason, logs } => write!(f, "the bridge server {reason}: {}", logs.trim()),
			Self::Plugin(message) => f.write_str(message),
			Self::Bridge(message) => f.write_str(message),
		}
	}
}

impl std::error::Error for Error {}

/// Result of a bridge call.
pub type Result<T> = std::result::Result<T, Error>;

/// How to start the server.
#[derive(Debug, Clone)]
pub struct BridgeConfig {
	/// The server executable: a Windows build of `aexlo-bridge` under Wine,
	/// or a native build.
	pub server: PathBuf,
	/// Run it with this Wine binary; `None` runs it directly.
	pub wine: Option<PathBuf>,
	/// `WINEPREFIX` for the server; `None` inherits this process's.
	pub prefix: Option<PathBuf>,
	/// Directory for the shared memory files. Under Wine it must be one the
	/// server can reach through a drive letter (Wine maps `/` to `Z:`).
	pub shm_dir: PathBuf,
}

impl BridgeConfig {
	/// Run the Windows build at `server` under `wine` from `PATH`.
	pub fn wine(server: impl Into<PathBuf>) -> Self {
		Self {
			server: server.into(),
			wine: Some("wine".into()),
			prefix: None,
			shm_dir: default_shm_dir(),
		}
	}

	/// Run a native build at `server` directly.
	pub fn native(server: impl Into<PathBuf>) -> Self {
		Self {
			server: server.into(),
			wine: None,
			prefix: None,
			shm_dir: default_shm_dir(),
		}
	}

	/// Use this `WINEPREFIX`.
	#[must_use]
	pub fn prefix(mut self, prefix: impl Into<PathBuf>) -> Self {
		self.prefix = Some(prefix.into());
		self
	}

	/// Use this Wine binary instead of `wine` from `PATH`.
	#[must_use]
	pub fn wine_binary(mut self, wine: impl Into<PathBuf>) -> Self {
		self.wine = Some(wine.into());
		self
	}
}

fn default_shm_dir() -> PathBuf {
	let shm = Path::new("/dev/shm");
	if shm.is_dir() {
		shm.to_path_buf()
	} else {
		std::env::temp_dir()
	}
}

/// One server process. Load any number of plugins into it; they share its
/// fate if one of them crashes, so load plugins that must survive each other
/// into separate bridges.
#[derive(Clone)]
pub struct Bridge {
	shared: Arc<Shared>,
}

struct Shared {
	connection: Mutex<Connection>,
	config: BridgeConfig,
	next_instance: AtomicU32,
	next_shm: AtomicU32,
}

struct Connection {
	child: Child,
	input: BufWriter<ChildStdin>,
	output: BufReader<ChildStdout>,
	logs: Arc<Mutex<String>>,
	next_id: u64,
	/// Set once the server is gone: why, and its logs.
	dead: Option<(String, String)>,
}

impl Bridge {
	/// Start a server.
	///
	/// # Errors
	/// [`Error::Spawn`] when the process cannot be started.
	pub fn spawn(config: BridgeConfig) -> Result<Self> {
		let mut command = match &config.wine {
			Some(wine) => {
				let mut command = Command::new(wine);
				command.arg(&config.server);
				command
			}
			None => Command::new(&config.server),
		};
		if let Some(prefix) = &config.prefix {
			command.env("WINEPREFIX", prefix);
		}
		if config.wine.is_some() && std::env::var_os("WINEDEBUG").is_none() {
			command.env("WINEDEBUG", "-all");
		}
		let mut child = command
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.spawn()
			.map_err(Error::Spawn)?;
		let input = BufWriter::new(child.stdin.take().expect("piped"));
		let output = BufReader::new(child.stdout.take().expect("piped"));
		let stderr = child.stderr.take().expect("piped");
		let logs = Arc::new(Mutex::new(String::new()));
		{
			let logs = logs.clone();
			std::thread::spawn(move || {
				let mut reader = BufReader::new(stderr);
				let mut line = String::new();
				while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
					if let Ok(mut logs) = logs.lock() {
						logs.push_str(&line);
					}
					line.clear();
				}
			});
		}
		Ok(Self {
			shared: Arc::new(Shared {
				connection: Mutex::new(Connection {
					child,
					input,
					output,
					logs,
					next_id: 1,
					dead: None,
				}),
				config,
				next_instance: AtomicU32::new(1),
				next_shm: AtomicU32::new(1),
			}),
		})
	}

	/// Load the plugin at `path` (a Linux path; it is translated for Wine)
	/// and run its setup commands.
	///
	/// # Errors
	/// [`Error::Plugin`] when it does not load; [`Error::Crashed`] when the
	/// server dies trying.
	pub fn load(&self, path: impl AsRef<Path>) -> Result<RemoteInstance> {
		let path = std::path::absolute(path.as_ref()).map_err(|e| Error::Bridge(e.to_string()))?;
		let id = self.shared.next_instance.fetch_add(1, Ordering::Relaxed);
		let call = Call::Load {
			instance: id,
			path: self.server_path(&path),
		};
		let description = match self.call(call)? {
			Reply::Description(description) => description,
			other => return Err(unexpected(&other)),
		};
		let output = AnyLayer::filled(PixelDepthKind::U8, 1, 1, [0.0; 4]);
		Ok(RemoteInstance {
			bridge: self.clone(),
			id,
			description,
			time: Time::default(),
			output,
			input_shm: None,
			output_shm: None,
		})
	}

	/// Whether the server is still running.
	pub fn is_alive(&self) -> bool {
		self.shared.connection.lock().is_ok_and(|c| c.dead.is_none())
	}

	fn call(&self, call: Call) -> Result<Reply> {
		let mut connection = self
			.shared
			.connection
			.lock()
			.map_err(|_| Error::Bridge("bridge lock poisoned".into()))?;
		connection.call(call)
	}

	/// `path` as the server sees it.
	fn server_path(&self, path: &Path) -> String {
		match self.shared.config.wine {
			Some(_) => wine_path(path),
			None => path.to_string_lossy().into_owned(),
		}
	}

	/// A new shared memory file of at least `len` bytes.
	fn new_shm(&self, len: usize) -> Result<Shm> {
		let n = self.shared.next_shm.fetch_add(1, Ordering::Relaxed);
		let path = self
			.shared
			.config
			.shm_dir
			.join(format!("aexlo-bridge-{}-{n}", std::process::id()));
		let mapping = Mapping::create(&path, len.max(1))
			.map_err(|e| Error::Bridge(format!("creating {}: {e}", path.display())))?;
		let server_path = self.server_path(&path);
		Ok(Shm {
			path,
			server_path,
			mapping,
			bridge: self.clone(),
		})
	}
}

impl Drop for Shared {
	fn drop(&mut self) {
		if let Ok(connection) = self.connection.get_mut() {
			if connection.dead.is_none() {
				let _ = connection.call(Call::Shutdown);
			}
			let _ = connection.child.kill();
			let _ = connection.child.wait();
		}
	}
}

impl Connection {
	fn call(&mut self, call: Call) -> Result<Reply> {
		if let Some((reason, logs)) = &self.dead {
			return Err(Error::Crashed {
				reason: reason.clone(),
				logs: logs.clone(),
			});
		}
		let id = self.next_id;
		self.next_id += 1;
		let sent = protocol::write(&mut self.input, &Request { id, call });
		let response = sent.and_then(|()| protocol::read::<Response>(&mut self.output));
		match response {
			Ok(Some(response)) if response.id == id => response.result.map_err(Error::Plugin),
			Ok(Some(response)) => Err(Error::Bridge(format!(
				"answer to request {} while waiting for {id}",
				response.id
			))),
			Ok(None) => Err(self.died("exited")),
			Err(e) => Err(self.died(&format!("stopped answering ({e})"))),
		}
	}

	/// Record that the server is gone and describe how.
	fn died(&mut self, fallback: &str) -> Error {
		let reason = match self.child.wait() {
			Ok(status) => match status.code() {
				// Under Wine, a crash's exception code arrives cut to its low
				// byte: an access violation (0xC0000005) exits with status 5.
				Some(code) => format!("exited with status {code}"),
				None => format!("{fallback} ({status})"),
			},
			Err(_) => fallback.to_owned(),
		};
		// Give the stderr thread a moment to collect the last lines.
		std::thread::sleep(std::time::Duration::from_millis(50));
		let logs = self.logs.lock().map(|logs| logs.clone()).unwrap_or_default();
		self.dead = Some((reason.clone(), logs.clone()));
		Error::Crashed { reason, logs }
	}
}

/// `path` as Wine sees it: the `Z:` drive maps `/`.
fn wine_path(path: &Path) -> String {
	format!("Z:{}", path.to_string_lossy().replace('/', "\\"))
}

fn unexpected(reply: &Reply) -> Error {
	Error::Bridge(format!("unexpected answer from the bridge server: {reply:?}"))
}

/// A shared memory file the client created.
struct Shm {
	path: PathBuf,
	server_path: String,
	mapping: Mapping,
	bridge: Bridge,
}

impl Drop for Shm {
	fn drop(&mut self) {
		if self.bridge.is_alive() {
			let _ = self.bridge.call(Call::Release {
				shm: self.server_path.clone(),
			});
		}
		let _ = std::fs::remove_file(&self.path);
	}
}

/// A plugin loaded into a [`Bridge`]'s server. Mirrors the parts of
/// [`aexlo::PluginInstance`] that make sense across processes.
pub struct RemoteInstance {
	bridge: Bridge,
	id: u32,
	description: Description,
	time: Time,
	/// The last rendered output, copied out of shared memory.
	output: AnyLayer,
	input_shm: Option<Shm>,
	output_shm: Option<Shm>,
}

impl RemoteInstance {
	/// The bridge this instance lives in.
	pub fn bridge(&self) -> &Bridge {
		&self.bridge
	}

	/// What the plugin declared at load, as [`Description`].
	pub fn description(&self) -> &Description {
		&self.description
	}

	/// [`aexlo::PluginInstance::param_count`].
	pub fn param_count(&self) -> usize {
		self.description.params.len()
	}

	/// [`aexlo::PluginInstance::param_name`].
	pub fn param_name(&self, index: usize) -> Option<&str> {
		self.description.params.get(index).map(|p| p.name.as_str())
	}

	/// [`aexlo::PluginInstance::param_kind`].
	pub fn param_kind(&self, index: usize) -> Option<ParamKind> {
		self.description.params.get(index).and_then(|p| p.kind)
	}

	/// [`aexlo::PluginInstance::param_slider_range`].
	pub fn param_slider_range(&self, index: usize) -> Option<(f64, f64)> {
		self.description.params.get(index).and_then(|p| p.range)
	}

	/// [`aexlo::PluginInstance::param_choices`].
	pub fn param_choices(&self, index: usize) -> Option<&[String]> {
		self.description.params.get(index).and_then(|p| p.choices.as_deref())
	}

	/// [`aexlo::PluginInstance::param_hidden`] as of load.
	pub fn param_hidden(&self, index: usize) -> bool {
		self.description.params.get(index).is_some_and(|p| p.hidden)
	}

	/// [`aexlo::PluginInstance::param_indices`].
	pub fn param_indices(&self, name: &str) -> Vec<usize> {
		(0..self.param_count())
			.filter(|&i| self.param_name(i) == Some(name))
			.collect()
	}

	/// [`aexlo::PluginInstance::supports_depth`].
	pub fn supports_depth(&self, depth: PixelDepthKind) -> bool {
		self.description.depths.contains(&depth)
	}

	/// [`aexlo::PluginInstance::supports_smart_render`].
	pub fn supports_smart_render(&self) -> bool {
		self.description.smart_render
	}

	/// [`aexlo::PluginInstance::supports_gpu`].
	pub fn supports_gpu(&self) -> bool {
		self.description.gpu
	}

	/// [`aexlo::PluginInstance::input_size`].
	pub fn input_size(&self) -> (u32, u32) {
		self.description.sizes.input
	}

	/// [`aexlo::PluginInstance::output_size`].
	pub fn output_size(&self) -> (u32, u32) {
		self.description.sizes.output
	}

	/// [`aexlo::PluginInstance::get_param`].
	///
	/// # Errors
	/// When the server is gone.
	pub fn get_param(&self, index: usize) -> Result<Option<ParamValue>> {
		match self.bridge.call(Call::GetParam {
			instance: self.id,
			index,
		})? {
			Reply::Param(value) => Ok(value),
			other => Err(unexpected(&other)),
		}
	}

	/// [`aexlo::PluginInstance::set_param`].
	///
	/// # Errors
	/// [`Error::Plugin`] as `set_param` fails; [`Error::Crashed`].
	pub fn set_param(&mut self, index: usize, value: ParamValue) -> Result<()> {
		self.bridge
			.call(Call::SetParam {
				instance: self.id,
				index,
				value,
			})
			.map(drop)
	}

	/// [`aexlo::PluginInstance::set_input_layer`].
	///
	/// # Errors
	/// When the shared memory file cannot be made; [`Error::Crashed`].
	pub fn set_input_layer(&mut self, input: impl Into<AnyLayer>) -> Result<()> {
		let input = input.into();
		let len = input.len() * bytes_per_pixel(input.kind());
		let shm = self.shm(Direction::Input, len)?;
		// SAFETY: `input` holds `len` bytes of pixels and `shm` maps at least
		// `len`.
		unsafe {
			std::ptr::copy_nonoverlapping(input.data_ptr(), shm.mapping.bytes_mut().as_mut_ptr(), len);
		}
		let frame = Frame {
			shm: shm.server_path.clone(),
			width: input.width(),
			height: input.height(),
			depth: input.kind(),
		};
		let instance = self.id;
		self.update_sizes(Call::SetInput { instance, frame })
	}

	/// [`aexlo::PluginInstance::set_render_size`].
	///
	/// # Errors
	/// [`Error::Crashed`].
	pub fn set_render_size(&mut self, width: u32, height: u32) -> Result<()> {
		self.update_sizes(Call::SetRenderSize {
			instance: self.id,
			width,
			height,
		})
	}

	/// [`aexlo::PluginInstance::set_time`].
	///
	/// # Errors
	/// [`Error::Crashed`].
	pub fn set_time(&mut self, time: Time) -> Result<()> {
		self.bridge.call(Call::SetTime {
			instance: self.id,
			time,
		})?;
		self.time = time;
		Ok(())
	}

	/// [`aexlo::PluginInstance::time`].
	pub fn time(&self) -> Time {
		self.time
	}

	/// [`aexlo::PluginInstance::render_frame`], then copy the output back so
	/// [`Self::output`] shows it.
	///
	/// # Errors
	/// [`Error::Plugin`] as `render_frame` fails; [`Error::Crashed`].
	pub fn render_frame(&mut self) -> Result<()> {
		let (width, height, depth, len) = match self.bridge.call(Call::Render { instance: self.id })? {
			Reply::Rendered {
				width,
				height,
				depth,
				len,
			} => (width, height, depth, len),
			other => return Err(unexpected(&other)),
		};
		let instance = self.id;
		let shm = self.shm(Direction::Output, len)?;
		let call = Call::ReadOutput {
			instance,
			shm: shm.server_path.clone(),
			len: shm.mapping.len(),
		};
		self.bridge.call(call)?;
		let shm = self.output_shm.as_ref().expect("made above");
		if self.output.width() != width || self.output.height() != height || self.output.kind() != depth {
			self.output = AnyLayer::filled(depth, width, height, [0.0; 4]);
		}
		// SAFETY: `output` holds `width * height` pixels of `depth`, `len`
		// bytes, which the server wrote to `shm`.
		unsafe {
			std::ptr::copy_nonoverlapping(shm.mapping.bytes().as_ptr(), self.output.data_mut_ptr(), len);
		}
		Ok(())
	}

	/// The output of the last [`Self::render_frame`]: a 1x1 layer before the
	/// first.
	pub fn output(&self) -> &AnyLayer {
		&self.output
	}

	fn update_sizes(&mut self, call: Call) -> Result<()> {
		match self.bridge.call(call)? {
			Reply::Sizes(sizes) => {
				self.description.sizes = sizes;
				Ok(())
			}
			other => Err(unexpected(&other)),
		}
	}

	/// The shared memory file for `direction`, replaced by a new one when it
	/// holds fewer than `len` bytes.
	fn shm(&mut self, direction: Direction, len: usize) -> Result<&mut Shm> {
		let slot = match direction {
			Direction::Input => &mut self.input_shm,
			Direction::Output => &mut self.output_shm,
		};
		if slot.as_ref().is_none_or(|shm| shm.mapping.len() < len) {
			*slot = None;
			*slot = Some(self.bridge.new_shm(len)?);
		}
		Ok(slot.as_mut().expect("set above"))
	}
}

#[derive(Clone, Copy)]
enum Direction {
	Input,
	Output,
}

impl Drop for RemoteInstance {
	fn drop(&mut self) {
		self.input_shm = None;
		self.output_shm = None;
		if self.bridge.is_alive() {
			let _ = self.bridge.call(Call::Unload { instance: self.id });
		}
	}
}

impl fmt::Debug for RemoteInstance {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("RemoteInstance")
			.field("id", &self.id)
			.field("sizes", &self.description.sizes)
			.finish()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn wine_sees_linux_paths_on_the_z_drive() {
		assert_eq!(
			wine_path(Path::new("/dev/shm/aexlo-bridge-1-2")),
			"Z:\\dev\\shm\\aexlo-bridge-1-2"
		);
		assert_eq!(
			wine_path(Path::new("/home/a b/Effect.aex")),
			"Z:\\home\\a b\\Effect.aex"
		);
	}
}
