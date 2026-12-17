# Host API — letting an application reimplement the host

English | [日本語](host-api.ja.md)

**Status: design.** Nothing described here is implemented yet. This document
lays out the target API that lets an embedding application answer for the
parts of After Effects that differ from one application to another (such as
projects, comps, layers, frames at arbitrary times, GPU devices, and UI),
while aexlo remains the runtime for the effect contract. It was designed
without regard for compatibility with the current API.

To a plugin, aexlo is the host. Throughout this document, **Host** refers to
the trait an embedding application implements, and **aexlo** refers to the
crate that sits between that trait and the plugin.

- [1. Premises](#1-premises)
- [2. Principles](#2-principles)
- [3. Who owns what](#3-who-owns-what)
- [4. API](#4-api)
- [5. Rules every Host method follows](#5-rules-every-host-method-follows)
- [6. Pointer lifetimes](#6-pointer-lifetimes)
- [7. Field notes: Motolii](#7-field-notes-motolii)
- [8. Rejected alternatives](#8-rejected-alternatives)

## 1. Premises

Every After Effects effect plugin exports a single entry point:
`EffectMain(cmd, in_data, out_data, params, output, extra)`. The host drives
it by sending commands in a fixed lifecycle order (`GLOBAL_SETUP`,
`PARAMS_SETUP`, `SEQUENCE_SETUP`, renders, and setdowns). While a command is
running, the plugin can reach the host through only three channels:

- `in_data->utils`, the legacy callback table (`PF_UtilCallbacks`),
- `in_data->pica_basicP->AcquireSuite(name, version)`, the SDK suites,
- values passed in `params[]`, `out_data`, and `extra`.

Any host API has to work within five constraints imposed by this model:

1. **Fixed C ABI.** Every struct layout and function signature is fixed by
   the After Effects SDK headers.
2. **Host-owned pointers.** Plugins hold on to pointers returned by the host,
   so something must own their memory until the SDK allows release.
3. **Synchronous, re-entrant plugin callbacks.** While aexlo is executing a
   command inside the plugin, the plugin calls back into the host
   synchronously.
4. **No unwinding across FFI.** Neither a Rust panic nor a structured
   exception may cross the FFI boundary.
5. **Thread and process boundaries.** `PluginInstance` is `!Send`, and on
   Linux a Windows plugin runs in another process under Wine.

Because of these constraints, the replaceable unit in this design is a
**meaning**, not an SDK suite: the embedding application implements a Rust
trait expressed in host semantics rather than raw C function tables.

## 2. Principles

1. **aexlo is the runtime for the effect contract (the PF API).** The After
   Effects SDK has two sides: the PF API (the effect contract) and AEGP (the
   application model of projects, comps, and layers). That application model
   belongs to the Host. aexlo keeps no model of it and does not try to become
   an After Effects clone.
2. **The Host answers SDK calls directly, through a thin adapter.** For each
   incoming SDK call, aexlo decodes the C arguments, calls one Host method,
   and encodes the result back into C. There is no intermediate concept such
   as a scene. The C ABI affects only this decoding and encoding layer, never
   what the Host answers.
3. **The public API is shaped by meaning.** It does not follow aexlo's
   internals, and it is not shaped for speculative speed: because neither the
   Host nor the plugin is known in advance, nothing can be measured to
   justify an optimization-driven shape.
4. **The contract speaks After Effects' semantics** (keyframes,
   interpolation, time mapping, parenting). Each Host translates its own
   model into those concepts.

## 3. Who owns what

### aexlo

- **The ABI:** suites and their versions, conversion between Rust values and
  C structs, handle and memory lifetimes, and the FFI boundary.
- **The plugin instance:** the loaded plugin library and the plugin's own
  state (`global_data`, `sequence_data`, and UI contexts).
- **Parameter state:** values and tracks, evaluating them with After Effects'
  keyframe semantics, serving them through every SDK path (`params[]`,
  `PF_CHECKOUT_PARAM`, AEGP streams, the Keyframe Suite, and the Param Utils
  Suite), type checks, and recording which times the plugin read.
- **Plugin writes:** showing a plugin its own writes while its command is
  running, then committing them to the Host as a single change set when the
  command ends.
- **Execution and observation:** command order, built-in SDK computations
  (iterate, transform, sampling), observation (`Observer`), and minimal
  inspection hooks (`debug_state`, `read_allocation`) for tools such as
  `inspect`. Strict-mode checks live outside `aexlo` in a separate crate built
  on `Observer` and `render_into`.

### Host

| Responsibility | What it answers |
| --- | --- |
| AEGP queries | Layers, comps, streams, masks, and text. IDs are opaque values chosen by the Host; the Host also answers time mapping and transform matrices. |
| Parameter values | Optionally, the value of a parameter at a given time when it comes from the Host's own evaluator (such as expressions or live input). |
| Frames | A layer's pixels at a given time. |
| GPU | The device plugins render on. |
| UI and platform | Colors, fonts, language, progress dialogs, the Info panel, tools, and windows. |
| Changes | What the plugin changed, delivered once per command (the unit of undo). |

The embedding application sets parameter state on an instance with
`set_param` and `set_param_track`. Whether the Host's methods are split into
several traits is a matter of organization, not structure; keeping them in
one trait keeps the API small.

## 4. API

### Host

The embedding application implements `Host` to answer callbacks from aexlo.
Every method has a default implementation, so an application only implements
the parts it supports.

```rust
pub enum HostError { Unsupported, Failed(String) }
pub type HostResult<T> = Result<T, HostError>;

// Opaque IDs; the Host decides what they mean.
pub struct EffectId(u64);
pub struct LayerId(u64);
pub struct CompId(u64);
pub struct StreamId(u64);

pub trait Host: Send + Sync {
    // AEGP queries. The effect's own layer has a minimal default answer;
    // everything else defaults to Unsupported.
    fn effect_layer(&self, e: EffectId) -> HostResult<LayerId> { /* minimal answer */ }
    fn layer_name(&self, l: LayerId) -> HostResult<String> { Err(HostError::Unsupported) }
    // ... comps, streams, masks, text

    // Parameter values from the Host's own evaluator.
    // On Unsupported, aexlo falls back to the state set with set_param / set_param_track.
    fn param_value(&self, e: EffectId, index: usize, time: TimePoint) -> HostResult<ParamValue> { Err(HostError::Unsupported) }

    // Pixels.
    fn frame(&self, req: &FrameRequest) -> HostResult<Image> { Err(HostError::Unsupported) }
    // On Unsupported, aexlo uploads the result of frame().
    fn frame_gpu(&self, req: &FrameRequest) -> HostResult<GpuImage> { Err(HostError::Unsupported) }

    // On Unsupported, aexlo creates its own GPU device.
    fn gpu_device(&self) -> HostResult<GpuDevice> { Err(HostError::Unsupported) }

    // UI and platform
    // ...

    // Change notifications, delivered once per command.
    fn params_changed(&self, e: EffectId, c: &ParamChanges) {}
    fn apply_aegp(&self, c: &AegpChanges) -> HostResult<()> { Err(HostError::Unsupported) }
}
```

### Loading

`PluginInstance` represents one loaded plugin. `LoadOptions` holds everything
that must be decided before setup starts, and `PluginInstance::load` /
`PluginInstance::load_with` run setup before returning the instance.

```rust
// Minimal load with the default Host and LoadOptions::default().
let mut fx: PluginInstance = PluginInstance::load(path)?;

// Configured load: decide everything before setup starts.
let mut fx: PluginInstance = PluginInstance::load_with(
    path,
    LoadOptions {
        host: Some(host.clone()),     // optional: uses a default Host when None
        id: Some(EffectId(..)),       // optional: aexlo assigns one when None
        observer: Some((obs, level)), // optional: observe setup commands too
        parallel_iterate: true,       // optional: run iterate callbacks in parallel
        ..Default::default()
    },
)?; // runs GLOBAL_SETUP, PARAMS_SETUP, SEQUENCE_SETUP
```

- Both the `EffectId` and the `Host` must be decided in `LoadOptions` before
  setup begins, because a plugin may already query AEGP during
  `SEQUENCE_SETUP`.
- The Host is passed as `Arc<dyn Host>`: multiple instances share it, and
  each instance keeps it alive while the plugin may call back.
- There is no process-wide Host. A set-once global would stop two independent
  crates in the same process from both using aexlo, and would stop tests from
  each using their own Host. An application with several documents tells them
  apart with `EffectId`.
- `EffectId` names an effect in the Host's AEGP world (layers and comps).
  Because AEGP queries can also inspect other effects on a layer beyond the
  currently loaded `PluginInstance`, the type stays `EffectId` rather than
  `InstanceId`. An application whose Host answers no AEGP queries can omit it.
- Teardown (`GPU_DEVICE_SETDOWN`, `SEQUENCE_SETDOWN`, arbitrary-data disposal,
  `GLOBAL_SETDOWN`) runs on `Drop`. For simple single-frame processing without
  writing a custom `Host`, aexlo can provide a small built-in `Host` helper
  (such as `StaticHost`) rather than keeping frame state on `PluginInstance`.
- Loaded plugin binaries stay mapped for the lifetime of the process rather than
  being unloaded on `Drop`. After Effects never unloads a plugin while running,
  and plugins with background threads (such as a Rust `rayon` pool) or static
  state crash if their binary is unmapped after `GLOBAL_SETDOWN`.

### Metadata and capabilities

Static metadata and capabilities established during `GLOBAL_SETUP` and
`PARAMS_SETUP` live in `PluginInfo`, leaving only command-bearing or dynamic
queries as separate methods:

```rust
fx.id() -> EffectId;
fx.info() -> &PluginInfo;              // version, out_flags, out_flags2, supported_depths,
                                       // supported_pixel_formats, supports_smart_render(),
                                       // supports_gpu(), has_options_button(), has_custom_ui()
fx.options_button_name() -> Option<&str>;
fx.about(&mut self) -> Result<String>; // dispatches PF_Cmd_ABOUT
```

### Parameters and UI commands

After loading, the caller reads the plugin's declared parameter definitions
and populates aexlo's parameter state with static values or keyframed tracks:

```rust
// Definitions (including dynamic UI flag updates from PF_UpdateParamUI).
fx.param_defs() -> &[ParamDef];
fx.param_def(index: usize) -> Option<&ParamDef>;
fx.param_indices(name: &str) -> Vec<usize>;

// State (layer parameters take ParamValue::Layer(Option<LayerId>)).
fx.set_param(index: usize, value: ParamValue) -> Result<()>;
fx.set_param_track(index: usize, track: Track<ParamValue>) -> Result<()>;
fx.param_at(index: usize, time: TimePoint) -> Option<ParamValue>;
fx.param_track(index: usize) -> Option<&Track<ParamValue>>;

// UI commands (time is passed as an argument, not stored on the instance).
fx.user_changed_param(index: usize, time: Time) -> Result<()>;
fx.update_params_ui(time: Time) -> Result<()>;
fx.open_options_dialog(time: Time) -> Result<String>; // PF_Cmd_DO_DIALOG

fx.draw_custom_ui(index: usize, time: Time, size: (u32, u32)) -> Result<CustomUiDraw>;
fx.send_custom_ui_event(index: usize, time: Time, event: &CustomUiEvent) -> Result<CustomUiResponse>;
```

- `ParamDef` carries kind-specific attributes (slider ranges, popup choices,
  button labels, custom-UI sizes), avoiding a proliferation of per-index
  getters on `PluginInstance`.
- Because current time is no longer mutable state on the instance, reading a
  parameter value uses `param_at(index, time)`, and UI commands take
  `time: Time`.

### Rendering

```rust
pub struct RenderRequest {
    pub time: Time,
    pub downsample: (Downsample, Downsample),
    pub region: Option<Rect>,
    pub depth: PixelDepthKind,
    pub path: RenderPath,              // defaults to Auto; tools can force Legacy / Smart / Gpu
}

pub trait RenderMonitor: Send + Sync {
    fn is_cancelled(&self) -> bool { false }
    fn progress(&self, _current: i32, _total: i32) {}
}
// AtomicBool implements RenderMonitor out of the box.

// Single-step: aexlo allocates the output Image.
let img: Image = fx.render(&req, monitor)?; // monitor: Option<&dyn RenderMonitor>

// Two-step: resolve output spec first, then render directly into caller memory.
let prep: PreparedRender<'_> = fx.prepare(&req, monitor)?;
let spec: &OutputSpec = prep.spec();

// CPU-only callers (automatically reads back if rendered on GPU):
prep.render_into(&mut img.as_mut())?;

// GPU-aware callers:
match fx.prepare(&req, monitor)? {
    PreparedRender::Gpu(gpu) => gpu.render_into(&mut gpu_img.as_mut())?,
    PreparedRender::Cpu(cpu) => cpu.render_into(&mut cpu_img.as_mut())?,
}
```

- Time is an argument in `RenderRequest` rather than mutable state on the
  instance, matching how After Effects passes it in `in_data`.
- Cooperative cancellation (`PF_ABORT`) and progress reporting (`PF_PROGRESS`)
  belong to one render rather than to the Host, so they are passed in as
  `Option<&dyn RenderMonitor>`. Cancellation has a single source of truth in
  `is_cancelled()`, which aexlo also checks right after `progress()` to return
  `PF_Interrupt_CANCEL`. `AtomicBool` implements `RenderMonitor`, so callers
  that only need cancellation can pass `Some(&cancel)` without defining a type.
- The output rectangle is not known until after pre-render (`result_rect`;
  for example, a glow expands past its input). Two-step rendering uses
  `PreparedRender<'_>`, an RAII guard that borrows `&mut PluginInstance`:
  - Exclusive borrowing prevents intervening mutations between `prepare` and
    `render_into`, and consuming `self` prevents rendering twice or with a
    mismatched request.
  - Dropping an unused `PreparedRender` releases `pre_render_data`
    automatically.
  - Splitting into `PreparedRender::Gpu(GpuRender<'_>)` and
    `PreparedRender::Cpu(CpuRender<'_>)` makes passing the wrong buffer kind a
    compile-time error, while CPU-only callers can call
    `PreparedRender::render_into(&mut ImageMut)` without matching.
  - `fx.render(&req, monitor)` combines `prepare`, allocation, and
    `render_into`.

### Images

```rust
pub struct Image;              // owned
pub struct ImageRef<'a>;       // shared borrow, with rowbytes
pub struct ImageMut<'a>;       // mutable borrow, with rowbytes
pub struct GpuImage;           // on the Host's or aexlo's GPU device
pub struct GpuImageMut<'a>;
// Explicit conversion to RGBA via ImageRef::write_rgba8 or pixel::convert.
```

- Every image uses After Effects' pixel layout: ARGB channel order with After
  Effects' value ranges (8 bpc `0..=255`, 16 bpc `0..=32768`, 32 bpc float).
  Enforcing this in the types ensures `render_into` never converts behind the
  caller's back; a caller that wants RGBA converts explicitly.
- CPU `render_into` passes the caller's `ImageMut` buffer directly to the
  plugin without clearing or copying it. aexlo copies image buffers only when
  uploading or reading back on the GPU path.
- These types are deliberately not called `Layer`, which is what AEGP calls a
  layer. Likewise, the GPU types are named `GpuImage` rather than
  `DeviceImage` to avoid colliding with CUDA's Host/Device terminology when
  `Host` already names the embedding-application trait.

### GPU

In After Effects, the host picks the GPU device and the plugin uses it
through the GPU Device Suite, so device ownership belongs to the Host. GPU
buffers cannot be shared across different contexts, which is why `frame_gpu`
and `PreparedRender::Gpu` only apply when the Host also provides `gpu_device`.
A Host that provides neither gets today's behavior: aexlo owns the device and
uploads/reads back CPU frames internally.

### Observation and inspection

```rust
fx.set_observer(observer: Option<Arc<dyn Observer>>, level: ObserveLevel);
fx.set_parallel_iterate(parallel: bool);
fx.parallel_iterate() -> bool;
fx.debug_state() -> DebugState;
fx.read_allocation(address: usize, offset: usize, len: usize) -> Option<Vec<u8>>;
```

- Strict mode (`Strict`, `StrictReport`, `finish`) is removed from `aexlo`
  itself. Allocation-leak and checkout-protocol checks live in an external
  crate on top of `Observer` (with `address` added to `CheckoutEvent`), and
  unwritten-pixel and output guard-band checks work outside `aexlo` by
  pre-filling and padding the `ImageMut` passed to `render_into`. Guard bands
  around plugin-allocated scratch worlds (`PF_NewWorld`) cannot be layered on
  from outside and are deliberately dropped.
- `debug_state()` exposes a low-level snapshot (`global_data`, `sequence_data`,
  last `PF_OutData`) for tools like `aexlo inspect`, clearly distinguished from
  serializable effect state.

## 5. Rules every Host method follows

- **Owned values only across the boundary.** The Host never sees a raw
  pointer.
- **Uniform `HostResult<T>` returns with `Unsupported` as the default.** When
  a method returns `HostError::Unsupported`, aexlo reports the corresponding
  SDK `PF_Err` to the plugin and records an `UnsupportedEvent` with the
  observer, so `aexlo compat` can measure what a Host lacks. The sole
  exception to the `Unsupported` default is the minimal answer implied by the
  effect contract itself: the effect sits on one layer filling a comp of its
  input's size.
- **Typed IDs and extensible enums.** IDs are typed (`EffectId`, `LayerId`,
  ...), and SDK enums are `#[non_exhaustive]` with a `Raw(i32)` escape.
- **No re-entrancy into the calling instance.** A Host method is never handed
  the `PluginInstance` that triggered the callback, so it cannot touch that
  instance while a command is running.
- **`Send + Sync`.** Plugins may call SDK suites from threads they spawn
  themselves.
- **Expressible in a C API.** Every method must map to a struct of function
  pointers plus `user_data`: no generics and no borrowed return values.
- **Stable answers during a render.** AEGP answers must not change during a
  single render; upholding that is the Host's responsibility. For parameter
  state, aexlo guarantees it.

## 6. Pointer lifetimes

aexlo owns every pointer the plugin holds and keeps its backing memory alive
until the point the SDK contract says it may be released.

| Pointer | Valid for (SDK contract) | What aexlo does |
| --- | --- | --- |
| `in_data`, `params[]`, output world, `extra` | Duration of the command | Keeps them on the instance or the stack and drops them when the command ends |
| Checked-out parameters and layer pixels (`PF_CHECKOUT_PARAM`, `checkout_layer_pixels`) | Until checked in, or until the command ends | Retains the `Image` returned by the Host until then |
| Memory requested by the plugin (`PF_NEW_HANDLE`, Handle Suite, `PF_NEW_WORLD`) | Until the plugin disposes of it | Tracks allocations and rejects handles it does not know |
| `global_data`, `sequence_data` | Until setdown | Carries them across commands on the instance |
| Strings returned through AEGP (`AEGP_MemHandle`) | Until `AEGP_FreeMemHandle` | Allocates and tracks them |
| AEGP handles (`AEGP_LayerH`, `AEGP_StreamRefH`, ...) | Until disposed (some are never disposed) | Wraps the Host's ID; never issues the same value twice |

aexlo also owns objects the plugin lends it (arbitrary data handles, AEGP
hook callbacks, and their `refcon`) so that nothing is called after the
plugin library is unloaded. If the Host removes something an AEGP handle
names, the handle's memory still belongs to aexlo; the Host simply answers
the next query about it with an error. The Host never has to reason about
pointer lifetimes.

## 7. Field notes: Motolii

[Motolii](https://github.com/oshikaidesu/motolii), a video editor written in
Dart and C++ for macOS, embeds aexlo v0.1.1 in an isolated worker process
(`motolii_ae_worker`) so that a crashing or hanging plugin cannot take the
editor down. It probes plugins (about metadata, capabilities, and parameter
definitions) and renders frames: for each frame it sets downsample, render
size, and time, supplies the input layer, parameter values, and layer
parameters, calls `render_frame`, and returns the output. It uses the default
headless host and none of `AppHost`, projects, tracks, masks, or text.

What Motolii shows about this design:

1. **The parameter value hook is needed from the start.** Motolii evaluates
   its own animation—After Effects expressions included—and sends each
   frame's values to the worker. Those cannot be translated into a `Track`,
   so without `param_value`, a `PF_CHECKOUT_PARAM` call at another time gets
   only the current frame's value.
2. **`frame()` closes a gap that occurs in practice.** Because the input
   image and layer parameters arrive as one picture per frame, a plugin that
   asks for pixels at another time cannot be served today.
3. **`RenderRequest` matches how Motolii renders today.** It already sets
   time, size, and downsample right before rendering each frame.
4. **ARGB image types with explicit conversion fit naturally.** Motolii
   already converts to and from RGBA itself.
5. **Time handling needs helpers.** Motolii detects NTSC frame rates (23.976,
   29.97, 59.94) by hand.
6. **Pull callbacks carry a cost for out-of-process embedders.** To use
   `frame()` or `param_value`, Motolii's own IPC must let the worker query
   the editor back.

## 8. Rejected alternatives

| Alternative | Why not |
| --- | --- |
| Replacing raw suites | Every Host would have to reimplement suite versions, handles, `AEGP_MemHandle`, time units, error codes, and the FFI boundary, all of which are the same for every Host. |
| A project/comp/layer model inside aexlo | That is After Effects' application model and would turn aexlo into an After Effects clone. Applications such as Premiere host effects without comps. |
| A `Scene` trait or an in-memory scene implementation | Introduces an intermediate concept between SDK calls and the Host when the Host can answer each call directly. Moving the model into another crate would not stop it from being a clone. |
| Answering every parameter value through the Host only | Storing values and keyframes and evaluating them with After Effects' semantics is part of the effect contract and is the same for every Host. The Host only needs to override values it evaluates itself. |
| A batch `values()` method alongside `value()` | Proposed for speed, which neither aexlo nor the Host can measure without a known Host and plugin. Because parameter state now lives in aexlo, the question disappears. |
| A process-wide Host (`Host::install`) | Two independent users of aexlo in one process would collide, and tests could not each use their own Host. |
| Deferred setup instead of upfront load options | Turns ordering constraints into runtime errors: callers must remember which calls trigger setup, setup errors surface from unrelated calls, and plugin side effects (such as license dialogs) can happen mid-render. |
| A `Runtime` object | Shared state (AEGP registrations, persistent data) belongs to the process; wrapping it in an object would not express its ownership. |
| A separate `PluginLoader` builder type | With upfront configuration represented as a plain `LoadOptions` struct, a separate `PluginLoader` type either holds no state (becoming a bare namespace) or forces splitting shared options (`Host`, `parallel_iterate`) from per-instance ones (`EffectId`). Keeping `PluginInstance::load` / `load_with` and a `Clone`able `LoadOptions` keeps the public type set minimal, supports template reuse via `..base.clone()`, and maps directly to the C API. |
| Naming the instance `Effect` or `EffectInstance` | `Effect` collides with the embedding application's own model and frames the type around compositing, whereas tools like `inspect` and `bench` drive a loaded plugin without rendering as their primary goal. `PluginInstance` names a live loaded plugin and matches plugin-host conventions (such as JUCE's `AudioPluginInstance`). |
| Unguarded two-step `prepare(&req)` + `render_into(&req, ...)` | Lets callers pass a different `RenderRequest`, mutate the instance in between, or leak `pre_render_data` on early exit. `PreparedRender<'_>` (`Cpu` / `Gpu`) prevents all three at compile time and cleans up in `Drop`. |
| Keeping strict mode inside `aexlo` | Leak tracking, checkout checks, unwritten-pixel detection, and output guard bands all work in an external crate built on `Observer` and non-clearing `render_into`. Only `PF_NewWorld` scratch-world guard bands require internal hooks, which is not worth coupling tooling into the runtime. |
| Naming GPU/render types `DeviceImage` and `RenderControl` | "Device" invokes CUDA's Host/Device pair when `Host` already names the embedding-application trait (`GpuImage` avoids the clash). `RenderControl` overstates cooperative cancellation and progress notification (`RenderMonitor` matches what it actually does). |
| Unloading plugin binaries on `Drop` (or a `keep_loaded` option) | After Effects never unloads a plugin while running, so real-world plugins are not built to survive `dlclose` / `FreeLibrary` (background threads or static state outliving `GLOBAL_SETDOWN` crash the process). Keeping binaries mapped unconditionally matches After Effects and avoids a hazardous default; callers that need to release binaries (such as plugin scanning or hot-reload) can isolate loading in a worker process. |
