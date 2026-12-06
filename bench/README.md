# aexlo-bench

English | [日本語](README.ja.md)

A benchmark platform for driving real After Effects plugins through
[`aexlo`](../crates/aexlo) and measuring them. It is deliberately plugin-agnostic:
point it at any `.plugin`/`.aex` artifact and it will benchmark it — no code
changes required.

## Bench targets

| Target          | What it measures                                                        |
| --------------- | ----------------------------------------------------------------------- |
| `render_matrix` | Render throughput (pixels/sec) across a **plugin × mode × resolution × parameter** matrix. |
| `load`          | Plugin **load / initialization** cost: `load` = open binary + resolve entry point + `GLOBAL_SETUP` + `PARAMS_SETUP`. |
| `summary`       | Cross-plugin **leaderboard** at one resolution, sorted by throughput, with **CSV/JSON export** and GPU-vs-CPU speedups. |

## Running

```sh
# Default: curated set (FillColor, SDK_Noise, DeepGlow2, BitonicPixelSorter;
# skips any not present locally — only SDK_Noise is bundled in this repo) across all resolutions
cargo bench -p aexlo-bench

# A single target
cargo bench -p aexlo-bench --bench render_matrix
cargo bench -p aexlo-bench --bench load
cargo bench -p aexlo-bench --bench summary
```

## Environment knobs

Everything is driven by environment variables — no need to touch the bench code.

| Variable                  | Meaning                                                                 | Example                              |
| ------------------------- | ----------------------------------------------------------------------- | ------------------------------------ |
| `AEXLO_BENCH_PLUGINS`     | Comma list of fixture names **or** absolute artifact paths. `all` = every plugin found in `fixtures/plugins/<platform>/`. | `all` · `SDK_Noise,DeepGlow2` · `/abs/MyFx.plugin` |
| `AEXLO_BENCH_RESOLUTIONS` | Comma list of resolution names to restrict the sweep.                   | `1080p,4k`                           |
| `AEXLO_BENCH_PARAMS`      | Parameter sweep: `Name=v1,v2;Other=v3,v4`. Each combination is benchmarked. Names match declared param names (case-insensitive), values are numbers. | `Radius=100,500,1000` |
| `AEXLO_BENCH_INPUT`       | **Absolute** path to an image fed as the input frame (resized to each resolution). Defaults to a synthetic gradient. | `/abs/footage.png` |
| `AEXLO_BENCH_SAMPLES`     | `summary` only: render iterations timed per plugin (default 30).        | `50`                                 |
| `AEXLO_BENCH_OUT`         | `summary` only: output path prefix; writes `<prefix>.csv` and `.json` (default `target/aexlo-bench/summary`). | `/tmp/run1` |
| `AEXLO_DISABLE_GPU`       | Force the CPU render path even on GPU-capable effects (from `aexlo`).   | `1`                                  |

```sh
# External plugin at 1080p + 4K
AEXLO_BENCH_PLUGINS=/path/to/MyEffect.plugin \
AEXLO_BENCH_RESOLUTIONS=1080p,4k \
  cargo bench -p aexlo-bench --bench render_matrix

# Parameter sweep: see how render cost scales with a param
AEXLO_BENCH_PLUGINS=DeepGlow2 AEXLO_BENCH_PARAMS="Radius=100,500,1000" \
  cargo bench -p aexlo-bench --bench render_matrix

# Leaderboard of every fixture, exported to CSV/JSON
AEXLO_BENCH_PLUGINS=all AEXLO_BENCH_OUT=/tmp/aexlo cargo bench -p aexlo-bench --bench summary
```

Resolutions: `512` (512×512), `720p`, `1080p`, `4k`. See
[`ALL_RESOLUTIONS`](src/lib.rs).

## What gets reported

- **Capabilities** (`smart_render`, `gpu`, `param_count`) and the full
  **parameter settings** are dumped once per plugin, so every number is tied to a
  known, reproducible configuration. Plugins run with their default values unless
  `AEXLO_BENCH_PARAMS` overrides them.
- **CPU vs GPU:** GPU-capable effects are benchmarked on both the `cpu` and `gpu`
  paths so they can be compared directly; `summary` prints the GPU speedup.
- **Throughput** is pixels/sec, so effects compare regardless of frame size.

## Notes / limitations

- **8-bit only in `aexlo-bench`.** Although `aexlo`'s public API
  (`set_input_layer::<D: PixelDepth>`) and `aexlo bench` (with `aexlo.toml`
  presets) support 8, 16, and 32 bpc, `aexlo-bench` currently supplies 8-bit
  pixels only and sweeps *resolution* rather than *bit depth*.
- **GPU path is not exercised by the bundled `SDK_Noise` fixture** — it does not
  declare `PF_OutFlag2_SUPPORTS_GPU_RENDER_F32`, so the `gpu` mode activates
  only for plugins that do.
- **`AEXLO_BENCH_INPUT` should be absolute.** Bench binaries run with their cwd
  set to the `bench/` crate dir, so relative paths resolve there (a load failure
  warns and falls back to synthetic input).
- **A crashing plugin can abort the whole run.** `cargo bench` and
  `aexlo bench <plugin>` drive plugins in-process, so a plugin that triggers a
  non-unwinding crash takes that process with it — recoverable render/load
  *errors* are skipped with a warning, but hard crashes are not. Narrow
  `AEXLO_BENCH_PLUGINS` to avoid a known-bad one, or time the plugin through an
  `aexlo.toml` preset: preset variants run in `aexlo worker` subprocesses by
  default (`--isolate preset`), and `--isolate none` opts back into the
  in-process path. A bare name still picks the plugin when it also exists as an
  artifact, so name the preset route explicitly with a flag only presets take:
  `--manifest <path>`, `--depth`, `--render`, `--isolate` or `--jobs`.

## Shared timing loop

Every measurement here goes through `aexlo_harness::bench::measure`, the same
loop `aexlo bench` runs over a manifest's presets (see `docs/toolkit.md` §10):
the `AEXLO_BENCH_*` variables describe what amounts to an implicit preset, and
the warmup/sample protocol is identical. For baselines and regression checks,
describe the configuration as a preset and use `aexlo bench --save-baseline`
/ `--baseline`.
