# C API

English | [日本語](capi.ja.md)

`crates/aexlo-capi` builds aexlo as a C library, so a program in any
language with a C FFI can load After Effects plugins and render with them.
The header is [`crates/aexlo-capi/include/aexlo.h`](../crates/aexlo-capi/include/aexlo.h).

- [1. Build](#1-build)
- [2. Example](#2-example)
- [3. Rules](#3-rules)
- [4. Functions](#4-functions)
- [5. Changing the API](#5-changing-the-api)
- [6. Limitations](#6-limitations)

## 1. Build

```sh
cargo build -p aexlo-capi --release
```

`target/release` then holds:

| Platform | Shared library | Import library | Static library |
| --- | --- | --- | --- |
| Windows | `aexlo_capi.dll` | `aexlo_capi.dll.lib` | `aexlo_capi.lib` |
| macOS | `libaexlo_capi.dylib` | | `libaexlo_capi.a` |

A program that links the static library also needs the system libraries
Rust's standard library uses; `cargo rustc -p aexlo-capi --crate-type staticlib -- --print native-static-libs`
lists them.

## 2. Example

[`crates/aexlo-capi/examples/render.c`](../crates/aexlo-capi/examples/render.c)
loads a plugin, lists its parameters, renders a frame and saves it as a PPM
image. On Windows:

```sh
cargo build -p aexlo-capi
clang crates/aexlo-capi/examples/render.c -I crates/aexlo-capi/include \
  -L target/debug -laexlo_capi.dll -o render.exe
cp target/debug/aexlo_capi.dll .
./render.exe fixtures/plugins/windows/FillColor.aex out.ppm
```

The core of it:

```c
AexloLoadOptions opts = {0};
opts.struct_size = sizeof opts;
opts.width = 1920;
opts.height = 1080;

AexloInstance *fx = NULL;
if (aexlo_load("MyEffect.aex", &opts, &fx) != AEXLO_OK) {
  char message[512];
  aexlo_last_error(message, sizeof message, NULL);
  /* ... */
}

AexloParamValue amount = {AEXLO_PARAM_FLOAT_SLIDER};
amount.v.f = 0.5;
aexlo_set_param(fx, 1, &amount);

aexlo_set_time(fx, (AexloTime){0, 1, 30});
aexlo_render(fx, AEXLO_RENDER_AUTO);

AexloImage out = {1920, 1080, AEXLO_DEPTH_U8, AEXLO_ORDER_RGBA, 0, pixels};
aexlo_read_output(fx, &out);
aexlo_free(fx);
```

## 3. Rules

Every function follows these rules.

- **Status codes.** A function that can fail returns an `AexloStatus`.
  `AEXLO_OK` is success. For any other code, `aexlo_last_error` gives the
  message. Each thread has its own message, and a successful call does not
  clear it.
- **Results through pointers.** Values come back through pointer arguments.
- **Strings.** Strings passed in are UTF-8 and NUL-terminated. A function
  that returns a string writes it into a buffer the caller owns, so the
  caller never frees memory aexlo allocated. Pass `buf` NULL and `cap` 0 to
  ask for the length first; a buffer that is too short gets the string cut
  short and `AEXLO_ERR_BUFFER_TOO_SMALL`.

  ```c
  size_t len = 0;
  aexlo_about(fx, NULL, 0, &len);
  char *about = malloc(len + 1);
  aexlo_about(fx, about, len + 1, &len);
  ```

- **One thread per instance.** An instance belongs to the thread that loaded
  it. A call from another thread, `aexlo_free` included, returns
  `AEXLO_ERR_WRONG_THREAD` and does nothing. Plugins keep per-thread state,
  such as GPU contexts and window handles, so After Effects drives each
  instance from one thread at a time. Separate instances may run on
  separate threads.
- **No unwinding into C.** A panic inside aexlo returns `AEXLO_ERR_PANIC`.
  Free the instance afterwards.
- **Structs that grow.** `AexloLoadOptions` and `AexloParamInfo` start with
  `struct_size`. Set it to `sizeof` the struct. A library older than the
  header accepts a larger struct only when the fields it does not know are
  zero, so it never ignores a setting silently.
- **Enumerations are integers.** `AexloDepth`, `AexloParamKind` and the
  other enumerations are `int32_t` with `#define` constants. A value that
  names nothing returns `AEXLO_ERR_INVALID_ARGUMENT`.
- **Version.** `aexlo_abi_version()` returns the version the library
  implements; compare it with `AEXLO_ABI_VERSION` from the header.

## 4. Functions

| Function | What it does |
| --- | --- |
| `aexlo_abi_version` | The version of the C API the library implements |
| `aexlo_last_error` | The message for the last failed call on this thread |
| `aexlo_load` | Load a plugin from a file and run its setup |
| `aexlo_load_entry` | Drive an entry point already in the process, such as a plugin linked into the program |
| `aexlo_free` | Run setdown and free an instance |
| `aexlo_about` | The plugin's About text |
| `aexlo_param_count` | The number of parameters, the input layer at index 0 included |
| `aexlo_param_info` | A parameter's kind, flags, slider range and number of choices |
| `aexlo_param_name` | A parameter's name |
| `aexlo_param_choice` | A popup parameter's choice label (1-based) |
| `aexlo_get_param` / `aexlo_set_param` | Read and write a parameter value |
| `aexlo_set_input` | Set the input layer to a copy of an image |
| `aexlo_set_output_size` | Set the output frame size |
| `aexlo_set_time` | Set the time of the next render |
| `aexlo_render` | Render along a render path |
| `aexlo_output_info` | The output frame's size and depth |
| `aexlo_read_output` | Copy the output into an image, converting depth and channel order |

`AexloParamValue` is a `kind` and a union `v`. Read and write the member
that `kind` names: `f` for a float slider, `checkbox` for a checkbox, and so
on. The union is 64 bytes, so members added later do not change its size.

## 5. Changing the API

The header is generated from the crate by cbindgen, and
`cargo test -p aexlo-capi --test header` fails when the checked-in header is
out of date. After changing the API, regenerate it:

```sh
AEXLO_CAPI_UPDATE_HEADER=1 cargo test -p aexlo-capi --test header
```

Once the API is released, do not change the signature of a function or the
layout of a struct. Add a new function instead, or add a field at the end of
a struct that has `struct_size`, with 0 meaning the old behavior. Raise
`AEXLO_ABI_VERSION` when you break compatibility.

## 6. Limitations

- The plugin runs in the caller's process. aexlo catches its own panics, but
  a crash inside the plugin takes the program down. When it must not, run
  the plugin in another process, as the `aexlo` CLI does, or through
  [`aexlo-bridge`](wine.md#4-from-a-linux-program).
- The host services (`AppHost`), observers, keyframes, layer parameters,
  masks, text layers and projects are not in the C API yet.
