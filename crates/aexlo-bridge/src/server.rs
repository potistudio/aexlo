//! The server: runs next to the plugins (under Wine, as a Windows build) and
//! answers a client's requests on stdin/stdout.

use std::collections::HashMap;
use std::io::{self, BufReader, BufWriter};
use std::path::Path;

use aexlo::{AnyLayer, HeadlessAppHost, Host, PixelDepthKind, PluginInstance};

use crate::protocol::{self, Call, Description, ParamDescription, Reply, Request, Response, Sizes, bytes_per_pixel};
use crate::shm::Mapping;

/// Serve requests until stdin closes or a [`Call::Shutdown`] arrives.
///
/// # Errors
/// When stdin or stdout fails, or a request cannot be decoded.
pub fn serve() -> io::Result<()> {
	#[cfg(windows)]
	suppress_crash_dialogs();
	let output = protocol_stdout()?;
	let host = Host::install(HeadlessAppHost).map_err(|e| io::Error::other(e.to_string()))?;
	let mut server = Server {
		host,
		instances: HashMap::new(),
		mappings: HashMap::new(),
	};
	let mut input = BufReader::new(io::stdin().lock());
	let mut output = BufWriter::new(output);
	while let Some(request) = protocol::read::<Request>(&mut input)? {
		let shutdown = request.call == Call::Shutdown;
		let result = server.handle(request.call);
		protocol::write(&mut output, &Response { id: request.id, result })?;
		if shutdown {
			break;
		}
	}
	Ok(())
}

struct Server {
	host: Host,
	instances: HashMap<u32, PluginInstance>,
	mappings: HashMap<String, Mapping>,
}

impl Server {
	fn handle(&mut self, call: Call) -> Result<Reply, String> {
		match call {
			Call::Load { instance, path } => {
				let fx = self.host.load(&path).map_err(|e| e.to_string())?;
				let description = describe(&fx);
				self.instances.insert(instance, fx);
				Ok(Reply::Description(description))
			}
			Call::Unload { instance } => {
				self.instances.remove(&instance);
				Ok(Reply::Unit)
			}
			Call::Describe { instance } => Ok(Reply::Description(describe(self.instance(instance)?))),
			Call::GetParam { instance, index } => Ok(Reply::Param(self.instance(instance)?.get_param(index))),
			Call::SetParam { instance, index, value } => {
				self.instance(instance)?
					.set_param(index, value)
					.map_err(|e| e.to_string())?;
				Ok(Reply::Unit)
			}
			Call::SetInput { instance, frame } => {
				let len = frame.width as usize * frame.height as usize * bytes_per_pixel(frame.depth);
				let mut layer = AnyLayer::filled(frame.depth, frame.width, frame.height, [0.0; 4]);
				let source = self.mapping(&frame.shm, len)?;
				// SAFETY: `layer` holds `width * height` pixels of `depth`,
				// exactly `len` bytes, and `source` maps at least `len`.
				unsafe {
					std::ptr::copy_nonoverlapping(source.bytes().as_ptr(), layer.data_mut_ptr(), len);
				}
				let fx = self.instance(instance)?;
				match layer {
					AnyLayer::U8(layer) => fx.set_input_layer(layer),
					AnyLayer::U16(layer) => fx.set_input_layer(layer),
					AnyLayer::F32(layer) => fx.set_input_layer(layer),
				}
				Ok(Reply::Sizes(sizes(fx)))
			}
			Call::SetRenderSize {
				instance,
				width,
				height,
			} => {
				let fx = self.instance(instance)?;
				fx.set_render_size(width, height);
				Ok(Reply::Sizes(sizes(fx)))
			}
			Call::SetTime { instance, time } => {
				self.instance(instance)?.set_time(time);
				Ok(Reply::Unit)
			}
			Call::Render { instance } => {
				let fx = self.instance(instance)?;
				fx.render_frame().map_err(|e| e.to_string())?;
				let output = fx.output();
				Ok(Reply::Rendered {
					width: output.width(),
					height: output.height(),
					depth: output.kind(),
					len: output.len() * bytes_per_pixel(output.kind()),
				})
			}
			Call::ReadOutput { instance, shm, len } => {
				let (source, bytes) = {
					let output = self.instance(instance)?.output();
					(output.data_ptr(), output.len() * bytes_per_pixel(output.kind()))
				};
				if bytes > len {
					return Err(format!("the output takes {bytes} bytes, but the buffer holds {len}"));
				}
				let target = self.mapping(&shm, len)?;
				// SAFETY: `source` points at the output layer's `bytes` bytes,
				// which nothing changes during this call, and `target` maps
				// at least `len >= bytes`.
				unsafe {
					std::ptr::copy_nonoverlapping(source, target.bytes_mut().as_mut_ptr(), bytes);
				}
				Ok(Reply::Unit)
			}
			Call::Release { shm } => {
				self.mappings.remove(&shm);
				Ok(Reply::Unit)
			}
			Call::Shutdown => Ok(Reply::Unit),
		}
	}

