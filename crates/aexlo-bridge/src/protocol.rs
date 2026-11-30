//! What the client and the server send each other.
//!
//! Every message is a little-endian `u32` length followed by that many bytes
//! of bincode. The client sends a [`Request`] and waits for the [`Response`]
//! with the same id; the server answers requests in order.

use std::io::{self, Read, Write};

use aexlo::{ParamKind, ParamValue, PixelDepthKind, Time};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Largest message either side accepts. Frames travel through shared memory,
/// so messages stay small.
const MAX_MESSAGE: u32 = 64 << 20;

/// A request from the client.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Request {
	/// Echoed in the response.
	pub id: u64,
	/// What to do.
	pub call: Call,
}

/// The calls a client can make. `instance` is a number the client picks
/// when it loads a plugin.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum Call {
	/// Load the plugin at `path`, as the server sees it.
	Load { instance: u32, path: String },
	/// Drop an instance.
	Unload { instance: u32 },
	/// What the plugin declared. Answered with [`Reply::Description`].
	Describe { instance: u32 },
	/// [`aexlo::PluginInstance::get_param`]. Answered with [`Reply::Param`].
	GetParam { instance: u32, index: usize },
	/// [`aexlo::PluginInstance::set_param`].
	SetParam {
		instance: u32,
		index: usize,
		value: ParamValue,
	},
	/// Replace the input layer with the pixels in `shm`. Answered with
	/// [`Reply::Sizes`].
	SetInput { instance: u32, frame: Frame },
	/// [`aexlo::PluginInstance::set_render_size`]. Answered with
	/// [`Reply::Sizes`].
	SetRenderSize { instance: u32, width: u32, height: u32 },
	/// [`aexlo::PluginInstance::set_time`].
	SetTime { instance: u32, time: Time },
	/// [`aexlo::PluginInstance::render_frame`]. Answered with
	/// [`Reply::Rendered`].
	Render { instance: u32 },
	/// Copy the output layer into `shm`, which holds at least `len` bytes.
	ReadOutput { instance: u32, shm: String, len: usize },
	/// Unmap a shared memory file the client no longer uses.
	Release { shm: String },
	/// Exit after answering.
	Shutdown,
}

/// The pixels of a layer in a shared memory file: `width * height` pixels of
/// `depth`, laid out as aexlo's [`aexlo::Pixel`] (ARGB), row after row.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Frame {
	/// The file, as the server sees it.
	pub shm: String,
	/// Width in pixels.
	pub width: u32,
	/// Height in pixels.
	pub height: u32,
	/// Channel type.
	pub depth: PixelDepthKind,
}

/// The server's answer to one request.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Response {
	/// The request's id.
	pub id: u64,
	/// What it returned, or why it failed.
	pub result: Result<Reply, String>,
}

/// What a call returns.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum Reply {
	/// Nothing.
	Unit,
	/// For [`Call::Describe`] (and [`Call::Load`]).
	Description(Description),
	/// For [`Call::GetParam`].
	Param(Option<ParamValue>),
	/// The input and output sizes after a call that can change them.
	Sizes(Sizes),
	/// For [`Call::Render`]: the output layer's shape and how many bytes it
	/// takes, so the client can provide a large enough [`Call::ReadOutput`].
	Rendered {
		width: u32,
		height: u32,
		depth: PixelDepthKind,
		len: usize,
	},
}

/// What a loaded plugin declared.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Description {
	/// One entry per parameter, by index (index 0 is the input layer).
	pub params: Vec<ParamDescription>,
	/// The depths it renders.
	pub depths: Vec<PixelDepthKind>,
	/// Whether it declares smart render.
	pub smart_render: bool,
	/// Whether it declares GPU render.
	pub gpu: bool,
	/// The input and output sizes.
	pub sizes: Sizes,
}

/// The input and output sizes of an instance.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sizes {
	/// Input layer `(width, height)`.
	pub input: (u32, u32),
	/// Output layer `(width, height)`.
	pub output: (u32, u32),
}

/// One parameter of a loaded plugin.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct ParamDescription {
	/// Its name.
	pub name: String,
	/// Its type, when aexlo recognizes it.
	pub kind: Option<ParamKind>,
	/// A slider's range.
	pub range: Option<(f64, f64)>,
	/// A popup's choices.
	pub choices: Option<Vec<String>>,
	/// Whether it is hidden.
	pub hidden: bool,
}

/// Bytes one pixel of `depth` takes.
pub fn bytes_per_pixel(depth: PixelDepthKind) -> usize {
	match depth {
		PixelDepthKind::U8 => 4,
		PixelDepthKind::U16 => 8,
		PixelDepthKind::F32 => 16,
	}
}

/// Write one message.
pub fn write<T: Serialize>(out: &mut impl Write, message: &T) -> io::Result<()> {
	let bytes = bincode::serde::encode_to_vec(message, bincode::config::standard())
		.map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
	let len = u32::try_from(bytes.len())
		.ok()
		.filter(|&len| len <= MAX_MESSAGE)
		.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "message too large"))?;
	out.write_all(&len.to_le_bytes())?;
	out.write_all(&bytes)?;
	out.flush()
}

/// Read one message. `Ok(None)` at a clean end of stream.
pub fn read<T: DeserializeOwned>(input: &mut impl Read) -> io::Result<Option<T>> {
	let mut len = [0u8; 4];
	match input.read_exact(&mut len) {
		Ok(()) => {}
		Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
		Err(e) => return Err(e),
	}
	let len = u32::from_le_bytes(len);
	if len > MAX_MESSAGE {
		return Err(io::Error::new(io::ErrorKind::InvalidData, "message too large"));
	}
	let mut bytes = vec![0u8; len as usize];
	input.read_exact(&mut bytes)?;
	let (message, _) = bincode::serde::decode_from_slice(&bytes, bincode::config::standard())
		.map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
	Ok(Some(message))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_message_survives_the_round_trip() {
		let request = Request {
			id: 7,
			call: Call::SetParam {
				instance: 1,
				index: 3,
				value: ParamValue::Color {
					red: 1,
					green: 2,
					blue: 3,
					alpha: 4,
				},
			},
		};
		let mut bytes = Vec::new();
		write(&mut bytes, &request).unwrap();
		write(
			&mut bytes,
			&Request {
				id: 8,
				call: Call::SetTime {
					instance: 1,
					time: Time::frame(5, 24),
				},
			},
		)
		.unwrap();
		let mut input = bytes.as_slice();
		assert_eq!(read::<Request>(&mut input).unwrap(), Some(request));
		let second = read::<Request>(&mut input).unwrap().unwrap();
		assert_eq!(
			second.call,
			Call::SetTime {
				instance: 1,
				time: Time::frame(5, 24)
			}
		);
		assert_eq!(read::<Request>(&mut input).unwrap(), None);
	}

	#[test]
	fn an_invalid_time_is_rejected() {
		let mut bytes = Vec::new();
		write(&mut bytes, &(0i32, 0i32, 24u32)).unwrap();
		assert!(read::<Time>(&mut bytes.as_slice()).is_err());
	}
}
