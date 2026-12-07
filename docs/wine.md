# Running aexlo on Linux through Wine (experimental)

English | [日本語](wine.ja.md)

aexlo does not run on Linux natively. Windows `.aex` plugins can still be
driven on Linux by building the Windows aexlo CLI and running it under
[Wine](https://www.winehq.org/). This is an experiment: nothing here is
tested in CI, and the [limitations](#5-limitations) below apply.

- [1. Build the Windows CLI](#1-build-the-windows-cli)
- [2. Run it](#2-run-it)
- [3. CUDA](#3-cuda)
- [4. From a Linux program](#4-from-a-linux-program)
- [5. Limitations](#5-limitations)

## 1. Build the Windows CLI

`crates/aexlo/src/seh_call.cpp` includes `<windows.h>` and uses MSVC's `__try`, so the
build needs the Windows SDK and the MSVC CRT. [cargo-xwin](https://github.com/rust-cross/cargo-xwin)
downloads both and builds with `clang-cl` and `lld-link`:

```sh
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin --locked
cargo xwin build --target x86_64-pc-windows-msvc -p aexlo-cli
```

The first build downloads the SDK and CRT into `~/.cache/cargo-xwin`,
which takes several minutes. The binary is
`target/x86_64-pc-windows-msvc/debug/aexlo.exe`.

## 2. Run it

```sh
export WINEDEBUG=-all
wine target/x86_64-pc-windows-msvc/debug/aexlo.exe info fixtures/plugins/windows/SDK_Noise.aex
wine target/x86_64-pc-windows-msvc/debug/aexlo.exe compat fixtures/plugins/windows
```

Paths relative to the current directory work as they are. The first run creates the Wine prefix and takes
a minute or more; later runs start in about a second. `compat`, `test` and
`check` start their workers as `aexlo.exe worker` inside Wine, so no extra
setup is needed for them.

## 3. CUDA

Wine does not ship `nvcuda.dll`, so plugins that use CUDA and aexlo's own GPU
render path (`render:gpu@*`) fail with "No GPU device available".
[nvidia-libs](https://github.com/SveSop/nvidia-libs) provides it (on Arch
Linux, the AUR package `wine-nvidia-libs-bin`). With the package installed
into Wine's own DLL directory, a new prefix picks the DLLs up:

```sh
export WINEPREFIX=~/.local/share/wineprefixes/aexlo
wineboot -u
```

Plugins built against CUDA 13 or later also need `nvcudart_hybrid64.dll`,
which ships only with the Windows NVIDIA driver; see the nvidia-libs README.

## 4. From a Linux program

A Linux program cannot load a Windows plugin into its own process. The
`aexlo-bridge` crate runs the plugins in a Wine process instead: its server,
built for Windows, hosts them with aexlo, and the program drives them through
`Bridge` and `RemoteInstance`, which mirror `PluginInstance`. Requests go over
the server's stdin and stdout; frames go through files in `/dev/shm` that both
sides map, so a frame is not copied through a pipe.

```sh
cargo xwin build --release --target x86_64-pc-windows-msvc -p aexlo-bridge
```

```rust
use aexlo::{Depth8, Layer, ParamValue};
use aexlo_bridge::{Bridge, BridgeConfig};

let bridge = Bridge::spawn(BridgeConfig::wine("target/x86_64-pc-windows-msvc/release/aexlo-bridge.exe"))?;
let mut fx = bridge.load("fixtures/plugins/windows/SDK_Noise.aex")?;
fx.set_input_layer(Layer::<Depth8>::black(1920, 1080))?;
fx.set_render_size(1920, 1080)?;
fx.set_param(1, ParamValue::Float(0.5))?;
fx.render_frame()?;
let output = fx.output();
```

So far it carries loading, parameters, the input layer, the render size, the
time, rendering and the output. Keyframes, masks, text layers, layer
parameters, custom UI and the `AppHost` and `Observer` callbacks are not
carried yet. A crash in a plugin ends the server: every later call on that
`Bridge` returns `Error::Crashed`, so load plugins that must survive each
other into separate bridges.

`cargo run -p aexlo-bridge --example preview --release -- <aexlo-bridge.exe> <plugin>`
times a preview loop. At 1920x1080, 8 bpc, rendering through the bridge took
as long as rendering inside Wine directly (FillColor 18.7 ms, DeepGlow2
45 ms), and a parameter change took about 20 µs.

`cargo test -p aexlo-bridge --test wine` drives the Windows fixtures through
the bridge when `AEXLO_BRIDGE_SERVER` names the Windows build.

## 5. Limitations

- Only Windows plugins. macOS `.plugin` bundles do not run.
- A plugin that opens its own dialog (a license prompt, a driver check)
  blocks until the dialog is closed. A scenario that hits one ends in
  `timeout`.
- A Linux program cannot use the `aexlo` crate to load a plugin in its own
  process; use `aexlo-bridge` ([4](#4-from-a-linux-program)).
