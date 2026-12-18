# Crash protection strategy

English | [日本語](crash.ja.md)

**Status: design.**
This document defines which failures `aexlo` takes responsibility for as an
in-process After Effects plugin host runtime, and how it behaves at each
boundary. It covers both Rust embedding (the `aexlo` crate) and C ABI embedding
(the future `aexlo-capi` crate).

- [1. Boundary of responsibilities](#1-boundary-of-responsibilities)
- [2. Failure patterns](#2-failure-patterns)
- [3. Propagating panics across callbacks (`resume_unwind`)](#3-propagating-panics-across-callbacks-resume_unwind)
- [4. Instance state after a failure (poisoning)](#4-instance-state-after-a-failure-poisoning)
- [5. Contracts per embedding path](#5-contracts-per-embedding-path)
- [6. Guidelines for worker-process isolation](#6-guidelines-for-worker-process-isolation)
- [7. Rejected alternatives](#7-rejected-alternatives)

## 1. Boundary of responsibilities

`aexlo` stays a pure-Rust, in-process runtime for the PF effect contract. Its
crash-protection responsibilities split cleanly into two sides.

### What `aexlo` owns

- **FFI boundary soundness.**
  A Rust panic must never unwind across an `extern "C"` boundary into a plugin
  or a C caller.
- **Unwind safety.**
  If `aexlo` or a `Host` implementation panics partway through an operation,
  unwinding and `Drop` must never cause undefined behavior, double frees, or a
  double panic that aborts the process.
- **Defensive validation.**
  Reject malformed inputs from plugins (null pointers, out-of-range indices,
  unknown handles) and keep loaded plugin binaries mapped for the lifetime of
  the process so host-side oversights do not trigger avoidable crashes.

### What `aexlo` does not own

- **Surviving a misbehaving plugin in-process.**
  A plugin is native code running in the same address space. Segfaults, memory
  corruption, uncaught C++ exceptions, infinite loops (hangs), and runaway
  background threads cannot be safely isolated inside the same process.
- **Process-wide settings.**
  `aexlo` does not install process-wide signal handlers or call Windows APIs
  such as `SetErrorMode`, which belong to the enclosing process and would
  conflict with the embedding application.
- **Process isolation and Wine orchestration.**
  Isolating crashes or hangs, and hosting Windows plugins under Wine on Linux,
  is the responsibility of a worker process owned by the embedding application
  (or CLI tooling). Keeping `aexlo` pure Rust also makes cross-building a
  Windows worker for Wine straightforward.

## 2. Failure patterns

Three parties participate in every call—the plugin, `aexlo`, and the embedding
application (`Host`, `Observer`, `RenderMonitor`)—giving five failure patterns:

| Pattern | Source and failure | In-process handling | Protection |
| --- | --- | --- | --- |
| **1. Plugin segfault, etc.** | SIGSEGV / SIGBUS / ACCESS_VIOLATION, heap/stack corruption, hang | Not caught (process exits) | Worker-process isolation |
| **2. Uncaught plugin exception** | C++ `throw` / Objective-C `@throw` escaping `EffectMain` | Not caught (aborts at `extern "C"` boundary) | Worker-process isolation |
| **3. `aexlo` callback bug** | Rust panic inside an `aexlo` callback invoked by the plugin | `catch_unwind` at callback entry → stash → `resume_unwind` after command returns | FFI guard + poisoning |
| **4. Embedder callback bug** | Rust panic or C++ exception inside `Host` / `Observer` / `RenderMonitor` | Rust panics follow pattern 3 (`resume_unwind`); C++ exceptions across C ABI violate contract | Unified with pattern 3 for Rust; `noexcept` contract for C ABI |
| **5. `aexlo` runtime bug** | Rust panic in `aexlo` outside a plugin call | Normal Rust panic for Rust callers; `catch_unwind` at every C ABI entry point | Unwind safety + C ABI guard + poisoning |

## 3. Propagating panics across callbacks (`resume_unwind`)

While a plugin command runs, the call stack forms a sandwich across C ABI
boundaries:

```text
Caller (Rust app / aexlo-capi)
  └─ aexlo: call_command_at()
       └─ [FFI boundary] ──→ Plugin: EffectMain()
                                └─ [FFI boundary] ──→ aexlo callback (→ Host / Observer / etc.)
```

Unwinding a Rust panic directly across the plugin's C frames is undefined
behavior (or aborts immediately). Instead, `aexlo` carries the panic safely back
to the Rust side in three steps:

1. **Register the active command context.**
   At the start of `call_command_at`, `CommandContext` holds a panic stash slot
   (such as `Mutex<Option<Box<dyn Any + Send>>>`), and an RAII guard registers
   it in a thread-local slot for the calling thread (always restoring the
   previous value on normal return or unwind).
2. **One shared `catch_unwind` guard for every callback.**
   Every `extern "C"` callback entry point goes through one unified guard:
   - Callbacks that receive `effect_ref` stash the panic payload directly into
     their `CommandContext` (safe even when called from a worker thread the
     plugin spawned itself).
   - Callbacks without `effect_ref` (`PF_ANSICallbacks`, `SPBasicSuite`,
     `AEGP_*` suites, etc.) stash the payload into the thread-local
     `CommandContext`. If invoked outside any command or from an unrelated
     thread without `effect_ref`, the guard falls back to returning an error
     code.
   - Only the first panic is kept; subsequent panics during the same command do
     not overwrite it.
   - The callback immediately returns the error value defined by its C contract
     (`PF_Err_INTERNAL_STRUCT_DAMAGED` for `PF_Err`, `-1` for `sprintf`, etc.)
     so the plugin exits its C frames cleanly.
3. **Resume unwinding once back in Rust.**
   Immediately after `EffectMain` returns to `call_command_at`, if a panic was
   stashed:
   - Mark the instance as poisoned (see [4. Instance state after a failure](#4-instance-state-after-a-failure-poisoning)).
   - If `!std::thread::panicking()`, call `std::panic::resume_unwind(payload)`
     to resume the original panic without firing the panic hook a second time.
   - If the thread is already unwinding (for example during `Drop`), do not call
     `resume_unwind`—avoiding a double-panic abort—and return an error instead.

This gives consistent behavior across the whole API:

- Panics in `Host` or `aexlo` behave identically whether triggered through
  `PF_InteractCallbacks` or through `AEGP_*` suites that lack `effect_ref`.
- A plugin that ignores `PF_Err_INTERNAL_STRUCT_DAMAGED` and returns
  `PF_Err_NONE` cannot swallow the panic.
- Rust callers observe a standard Rust panic (preserving original location and
  message from the panic hook).
- `aexlo-capi` catches the resumed unwind at its outer `extern "C"` guard and
  turns it into `AEXLO_ERR_PANIC` plus the original panic message.

## 4. Instance state after a failure (poisoning)

After a callback panics mid-command, the plugin's `global_data` /
`sequence_data` and `aexlo`'s checkout or parameter-write state may be left
inconsistent.

- `PluginInstance` (via `InstanceCore`) carries a **poisoned** flag.
- As soon as a stashed callback panic is observed—before calling
  `resume_unwind`—the instance is marked poisoned.
- A poisoned instance behaves as follows:
  - Every subsequent command call is rejected with
    `PluginRuntimeError::Poisoned` (provisional name).
  - `Drop` skips plugin teardown commands (`PF_Cmd_GLOBAL_SETDOWN`,
    `PF_Cmd_SEQUENCE_SETDOWN`, etc.) so dropping during unwind does not re-enter
    a half-broken plugin and trigger a segfault or double panic.
  - All Rust-owned memory and tracking tables held by `aexlo` itself are still
    freed normally.

## 5. Contracts per embedding path

### Rust embedding (the `aexlo` crate)

- **Panic propagation.**
  Rust panics in `aexlo`'s runtime, `aexlo`'s callbacks, or the caller's
  `Host` / `Observer` / `RenderMonitor` propagate as normal Rust panics and can
  be handled with standard Rust mechanisms (thread boundaries, `catch_unwind`,
  panic hooks).
- **Unwind safety.**
  All public types, including `PluginInstance` and `PreparedRender<'_>`, keep
  their invariants so `Drop` completes safely if an operation panics partway
  through.
- **`panic = "abort"` caveat.**
  If the final binary is compiled with `panic = "abort"`, `catch_unwind` cannot
  intercept panics and a panic inside a callback terminates the process.
  Callback guarding and C ABI panic conversion require `panic = "unwind"`.

### C ABI embedding (future `aexlo-capi`)

- **Guard every exported function.**
  Every `extern "C"` entry point—including `destroy` / `free` functions—must run
  inside `catch_unwind`. A Rust panic never crosses into C; it is converted into
  a dedicated status code (e.g., `AEXLO_ERR_PANIC`) with details recorded in a
  thread-local last-error string.
- **Handles after a panic.**
  Once a panic is caught on an instance handle through the C API, the handle is
  treated as poisoned: further operations fail cleanly and only destruction
  (`destroy` / `free`) is allowed.
- **C callback contract.**
  Function pointers supplied by the embedder (such as `Host` callbacks) must not
  throw C++ or structured exceptions (`noexcept` in C++). Throwing across the C
  callback boundary is undefined behavior (abort).
- **Build configuration.**
  `aexlo-capi` (`cdylib` / `staticlib`) assumes `panic = "unwind"`.

## 6. Guidelines for worker-process isolation

Applications that must survive plugin segfaults, uncaught C++ exceptions, hangs,
or memory growth from un-unloadable binaries—or Linux applications driving
Windows plugins through Wine—should run `aexlo` (or `aexlo-capi`) inside a
dedicated worker process.

- **Worker `main` responsibilities:**
  - On Windows and under Wine, suppress crash dialogs (WER / `winedbg`, e.g.,
    via `SetErrorMode`) so a crashing plugin terminates the worker promptly
    instead of hanging on a modal dialog.
  - Detect worker exit and command timeouts from the parent process and restart
    the worker as needed.
  - Choose isolation granularity (one worker per plugin vs. a shared resident
    worker) according to the application's trade-off between startup cost and
    blast radius.
- **Diagnostic hooks `aexlo` provides:**
  - `Observer` records the last command and suite call before a crash so the
    host can attribute worker deaths.
  - `aexlo-capi` reports `AEXLO_ERR_PANIC` distinctly, letting the application
    separate `aexlo` / `Host` panics from plugin-induced worker crashes.

## 7. Rejected alternatives

| Alternative | Why it was rejected |
| --- | --- |
| Catch plugin segfaults with POSIX signal handlers (`sigsetjmp` / `siglongjmp`) or Windows SEH and continue running | Resuming after memory corruption, held locks, or skipped destructors is unsafe. Installing process-wide signal handlers from a library also collides with the embedding application's crash reporter and other libraries |
| Catch uncaught plugin C++ exceptions in-process via a thin C++ shim (`seh_call.cpp` / `try-catch`) | The AE SDK contract already requires plugins not to let exceptions leave `EffectMain`. Even if caught, plugin state cannot be trusted afterwards, and adding `cc` plus platform C++ runtime dependencies complicates cross-builds (including Windows workers for Wine). All plugin-side fatal faults are handled uniformly by worker-process isolation |
| Build process isolation and Wine IPC into `aexlo` core (or require a generic bridge) | Tunneling the full `Host` trait (arbitrary-time `frame()`, `param_value()`, AEGP queries) through a generic IPC layer duplicates the application's own caches and models. Letting applications (or an optional separate crate) own the worker keeps `aexlo` small |
| Swallow callback panics by only returning `PF_Err_INTERNAL_STRUCT_DAMAGED` | Silently drops `Host` and `aexlo` bugs and lets plugins that ignore the error code hide them completely. Stashing and calling `resume_unwind` after the command surfaces them consistently in both Rust and C ABI embedding |
| Only `resume_unwind` for callbacks with `effect_ref`, returning only an error code for callbacks without it | Many callbacks that invoke `Host` (such as `AEGP_*` suites) do not take `effect_ref`, which would make `Host` panics propagate on some paths and vanish on others. A small RAII thread-local guard in `call_command_at` keeps the contract uniform |
| Keep reusing a `PluginInstance` or still run `Drop` setdown after a callback panic | Re-entering a plugin left in a half-updated state invites secondary segfaults and double-panic aborts. Poisoning the instance and skipping setdown on drop is safer |
