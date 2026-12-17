//! Static plugin metadata and capabilities established during setup.

use core::fmt;

use crate::flags::{OutFlags, OutFlags2};

/// Release stage encoded in a [`PluginVersion`] (`PF_Stage_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Stage {
	/// `PF_Stage_DEVELOP`.
	#[default]
	Develop,
	/// `PF_Stage_ALPHA`.
	Alpha,
	/// `PF_Stage_BETA`.
	Beta,
	/// `PF_Stage_RELEASE`.
	Release,
}

/// Plugin version packed in the SDK's `PF_VERSION` format (`PF_OutData::my_version`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct PluginVersion {
	/// Major version (`0..=127`).
	pub major: u32,
	/// Minor version (`0..=15`).
	pub minor: u32,
	/// Bug-fix version (`0..=15`).
	pub bugfix: u32,
	/// Release stage.
	pub stage: Stage,
	/// Build number (`0..=511`).
	pub build: u32,
}

impl PluginVersion {
	/// Unpacks a `PF_VERSION` bit pattern.
	#[must_use]
	pub const fn from_bits(bits: u32) -> Self {
		let low = (bits >> 19) & 0x7;
		let high = (bits >> 26) & 0xf;
		let stage = match (bits >> 9) & 0x3 {
			0 => Stage::Develop,
			1 => Stage::Alpha,
			2 => Stage::Beta,
			_ => Stage::Release,
		};

		Self {
			major: (high << 3) | low,
			minor: (bits >> 15) & 0xf,
			bugfix: (bits >> 11) & 0xf,
			stage,
			build: bits & 0x1ff,
		}
	}

	/// Packs this version into the `PF_VERSION` bit pattern.
	#[must_use]
	pub const fn bits(&self) -> u32 {
		let stage = match self.stage {
			Stage::Develop => 0,
			Stage::Alpha => 1,
			Stage::Beta => 2,
			Stage::Release => 3,
		};

		((self.major >> 3) & 0xf) << 26
			| (self.major & 0x7) << 19
			| (self.minor & 0xf) << 15
			| (self.bugfix & 0xf) << 11
			| stage << 9
			| (self.build & 0x1ff)
	}
}

impl fmt::Display for PluginVersion {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}.{}.{}", self.major, self.minor, self.bugfix)?;
		let stage = match self.stage {
			Stage::Develop => " develop",
			Stage::Alpha => " alpha",
			Stage::Beta => " beta",
			Stage::Release => "",
		};
		write!(f, "{stage} build {}", self.build)
	}
}

/// Static metadata and capabilities declared by a plugin during setup.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PluginInfo {
	version: PluginVersion,
	out_flags: OutFlags,
	out_flags2: OutFlags2,
}

impl PluginInfo {
	pub(crate) const fn from_global_setup(my_version: u32, out_flags: u32, out_flags2: u32) -> Self {
		Self {
			version: PluginVersion::from_bits(my_version),
			out_flags: OutFlags::from_bits_retain(out_flags),
			out_flags2: OutFlags2::from_bits_retain(out_flags2),
		}
	}

	/// The version the plugin reported in `out_data.my_version` during `PF_Cmd_GLOBAL_SETUP`.
	#[must_use]
	pub const fn version(&self) -> PluginVersion {
		self.version
	}

	/// `PF_OutFlags` declared by the plugin during `PF_Cmd_GLOBAL_SETUP`.
	#[must_use]
	pub const fn out_flags(&self) -> OutFlags {
		self.out_flags
	}

	/// `PF_OutFlags2` declared by the plugin during `PF_Cmd_GLOBAL_SETUP`.
	#[must_use]
	pub const fn out_flags2(&self) -> OutFlags2 {
		self.out_flags2
	}

	/// Returns `true` if the plugin declared `PF_OutFlag2_SUPPORTS_SMART_RENDER`.
	#[must_use]
	pub const fn supports_smart_render(&self) -> bool {
		self.out_flags2.contains(OutFlags2::SUPPORTS_SMART_RENDER)
	}

	/// Returns `true` if the plugin declared `PF_OutFlag2_SUPPORTS_GPU_RENDER_F32`.
	#[must_use]
	pub const fn supports_gpu(&self) -> bool {
		self.out_flags2.contains(OutFlags2::SUPPORTS_GPU_RENDER_F32)
	}

	/// Returns `true` if the plugin declared `PF_OutFlag_I_DO_DIALOG`.
	#[must_use]
	pub const fn has_options_button(&self) -> bool {
		self.out_flags.contains(OutFlags::I_DO_DIALOG)
	}

	/// Returns `true` if the plugin declared `PF_OutFlag_CUSTOM_UI`.
	#[must_use]
	pub const fn has_custom_ui(&self) -> bool {
		self.out_flags.contains(OutFlags::CUSTOM_UI)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn unpacks_sdk_noise_version() {
		let version = PluginVersion::from_bits(0x002b_0001);
		assert_eq!(
			version,
			PluginVersion {
				major: 5,
				minor: 6,
				bugfix: 0,
				stage: Stage::Develop,
				build: 1,
			}
		);
		assert_eq!(version.bits(), 0x002b_0001);
		assert_eq!(version.to_string(), "5.6.0 develop build 1");
	}

	#[test]
	fn version_round_trips_high_major_and_release_stage() {
		let version = PluginVersion {
			major: 42,
			minor: 15,
			bugfix: 9,
			stage: Stage::Release,
			build: 511,
		};
		assert_eq!(PluginVersion::from_bits(version.bits()), version);
		assert_eq!(version.to_string(), "42.15.9 build 511");
	}

	#[test]
	fn capability_helpers_reflect_flags() {
		let info = PluginInfo::from_global_setup(
			0,
			(OutFlags::I_DO_DIALOG | OutFlags::CUSTOM_UI).bits(),
			(OutFlags2::SUPPORTS_SMART_RENDER | OutFlags2::SUPPORTS_GPU_RENDER_F32).bits(),
		);
		assert!(info.has_options_button());
		assert!(info.has_custom_ui());
		assert!(info.supports_smart_render());
		assert!(info.supports_gpu());

		let empty = PluginInfo::default();
		assert!(!empty.has_options_button());
		assert!(!empty.has_custom_ui());
		assert!(!empty.supports_smart_render());
		assert!(!empty.supports_gpu());
	}

	#[test]
	fn from_global_setup_retains_unknown_flag_bits() {
		let unknown_bit = 1 << 31;
		let info = PluginInfo::from_global_setup(0, 0, OutFlags2::SUPPORTS_SMART_RENDER.bits() | unknown_bit);
		assert!(info.supports_smart_render());
		assert_eq!(info.out_flags2().bits() & unknown_bit, unknown_bit);
	}
}
