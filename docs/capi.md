# C API

English | [日本語](capi.ja.md)

`crates/aexlo-capi` builds aexlo as a C library. Programs in any language
with a C FFI can use it to load After Effects plugins and render frames.
The header is [`crates/aexlo-capi/include/aexlo.h`](../crates/aexlo-capi/include/aexlo.h).

- [1. Build](#1-build)
- [2. Example](#2-example)
- [3. Rules](#3-rules)
- [4. Functions](#4-functions)
- [5. Changing the API](#5-changing-the-api)
- [6. Limitations](#6-limitations)

## 1. Build

### Prebuilt libraries

Every [release](https://github.com/potistudio/aexlo/releases) attaches the C
API for macOS (Apple silicon and Intel) and Windows x64. Download
`aexlo-capi-<tag>-<target>.tar.gz` (`.zip` on Windows) and extract it:

| Path | Contents |
| --- | --- |
| `include/aexlo.h` | The header. |
| `lib/` | The shared and static libraries; on Windows also the import library. |
| `lib/native-static-libs.txt` | The system libraries to link with the static library. |
| `examples/` | `render.cpp` and `apply.cpp`. |
| `docs/` | This document. |

On macOS the dylib's install name is `@rpath/libaexlo_capi.dylib`: pass
`-Wl,-rpath,<extracted>/lib` when linking, or set `DYLD_LIBRARY_PATH` at run
time. The macOS files are unsigned; if Gatekeeper refuses the dylib, remove
its quarantine attribute with
`xattr -dr com.apple.quarantine lib/libaexlo_capi.dylib`.

### From this repository

```sh
cargo build -p aexlo-capi --release
```

`target/release` contains these files:

| Platform | Shared library | Import library | Static library |
| --- | --- | --- | --- |
| Windows | `aexlo_capi.dll` | `aexlo_capi.dll.lib` | `aexlo_capi.lib` |
| macOS | `libaexlo_capi.dylib` | | `libaexlo_capi.a` |

When linking the static library, also link the system libraries required by
Rust's standard library. The prebuilt archives list them in
`lib/native-static-libs.txt`; for a library built here, you can list them with:

```sh
cargo rustc -p aexlo-capi --crate-type staticlib -- --print native-static-libs
```

## 2. Example

[`crates/aexlo-capi/examples/render.cpp`](../crates/aexlo-capi/examples/render.cpp)
loads a plugin, lists its parameters, renders a frame, and saves the result
as a PPM image. [`crates/aexlo-capi/examples/apply.cpp`](../crates/aexlo-capi/examples/apply.cpp)
reads a PPM image into the plugin's input layer, renders it, and saves the
result; use it for effects that work on their input. The examples are C++17
and build the same way. On Windows, build and run `render.cpp` like this:

```sh
cargo build -p aexlo-capi
clang++ -std=c++17 crates/aexlo-capi/examples/render.cpp \
  -I crates/aexlo-capi/include -L target/debug -laexlo_capi.dll -o render.exe
cp target/debug/aexlo_capi.dll .
./render.exe fixtures/plugins/windows/FillColor.aex out.ppm
```

On macOS:

```sh
cargo build -p aexlo-capi
clang++ -std=c++17 crates/aexlo-capi/examples/render.cpp \
  -I crates/aexlo-capi/include -L target/debug -laexlo_capi -o render
DYLD_LIBRARY_PATH=target/debug ./render fixtures/plugins/macos/FillColor.plugin out.ppm
```

On macOS, `apply.cpp` takes an input image as well as the output:

```sh
clang++ -std=c++17 crates/aexlo-capi/examples/apply.cpp \
  -I crates/aexlo-capi/include -L target/debug -laexlo_capi -o apply
DYLD_LIBRARY_PATH=target/debug ./apply \
  fixtures/plugins/macos/AOD_ColorChange.plugin in.ppm out.ppm
```

The header is valid C99 and C++17. In C++, `= {0}` draws
`-Wmissing-field-initializers` from `-Wextra`: use `= {}` for the structs
the API asks you to zero.

The main flow looks like this:

```cpp
AexloLoadOptions opts = {};
opts.struct_size = sizeof opts;
opts.width = 1920;
opts.height = 1080;

AexloInstance *fx = nullptr;
if (aexlo_load("MyEffect.aex", &opts, &fx) != AEXLO_OK) {
  char message[512];
  aexlo_last_error(message, sizeof message, nullptr);
  /* ... */
}

AexloParamValue amount = {};
amount.kind = AEXLO_PARAM_FLOAT_SLIDER;
amount.v.f = 0.5;
aexlo_set_param(fx, 1, &amount);

aexlo_set_time(fx, AexloTime{0, 1, 30});
aexlo_render(fx, AEXLO_RENDER_AUTO);

AexloImage out = {1920, 1080, AEXLO_DEPTH_U8, AEXLO_ORDER_RGBA, 0, pixels};
aexlo_read_output(fx, &out);
aexlo_free(fx);
```

## 3. Rules

Every function follows these rules.

- **Status codes.** Every function that can fail returns an `AexloStatus`.
  `AEXLO_OK` indicates success. On any other status, `aexlo_last_error`
  returns the error message. Error messages are stored per thread and are
  not cleared by later successful calls.
- **Results through pointers.** Functions write output values through
  pointer arguments.
- **Strings.** Input strings must be UTF-8 and NUL-terminated. Functions
  that return a string write it into a caller-provided buffer, so you never
  free memory allocated by aexlo. Pass `NULL` for `buf` and `0` for `cap`
  to query the byte length (excluding NUL) in `out_len` first. If the
  buffer is too small, aexlo truncates the string at a UTF-8 boundary,
  writes the full length to `out_len`, and returns
  `AEXLO_ERR_BUFFER_TOO_SMALL`.

  ```c
  size_t len = 0;
  aexlo_about(fx, NULL, 0, &len);
  char *about = malloc(len + 1);
  aexlo_about(fx, about, len + 1, &len);
  ```

- **One thread per instance.** An instance belongs to the thread that loaded
  it. Any call from another thread, including `aexlo_free`, does nothing and
  returns `AEXLO_ERR_WRONG_THREAD`. Because plugins keep per-thread state
  such as GPU contexts and window handles, After Effects drives each
  instance from a single thread at a time. Separate instances can run on
  separate threads. `aexlo_free` from another thread frees nothing, so the
  instance stays allocated, with its setdown not run, until its own thread
  frees it.
- **Callbacks run on the plugin's threads.** The functions given to
  `aexlo_set_abort_callback` and `aexlo_set_progress_callback` are called
  whenever the plugin asks, from any thread it asks on, possibly several at
  once. They must be thread-safe, must return quickly, must not call
  `aexlo_*` functions on the instance, and must not throw a C++ exception.
  To stop a render after a deadline, have the callback compare the clock
  with the deadline, or read a flag another thread sets.
- **No unwinding into C.** If aexlo panics internally, it catches the panic
  and returns `AEXLO_ERR_PANIC` instead of unwinding into C. Rust's default
  panic hook still prints the panic on stderr before the call returns. Free
  the instance afterwards, as it may be left in an inconsistent state. If
  `aexlo_free` itself returns `AEXLO_ERR_PANIC`, the instance is already
  freed.
- **Structs that grow.** `AexloLoadOptions` and `AexloParamInfo` start with
  `struct_size`. Always set it to `sizeof` the struct, and zero
  `AexloLoadOptions` first (`= {0}` or `memset`). An older library accepts a
  larger `AexloLoadOptions` only when every unknown byte is zero, and it
  refuses unknown `AEXLO_LOAD_*` flags. That way, settings are never ignored
  silently. For `AexloParamInfo`, aexlo writes only the fields that fit in
  `struct_size`, and then writes the size it knows into `struct_size`: when
  that comes back smaller than your `sizeof`, the library is older than the
  header you compiled against. A `struct_size` over 1024 is refused for
  both structs.
- **Enumerations are integers.** `AexloDepth`, `AexloOrder`,
  `AexloRenderPath`, `AexloParamKind`, and `AexloStatus` are `int32_t` types
  with `#define` constants. Passing an unknown value returns
  `AEXLO_ERR_INVALID_ARGUMENT` (or `AEXLO_ERR_PARAM` for `AexloParamKind` in
  `aexlo_set_param`).
- **Version.** `aexlo_abi_version()` returns the C API version implemented
  by the library. Compare it against `AEXLO_ABI_VERSION` from the header.

## 4. Functions

| Function | What it does |
| --- | --- |
| `aexlo_abi_version` | Return the C API version implemented by the library |
| `aexlo_last_error` | Get the error message for the last failed call on this thread |
| `aexlo_load` | Load a plugin from a file and run its setup |
| `aexlo_load_entry` | Load a plugin from an entry point already in the process, such as one linked into the program |
| `aexlo_free` | Run setdown and free an instance |
| `aexlo_about` | Get the plugin's About text |
| `aexlo_param_count` | Get the parameter count, including the input layer at index 0 |
| `aexlo_param_info` | Get a parameter's kind, flags, slider range, and choice count |
| `aexlo_param_name` | Get a parameter's name |
| `aexlo_param_choice` | Get a popup parameter's choice label (1-based) |
| `aexlo_get_param` / `aexlo_set_param` | Read or write a parameter value |
| `aexlo_supports_depth` | Whether the plugin renders at a given bit depth |
| `aexlo_supports_gpu` / `aexlo_supports_smart_render` | Whether the plugin declared GPU rendering or smart render |
| `aexlo_set_input` | Copy an image into the input layer, with each side up to `AEXLO_MAX_SIZE` (30000); its depth becomes the render's depth, so check `aexlo_supports_depth` first |
| `aexlo_input_info` | Get the input layer's size and depth |
| `aexlo_set_layer_param` / `aexlo_clear_layer_param` | Link a copy of an image to a layer parameter, or unlink it |
| `aexlo_set_output_size` | Set the output frame size, up to `AEXLO_MAX_SIZE` (30000) on each side |
| `aexlo_set_time` | Set the time for the next render |
| `aexlo_set_abort_callback` / `aexlo_set_progress_callback` | Set the functions `PF_ABORT` and `PF_PROGRESS` ask, to cancel a render or follow its progress |
| `aexlo_set_downsample` | Tell the plugin the frame renders at a fraction of full resolution, such as `{1, 2}` for Half |
| `aexlo_render` | Render a frame along a render path |
| `aexlo_output_info` | Get the output frame's size and depth |
| `aexlo_read_output` | Copy the output frame into an image, converting depth and channel order |

`AexloParamValue` pairs a `kind` with a union `v`. Read and write the union
member named by `kind`, such as `f` for a float slider or `checkbox` for a
checkbox. The union is fixed at 64 bytes so future members do not change its
size.

## 5. Changing the API

cbindgen generates the header from the crate, and
`cargo test -p aexlo-capi --test header` fails if the checked-in header is
out of date. After changing the API, regenerate it:

```sh
AEXLO_CAPI_UPDATE_HEADER=1 cargo test -p aexlo-capi --test header
```

Once the API is released, do not change existing function signatures or
struct layouts. Instead, add a function, add an `AEXLO_LOAD_*` flag, or
append a field to a struct that has `struct_size`, with `0` meaning the old
behavior. Keep those structs free of trailing padding so an appended field
always changes `sizeof`. A test in `src/types.rs` checks this. Increment
`AEXLO_ABI_VERSION` when compatibility breaks.

## 6. Limitations

- Plugins run in the caller's process. aexlo catches its own panics, but a
  crash inside a plugin brings down the whole process. If isolation is
  required, run plugins in a separate process as the `aexlo` CLI does, or
  use [`aexlo-bridge`](wine.md#4-from-a-linux-program).
- Before allocating a frame, aexlo asks the allocator whether it can provide
  the memory and returns `AEXLO_ERR_LAYER` when it cannot. This is not a
  guarantee. If memory runs out later, for example because the plugin or
  another thread used it, the process aborts as any Rust program does.
  Because Linux and macOS overcommit memory by default, the allocator rarely
  refuses there, and the system ends the process instead.
- Of the host services (`AppHost`), only `PF_ABORT` and `PF_PROGRESS` are
  exposed. Observers, keyframes, masks, text layers, and projects are not
  exposed in the C API yet.
- A render stops early only when the plugin polls `PF_ABORT` or
  `PF_PROGRESS` and passes the cancel on. A plugin that never asks runs to
  the end of the frame, and only ending its process stops it sooner.
