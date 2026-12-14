# Host API — letting an application reimplement the host

English | [日本語](host-api.ja.md)

**Status: design.** Nothing here is implemented yet. This is the API aexlo
moves towards so that an application can answer for the parts of After
Effects that differ from one application to the next. It was designed without
regard for compatibility with the current API.

To a plugin, aexlo is the host. In this document, **Host** names the trait an
embedding application implements, and **aexlo** names the crate that sits
between that trait and the plugin.

- [1. Premises](#1-premises)
- [2. Principles](#2-principles)
- [3. Who owns what](#3-who-owns-what)
- [4. API](#4-api)
- [5. Rules every Host method follows](#5-rules-every-host-method-follows)
- [6. Pointer lifetimes](#6-pointer-lifetimes)
- [7. Field notes: Motolii](#7-field-notes-motolii)
- [8. Rejected alternatives](#8-rejected-alternatives)

## 1. Premises

A plugin exports one entry point, `EffectMain(cmd, in_data, out_data, params,
output, extra)`, and the host calls it with commands in a fixed order
(`GLOBAL_SETUP`, `PARAMS_SETUP`, `SEQUENCE_SETUP`, renders, setdowns). While a
command runs, the plugin reaches the host in three ways only:

- `in_data->utils`, the old callback table (`PF_UtilCallbacks`),
- `in_data->pica_basicP->AcquireSuite(name, version)`, the suites,
- values in `params[]`, `out_data` and `extra`.

The design has to live with these constraints:

1. The ABI is C and fixed by the SDK headers.
2. A plugin keeps pointers the host gave it, so someone must own their memory.
3. Calls are synchronous and re-entrant: the plugin calls back while one of
   its commands is running.
4. Neither a Rust panic nor a structured exception may cross the FFI boundary.
5. An instance is `!Send`, and on Linux a Windows plugin runs in another
   process (Wine).

The replaceable unit is a **meaning**, not a suite: the application implements
a Rust trait, not C function tables.

## 2. Principles

1. **aexlo is the runtime for the effect contract (the PF API).** The After
   Effects application model that AEGP exposes (project, comp, layer) belongs
   to the Host. aexlo keeps no model of it and does not become an After
   Effects clone.
2. **The Host answers SDK calls directly, through a thin adapter.** For each
   call aexlo decodes the C arguments, calls one Host method, and encodes the
   answer. There is no intermediate concept such as a scene. The C ABI only
   affects that decoding and encoding, never what the Host answers.
3. **The shape of the public API follows meaning.** Not aexlo's internals, and
   not speed: neither the Host nor the plugin is known in advance, so nothing
   can be measured to justify a shape.
4. **The contract speaks After Effects' meanings** (keyframes, interpolation,
   time mapping, parenting). A Host translates its own model into them.

## 3. Who owns what

### aexlo

- The ABI: suites and their versions, conversion between Rust values and C
  structs, handle and memory lifetimes, the FFI boundary.
- The effect instance: the loaded library and the plugin's own state
  (global and sequence data, UI contexts).
- **Parameter state**: values and tracks, their evaluation with After Effects'
  keyframe semantics, serving them through every SDK path (`params[]`,
  `PF_CHECKOUT_PARAM`, AEGP streams, the Keyframe and Param Utils suites),
  type checks, and the times the plugin read.
- Plugin writes: shown to the plugin while its command runs, then committed
  as one change set when the command ends.
- Command order, the SDK's computations (iterate, transform, sampling),
  strict mode and observation.

### Host

| Part | What it answers |
|---|---|
| AEGP queries | Layers, comps, streams, masks, text. Ids are opaque values the Host chooses; the Host also answers time mapping and matrices. |
| Parameter values | Optionally, the value of a parameter at a time, for values that come from the Host's own evaluator (expressions, live input). |
| Frames | A layer's pixels at a time. |
| GPU | The device plugins render on. |
| UI and platform | Colours, fonts, language, progress dialogs, the Info panel, tools, windows. |
| Changes | What the plugin changed, once per command (the unit of undo). |

The Host sets parameter state with `set_param` and `set_param_track`. Whether
the Host's methods are split into several traits is a matter of organisation,
not structure; one trait keeps the API small.

## 4. API

### Host

```rust
pub enum HostError { Unsupported, Failed(String) }
pub type HostResult<T> = Result<T, HostError>;

// Opaque ids; the Host decides what they mean.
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
    // Unsupported: aexlo answers from the state set with set_param / set_param_track.
    fn param_value(&self, e: EffectId, index: usize, time: TimePoint) -> HostResult<ParamValue> { Err(HostError::Unsupported) }

    // Pixels.
    fn frame(&self, req: &FrameRequest) -> HostResult<Image> { Err(HostError::Unsupported) }
    // Unsupported: aexlo uploads frame().
    fn frame_gpu(&self, req: &FrameRequest) -> HostResult<DeviceImage> { Err(HostError::Unsupported) }

    // Unsupported: aexlo creates its own device.
    fn gpu_device(&self) -> HostResult<GpuDevice> { Err(HostError::Unsupported) }

    // UI and platform
    // ...

    // Change notifications, once per command.
    fn params_changed(&self, e: EffectId, c: &ParamChanges) {}
    fn apply_aegp(&self, c: &AegpChanges) -> HostResult<()> { Err(HostError::Unsupported) }
}
```

### Loading

```rust
let mut fx: EffectInstance = aexlo::loader(path)
    .host(host.clone())   // optional: a default Host when omitted
    .id(EffectId(..))     // optional: aexlo assigns one when omitted
    .load()?;             // GLOBAL_SETUP, PARAMS_SETUP, SEQUENCE_SETUP run here
```

- Nothing runs before `.load()`. The id and the Host must be known by then,
  because a plugin may already query AEGP during `SEQUENCE_SETUP`. Other
  load-time settings (observer, strict mode, keeping the library loaded) go in
  the same chain.
- The Host is an `Arc<dyn Host>`: instances share it, and each instance keeps
  it alive while the plugin may call back.
- There is no process-wide Host. A set-once global stops two independent
  crates in one process from both using aexlo, and stops tests from using a
  Host each. One application with several documents tells them apart with
  `EffectId`.
- `EffectId` names the effect in the Host's world. A Host that answers no AEGP
  queries can leave it out.

### Parameters

```rust
fx.param_defs() -> &[ParamDef];
fx.set_param(index, ParamValue)?;
fx.set_param_track(index, Track<ParamValue>)?;
```

### Rendering

```rust
let spec: OutputSpec = fx.prepare(&RenderRequest { time, downsample, region, depth })?;
fx.render_into(&req, &mut ImageMut, &dyn RenderControl)?;
fx.render_into_device(&req, &mut DeviceImageMut, &dyn RenderControl)?;
let img: Image = fx.render(&req, &dyn RenderControl)?;   // prepare + render_into
```

- Time is an argument, not state, as it is in `in_data`.
- Abort and progress belong to one render, not to the Host, so they come in as
  `&dyn RenderControl`.
- The output rectangle is only known after pre-render (`result_rect`; a glow
  grows past its input), so rendering into a caller's buffer takes two steps.
  `render()` runs both and allocates.

### Images

```rust
pub struct Image;              // owned
pub struct ImageRef<'a>;       // shared borrow, with rowbytes
pub struct ImageMut<'a>;       // mutable borrow, with rowbytes
pub struct DeviceImage;        // on the Host's or aexlo's GPU device
pub struct DeviceImageMut<'a>;
pub fn convert(src: &ImageRef, dst: &mut RgbaMut);
```

- Every image is in After Effects' layout: ARGB, with After Effects' value
  ranges (8 bpc `0..=255`, 16 bpc `0..=32768`, 32 bpc float). The types
  enforce it, so `render_into` never converts behind the caller's back; a
  caller that wants RGBA calls `convert`.
- The only copies aexlo makes are ones the caller opts into: strict mode
  (guard bands and poison need their own buffer) and the GPU path.
- These types are not called `Layer`, which is what AEGP calls a layer.

### GPU

In After Effects the host picks the device and the plugin uses it through the
GPU Device Suite, so the device belongs to the Host. Buffers on different
contexts cannot be shared, which is why `frame_gpu` only makes sense when the
Host also provides `gpu_device`. A Host that provides neither gets today's
behaviour: aexlo owns the device and uploads frames from the CPU.

## 5. Rules every Host method follows

- Only owned values cross the boundary; the Host never sees a raw pointer.
- Every method returns `HostResult<T>`. The default is `Unsupported`, which
  aexlo reports to the plugin as the SDK's `PF_Err` and to the observer as an
  `UnsupportedEvent`, so `aexlo compat` can measure what a Host lacks. The one
  exception is the minimal answer the effect contract implies: the effect
  sits on one layer filling a comp of its input's size.
- Ids are typed (`EffectId`, `LayerId`, ...), and SDK enums are
  `#[non_exhaustive]` with a `Raw(i32)` escape.
- No re-entrancy: a Host method is never handed the instance that is calling,
  so it cannot touch it.
- `Send + Sync`, because plugins may call suites from their own threads.
- Every method can be expressed in the C API as a struct of function pointers
  plus `user_data`: no generics, no borrowed return values.
- During one render the AEGP answers must not change; that is the Host's
  responsibility. For parameter state aexlo guarantees it.

## 6. Pointer lifetimes

aexlo owns every pointer the plugin holds, and keeps it until the point the
SDK says it may be released.

| Pointer | Valid for (SDK contract) | What aexlo does |
|---|---|---|
| `in_data`, `params[]`, the output world, `extra` | The command | Keeps them on the instance or the stack, drops them when the command ends |
| Checked-out parameters and layer pixels (`PF_CHECKOUT_PARAM`, `checkout_layer_pixels`) | Until checked in, or the end of the command | Keeps the `Image` the Host returned until then |
| Memory the plugin asked for (`PF_NEW_HANDLE`, the Handle Suite, `PF_NEW_WORLD`) | Until the plugin disposes of it | Records it; rejects handles it does not know |
| `global_data`, `sequence_data` | Until setdown | Carries them across commands on the instance |
| Strings returned through AEGP (`AEGP_MemHandle`) | Until `AEGP_FreeMemHandle` | Allocates and tracks them |
| AEGP handles (`AEGP_LayerH`, `AEGP_StreamRefH`, ...) | Until disposed (some never are) | Wraps the Host's id; never issues the same value twice |

aexlo also owns what the plugin lends it (arbitrary data handles, AEGP hook
callbacks and their `refcon`) so that nothing is called after the library is
unloaded. When the Host removes something an AEGP handle names, the handle's
memory is still aexlo's; the Host answers the next query about it with an
error. The Host never reasons about pointer lifetimes.

## 7. Field notes: Motolii

[Motolii](https://github.com/oshikaidesu/motolii), a video editor (Dart and
C++, macOS), embeds aexlo v0.1.1 in an isolated worker process
(`motolii_ae_worker`) so that a crashing or hanging plugin cannot take the
editor down. It probes plugins (about, capabilities, parameter definitions)
and serves frames: for each frame it sets downsample, render size and time,
then the input layer, parameter values and layer parameters, calls
`render_frame`, and returns the output. It uses the default headless host and
none of `AppHost`, projects, tracks, masks or text.

What it shows about this design:

1. **The parameter value hook is needed from the start.** Motolii evaluates
   its own animation, After Effects expressions included, and sends each
   frame's values. Those cannot be translated into a `Track`, so without
   `param_value` a `PF_CHECKOUT_PARAM` at another time gets the current value.
2. **`frame()` closes a gap that occurs in practice.** The input and layer
   parameters arrive as one picture per frame, so a plugin that asks for
   another time cannot be served.
3. **`RenderRequest` matches how it renders today**: time, size and
   downsample are set, then the frame is rendered.
4. **ARGB types with an explicit `convert` fit**: Motolii already converts
   to and from RGBA itself.
5. **Time needs helpers**: Motolii detects NTSC rates (23.976, 29.97, 59.94)
   by hand.
6. **Pull costs an out-of-process embedder something**: to use `frame()` or
   `param_value`, Motolii's own IPC must let the worker ask the editor
   questions back.

## 8. Rejected alternatives

| Alternative | Why not |
|---|---|
| Replacing raw suites | Every Host would reimplement suite versions, handles, `AEGP_MemHandle`, time units, error codes and the FFI boundary, which are the same for every Host. |
| A project/comp/layer model inside aexlo | It is the After Effects application model and would make aexlo a clone. Applications such as Premiere host effects without comps. |
| A `Scene` trait or an in-memory scene implementation | An intermediate concept between SDK calls and the Host; the Host can answer each call directly. Moving the model into another crate would not stop it being a clone. |
| Answering every parameter value through the Host only | Storing values, keyframes and their After Effects evaluation is part of the effect contract and the same for every Host. The Host only overrides values it evaluates itself. |
| A batch `values()` next to `value()` | Proposed for speed, which neither aexlo nor the Host can measure without a known Host and plugin. Parameter state now lives in aexlo, so the question disappears. |
| A process-wide Host (`Host::install`) | Two independent users of aexlo in one process collide, and tests cannot each use their own Host. |
| Deferred setup instead of a builder | The ordering constraint becomes runtime errors: which calls trigger setup must be remembered, setup errors surface from unrelated calls, and plugin side effects (licence dialogs) happen mid-render. |
| A `Runtime` object | Shared state (AEGP registrations, persistent data) belongs to the process; an object would not express its ownership. |
