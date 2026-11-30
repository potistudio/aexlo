# Running aexlo on Linux through Wine (experimental)

English | [日本語](wine.ja.md)

aexlo does not run on Linux natively. Windows `.aex` plugins can still be
driven on Linux by building the Windows aexlo CLI and running it under
[Wine](https://www.winehq.org/). This is an experiment: nothing here is
tested in CI, and the [limitations](#4-limitations) below apply.

- [1. Build the Windows CLI](#1-build-the-windows-cli)
- [2. Run it](#2-run-it)
- [3. CUDA](#3-cuda)
- [4. Limitations](#4-limitations)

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
wine target/x86_64-pc-windows-msvc/debug/aexlo.exe info fixtures/plugins/windows/MyEffect.aex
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

## 4. Limitations

- Only Windows plugins. macOS `.plugin` bundles do not run.
- A plugin that opens a dialog (a license prompt, a driver check) blocks
  until the dialog is closed. A scenario that hits one ends in `timeout`.
  When this happens while the plugin loads, `compat` waits for the dialog
  even after the load timeout has passed.
- A scenario where the plugin crashes on native Windows can end in `timeout`
  instead of `crash` (seen with HEISEI_DEMO at `size:1x1`), probably because
  Wine's crash dialog waits to be closed.
- A Linux program cannot use the `aexlo` crate to load a plugin in its own
  process; the whole host runs inside Wine.