	fn instance(&mut self, instance: u32) -> Result<&mut PluginInstance, String> {
		self.instances
			.get_mut(&instance)
			.ok_or_else(|| format!("no instance {instance}"))
	}

	/// The mapping of `shm`, opened on first use. The client names a new file
	/// whenever it needs a larger one, so a cached mapping is never too small
	/// for the requests that name it.
	fn mapping(&mut self, shm: &str, len: usize) -> Result<&mut Mapping, String> {
		if !self.mappings.contains_key(shm) {
			let mapping = Mapping::open(Path::new(shm), len).map_err(|e| format!("mapping {shm}: {e}"))?;
			self.mappings.insert(shm.to_owned(), mapping);
		}
		let mapping = self.mappings.get_mut(shm).expect("inserted above");
		if mapping.len() < len {
			return Err(format!("{shm} maps {} bytes, {len} needed", mapping.len()));
		}
		Ok(mapping)
	}
}

fn describe(fx: &PluginInstance) -> Description {
	let params = (0..fx.param_count())
		.map(|index| ParamDescription {
			name: fx.param_name(index).unwrap_or_default(),
			kind: fx.param_kind(index),
			range: fx.param_slider_range(index),
			choices: fx.param_choices(index),
			hidden: fx.param_hidden(index),
		})
		.collect();
	Description {
		params,
		depths: [PixelDepthKind::U8, PixelDepthKind::U16, PixelDepthKind::F32]
			.into_iter()
			.filter(|&depth| fx.supports_depth(depth))
			.collect(),
		smart_render: fx.supports_smart_render(),
		gpu: fx.supports_gpu(),
		sizes: sizes(fx),
	}
}

fn sizes(fx: &PluginInstance) -> Sizes {
	Sizes {
		input: fx.input_size(),
		output: fx.output_size(),
	}
}

/// Let a plugin crash end the server instead of opening a crash dialog, as
/// the harness worker does: under Wine, the dialog would keep the process
/// alive until someone closes it.
#[cfg(windows)]
fn suppress_crash_dialogs() {
	const SEM_NOGPFAULTERRORBOX: u32 = 0x0002;
	#[link(name = "kernel32")]
	unsafe extern "system" {
		fn GetErrorMode() -> u32;
		fn SetErrorMode(mode: u32) -> u32;
	}
	// SAFETY: both only read or set this process's error mode flags.
	unsafe {
		SetErrorMode(GetErrorMode() | SEM_NOGPFAULTERRORBOX);
	}
}

/// Take over stdout for the protocol and point fd 1 at stderr, so whatever a
/// plugin prints lands in the logs instead of corrupting the protocol.
fn protocol_stdout() -> io::Result<std::fs::File> {
	// SAFETY: plain descriptor juggling on the process's own standard streams.
	unsafe {
		let proto = libc::dup(1);
		if proto < 0 || libc::dup2(2, 1) < 0 {
			return Err(io::Error::other("redirecting stdout"));
		}
		#[cfg(unix)]
		{
			use std::os::fd::FromRawFd;
			Ok(std::fs::File::from_raw_fd(proto))
		}
		#[cfg(windows)]
		{
			use std::os::windows::io::FromRawHandle;
			Ok(std::fs::File::from_raw_handle(libc::get_osfhandle(proto) as _))
		}
	}
}
