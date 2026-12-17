# Host API — アプリケーションがホストを再実装できるようにする

[English](host-api.md) | 日本語

**ステータス：設計。**
ここに書いたものはまだ実装されていません。
この文書では、プロジェクト、コンポジション、レイヤー、任意時刻のフレーム、GPU デバイス、UI など、アプリケーションごとに異なる After Effects の部分を組み込み先アプリケーション自身が答えられるようにする目標 API を示します。
aexlo は引き続き、エフェクト契約のランタイムを担います。
現在の API との互換性は考慮せずに設計しています。

プラグインから見れば、aexlo がホストです。
この文書では、組み込み先アプリケーションが実装するトレイトを **Host**、そのトレイトとプラグインの間に立つ crate を **aexlo** と呼びます。

- [1. 前提](#1-前提)
- [2. 原則](#2-原則)
- [3. 何を誰が持つか](#3-何を誰が持つか)
- [4. API](#4-api)
- [5. Host のメソッドに共通する約束](#5-host-のメソッドに共通する約束)
- [6. ポインタの寿命](#6-ポインタの寿命)
- [7. 利用例：Motolii](#7-利用例motolii)
- [8. 採らなかった案](#8-採らなかった案)

## 1. 前提

After Effects のエフェクトプラグインが公開する入口は、`EffectMain(cmd, in_data, out_data, params, output, extra)` の1つだけです。
ホストは、決まったライフサイクルの順序（`GLOBAL_SETUP`、`PARAMS_SETUP`、`SEQUENCE_SETUP`、レンダリング、setdown）でコマンドを送ってプラグインを駆動します。
コマンドの実行中にプラグインがホストへアクセスする経路は、次の3つしかありません。

- `in_data->utils`（従来のコールバック表 `PF_UtilCallbacks`）
- `in_data->pica_basicP->AcquireSuite(name, version)`（SDK スイート）
- `params[]`、`out_data`、`extra` を通じて渡される値

ホスト API の設計は、この仕組みから生じる5つの制約に従う必要があります。

1. **固定された C ABI。**
   構造体のレイアウトと関数シグネチャは After Effects SDK のヘッダで固定されています。
2. **ホストが所有するポインタ。**
   プラグインはホストから受け取ったポインタを保持するため、SDK が解放を許す時点まで誰かがメモリを持ち続ける必要があります。
3. **同期的かつ再入するプラグインからのコールバック。**
   aexlo がプラグインのコマンドを実行している最中に、プラグインはホストを同期的に呼び返します。
4. **FFI 境界を越える巻き戻しの禁止。**
   Rust の panic も構造化例外も FFI 境界を越えられません。
5. **スレッドとプロセスの境界。**
   プラグインインスタンス（`PluginInstance`）は `!Send` であり、Linux では Windows 向けプラグインが Wine 下の別プロセスで動きます。

こうした制約があるため、この設計で差し替える単位は SDK スイートではなく**意味**です。
組み込み先アプリケーションが実装するのは生の C 関数表ではなく、ホストの意味論で表した Rust トレイトです。

## 2. 原則

1. **aexlo はエフェクトの契約（PF API）のランタイムに徹する。**
   After Effects SDK には、PF API（エフェクトの契約）と AEGP（プロジェクト、コンポジション、レイヤーからなるアプリケーションモデル）の2つの側面があります。
   このアプリケーションモデルは Host の領域です。
   aexlo はそれを持たず、After Effects のクローンにはなりません。
2. **SDK の呼び出しには、薄いアダプタを通して Host が直接答える。**
   aexlo は SDK からの呼び出しごとに C の引数をデコードし、Host のメソッドを1つ呼び、答えを C にエンコードして返します。
   シーン（scene）のような中間の概念は置きません。
   C ABI が影響するのはこのデコードとエンコードの層だけで、Host が何を答えるかには影響しません。
3. **公開 API の形は意味で決める。**
   aexlo の内部構造には引きずられず、根拠のない高速化を前提とした形にもしません。
   Host もプラグインも事前には分からないため、最適化のための API 形状を計測で正当化できないからです。
4. **契約は After Effects の意味論で話す。**
   キーフレーム、補間、時間の変換、親子関係といった概念を共通語とし、各 Host が自身のモデルをそれに翻訳します。

## 3. 何を誰が持つか

### aexlo

- **ABI：** スイートとそのバージョン、Rust の値と C 構造体の相互変換、ハンドルとメモリの寿命、FFI 境界。
- **プラグインインスタンス：** 読み込んだプラグインライブラリと、プラグイン自身の状態（`global_data`、`sequence_data`、UI コンテキスト）。
- **パラメータの状態：** 値とトラック、After Effects のキーフレームの意味論による評価、SDK の全経路（`params[]`、`PF_CHECKOUT_PARAM`、AEGP ストリーム、Keyframe Suite、Param Utils Suite）への供給、型チェック、プラグインが読み取った時刻の記録。
- **プラグインの書き込み：** コマンドの実行中はプラグイン自身の書き込み結果をプラグインに見せ続け、コマンド終了時に1つの変更セットとして Host へ確定する処理。
- **実行制御と観測：** コマンドの順序、SDK 組み込みの計算（iterate、transform、sampling）、観測（`Observer`）、および `inspect` 向けの最小限の検査（`debug_state`、`read_allocation`）。strict モードの検査は `aexlo` 本体から外し、`Observer` と `render_into` の上に別クレートで実装します。

### Host

| 担当領域 | 答える内容 |
| --- | --- |
| AEGP の問い合わせ | レイヤー、コンポジション、ストリーム、マスク、テキスト。ID は Host が選ぶ不透明な値とし、時間の変換や変換行列も Host が答える |
| パラメータ値 | 任意。エクスプレッションや外部入力など、Host 自身の評価器から決まるある時刻のパラメータ値 |
| フレーム | ある時刻におけるレイヤーのピクセル |
| GPU | プラグインがレンダリングに使うデバイス |
| UI とプラットフォーム | 色、フォント、言語、進捗ダイアログ、Info パネル、ツール、ウィンドウ |
| 変更 | プラグインが加えた変更内容。コマンドごとに1回渡される（undo の単位） |

インスタンスのパラメータ状態は、組み込み先アプリケーションが `set_param` と `set_param_track` で設定します。
Host のメソッドを複数のトレイトに分けるかどうかは整理の仕方の問題であって、構造の問題ではありません。
1つのトレイトにまとめることで API を小さく保てます。

## 4. API

### Host

組み込み先アプリケーションは、`Host` を実装して aexlo からのコールバックに答えます。
すべてのメソッドにデフォルト実装があるため、アプリケーションは自分が対応する部分だけを実装すれば足ります。

```rust
pub enum HostError { Unsupported, Failed(String) }
pub type HostResult<T> = Result<T, HostError>;

// 不透明な ID。意味は Host が決める
pub struct EffectId(u64);
pub struct LayerId(u64);
pub struct CompId(u64);
pub struct StreamId(u64);

pub trait Host: Send + Sync {
    // AEGP の問い合わせ。エフェクト自身のレイヤーには最小のデフォルト回答があり、
    // それ以外のデフォルトはすべて Unsupported
    fn effect_layer(&self, e: EffectId) -> HostResult<LayerId> { /* 最小の答え */ }
    fn layer_name(&self, l: LayerId) -> HostResult<String> { Err(HostError::Unsupported) }
    // … コンポジション、ストリーム、マスク、テキスト

    // Host 自身の評価器から来るパラメータ値。
    // Unsupported の場合、aexlo は set_param / set_param_track で設定された状態から答える
    fn param_value(&self, e: EffectId, index: usize, time: TimePoint) -> HostResult<ParamValue> { Err(HostError::Unsupported) }

    // ピクセル
    fn frame(&self, req: &FrameRequest) -> HostResult<Image> { Err(HostError::Unsupported) }
    // Unsupported の場合、aexlo が frame() の結果をアップロードする
    fn frame_gpu(&self, req: &FrameRequest) -> HostResult<GpuImage> { Err(HostError::Unsupported) }

    // Unsupported の場合、aexlo が自前で GPU デバイスを作る
    fn gpu_device(&self) -> HostResult<GpuDevice> { Err(HostError::Unsupported) }

    // UI とプラットフォーム
    // …

    // 変更の通知。コマンドごとに1回呼ばれる
    fn params_changed(&self, e: EffectId, c: &ParamChanges) {}
    fn apply_aegp(&self, c: &AegpChanges) -> HostResult<()> { Err(HostError::Unsupported) }
}
```

### 読み込み

`PluginInstance` はロード済みの1つのプラグインを表します。
セットアップ開始前に決めるべき設定は `LoadOptions` にまとめ、`PluginInstance::load` / `PluginInstance::load_with` がセットアップを完了したインスタンスを返します。

```rust
// デフォルトの Host・LoadOptions::default() で最小構成の読み込み
let mut fx: PluginInstance = PluginInstance::load(path)?;

// オプションを指定して読み込む：setup 開始前にすべてを決める
let mut fx: PluginInstance = PluginInstance::load_with(
    path,
    LoadOptions {
        host: Some(host.clone()),     // 省略可：None のときはデフォルトの Host を使う
        id: Some(EffectId(..)),       // 省略可：None のときは aexlo が採番する
        observer: Some((obs, level)), // 省略可：setup コマンドから観測する
        parallel_iterate: true,       // 省略可：iterate コールバックの並列実行
        ..Default::default()
    },
)?; // ここで GLOBAL_SETUP、PARAMS_SETUP、SEQUENCE_SETUP を実行する
```

- プラグインは `SEQUENCE_SETUP` の時点で AEGP に問い合わせることがあるため、`EffectId` と `Host` はセットアップ開始前に `LoadOptions` で決まっている必要があります。
- Host は `Arc<dyn Host>` として渡します。
  複数のインスタンスで共有でき、プラグインが呼び返す可能性がある間は各インスタンスが Host を生かし続けます。
- プロセス全体のグローバルな Host は置きません。
  一度しか設定できないグローバルがあると、同一プロセス内の独立した2つの crate が両方とも aexlo を使うことができず、テストもそれぞれ独自の Host を使えなくなります。
  1つのアプリケーションが複数のドキュメントを扱う場合は、`EffectId` で区別します。
- `EffectId` は Host の世界（AEGP のレイヤーやコンポジションの中）におけるエフェクトの識別子です。
  ロード中の自インスタンス以外のエフェクトを参照する AEGP 問い合わせにも使うため、名前は `InstanceId` ではなく `EffectId` とします。
  AEGP の問い合わせに答えない Host では省略できます。
- 終了処理（`GPU_DEVICE_SETDOWN`、`SEQUENCE_SETDOWN`、arbitrary data 破棄、`GLOBAL_SETDOWN`）は `Drop` が担います。
  Host を自前で実装せずに1枚の画像だけ処理したい簡易用途には、`PluginInstance` に状態を持たせず、組み込みの薄い `Host` 実装（`StaticHost` 等）を別型として提供します。
- ロードしたプラグインのバイナリは `Drop` でアンロードせず、プロセスの寿命までマップしたまま保持します。
  After Effects 本家も実行中にプラグインをアンロードせず、バックグラウンドスレッド（Rust の `rayon` プールなど）や静的状態が `GLOBAL_SETDOWN` 以降も残るプラグインはバイナリのアンマップでクラッシュするためです。

### メタデータと能力

`GLOBAL_SETUP` と `PARAMS_SETUP` で確定する静的な情報と対応機能は `PluginInfo` に集約し、コマンド実行を伴う `about` や動的に変わり得る項目だけを個別メソッドとします。

```rust
fx.id() -> EffectId;
fx.info() -> &PluginInfo;              // version, out_flags, out_flags2, supported_depths,
                                       // supported_pixel_formats, supports_smart_render(),
                                       // supports_gpu(), has_options_button(), has_custom_ui()
fx.options_button_name() -> Option<&str>;
fx.about(&mut self) -> Result<String>; // PF_Cmd_ABOUT を実行
```

### パラメータと UI コマンド

読み込み後、呼び出し側はプラグインが宣言したパラメータ定義を読み取り、固定値やキーフレーム付きのトラックを aexlo のパラメータ状態へ設定します。

```rust
// 定義（PF_UpdateParamUI 等の動的変更も反映した最新状態）
fx.param_defs() -> &[ParamDef];
fx.param_def(index: usize) -> Option<&ParamDef>;
fx.param_indices(name: &str) -> Vec<usize>;

// 状態（レイヤーパラメータの参照先は ParamValue::Layer(Option<LayerId>)）
fx.set_param(index: usize, value: ParamValue) -> Result<()>;
fx.set_param_track(index: usize, track: Track<ParamValue>) -> Result<()>;
fx.param_at(index: usize, time: TimePoint) -> Option<ParamValue>;
fx.param_track(index: usize) -> Option<&Track<ParamValue>>;

// UI コマンド（時刻はインスタンス状態に持たず引数で渡す）
fx.user_changed_param(index: usize, time: Time) -> Result<()>;
fx.update_params_ui(time: Time) -> Result<()>;
fx.open_options_dialog(time: Time) -> Result<String>; // PF_Cmd_DO_DIALOG

fx.draw_custom_ui(index: usize, time: Time, size: (u32, u32)) -> Result<CustomUiDraw>;
fx.send_custom_ui_event(index: usize, time: Time, event: &CustomUiEvent) -> Result<CustomUiResponse>;
```

- `ParamDef` は型ごとの属性（スライダーの範囲、ポップアップの選択肢、ボタンのラベル、カスタム UI のサイズなど）を内包するため、index ごとの個別 getter を `PluginInstance` に並べません。
- 時刻をインスタンス状態から外したため、キーフレーム付きパラメータの値読み取りは `param_at(index, time)` に統一し、`user_changed_param` などのコマンドも `time: Time` を受け取ります。

### レンダリング

```rust
pub struct RenderRequest {
    pub time: Time,
    pub downsample: (Downsample, Downsample),
    pub region: Option<Rect>,
    pub depth: PixelDepthKind,
    pub path: RenderPath,              // デフォルトは Auto（ツール用に Legacy / Smart / Gpu も指定可）
}

pub trait RenderMonitor: Send + Sync {
    fn is_cancelled(&self) -> bool { false }
    fn progress(&self, _current: i32, _total: i32) {}
}
// AtomicBool には標準で RenderMonitor を実装する

// 1段階：出力 Image を aexlo が確保する
let img: Image = fx.render(&req, monitor)?; // monitor: Option<&dyn RenderMonitor>

// 2段階：出力仕様を確定してから、呼び出し側のバッファへ直接描かせる
let prep: PreparedRender<'_> = fx.prepare(&req, monitor)?;
let spec: &OutputSpec = prep.spec();

// CPU のみ使う呼び出し側（GPU で実行された場合も自動 readback）
prep.render_into(&mut img.as_mut())?;

// GPU バッファを直接扱う呼び出し側
match fx.prepare(&req, monitor)? {
    PreparedRender::Gpu(gpu) => gpu.render_into(&mut gpu_img.as_mut())?,
    PreparedRender::Cpu(cpu) => cpu.render_into(&mut cpu_img.as_mut())?,
}
```

- 時刻はインスタンスの状態ではなく `RenderRequest` の引数として渡します。
  After Effects の `in_data` と同じ扱いです。
- 協調的キャンセル（`PF_ABORT`）と進捗通知（`PF_PROGRESS`）は Host ではなく1回のレンダリングに属するため、`Option<&dyn RenderMonitor>` として渡します。
  キャンセル判定は `is_cancelled()` に一本化し、`PF_PROGRESS` の直後にも aexlo がこれを確認して `PF_Interrupt_CANCEL` を返します。
  `AtomicBool` に `RenderMonitor` を実装しておくことで、キャンセルだけが欲しい呼び出し側はトレイト実装なしで `Some(&cancel)` を渡せます。
- 出力の矩形（`result_rect`）はプリレンダリングの後でないと確定しません（例えばグローは入力の外へ広がります）。
  2段階レンダリングには `PreparedRender<'_>`（`&mut PluginInstance` を排他借用する RAII ガード）を使います。
  - `prepare` と `render_into` の間に他の操作が割り込むことや、2回レンダリングすることをコンパイル時に防ぎます。
  - 途中で破棄された場合も `Drop` で `pre_render_data` を確実に解放します。
  - `PreparedRender::Gpu(GpuRender<'_>)` / `PreparedRender::Cpu(CpuRender<'_>)` に分けることで、CPU 用に準備したのに GPU バッファを渡す不整合を型レベルで防ぎつつ、CPU しか扱わない利用者は `PreparedRender::render_into(&mut ImageMut)` で `match` なしに書けます。
  - `fx.render(&req, monitor)` は `prepare` とバッファ確保、`render_into` をまとめたショートカットです。

### 画像

```rust
pub struct Image;              // 所有
pub struct ImageRef<'a>;       // 共有借用、rowbytes あり
pub struct ImageMut<'a>;       // 可変借用、rowbytes あり
pub struct GpuImage;           // Host または aexlo の GPU デバイス上
pub struct GpuImageMut<'a>;
// RGBA への変換は ImageRef::write_rgba8 や pixel::convert で明示的に行う
```

- 画像はすべて After Effects のピクセルレイアウトを使います。
  チャンネル順は ARGB で、値域も After Effects に合わせます（8 bpc は `0..=255`、16 bpc は `0..=32768`、32 bpc は float）。
  型によってこれを強制しているため、`render_into` が呼び出し側の知らないうちに形式変換することはありません。
  RGBA が必要な場合は明示的に変換を呼びます。
- CPU の `render_into` は、呼び出し側の `ImageMut` バッファを事前クリアもコピーもせず、そのままプラグインへ渡します。
  aexlo が画像バッファをコピーするのは GPU 経路でのアップロード／リードバック時だけです。
- これらの型を `Layer` とは呼びません。
  AEGP のレイヤーと名前が重なるためです。
  また GPU 側の型は `Host` トレイトとの語彙衝突を避けるため `DeviceImage` ではなく `GpuImage` とします。

### GPU

After Effects ではホストが GPU デバイスを選び、プラグインは GPU Device Suite を通じてそれを使うため、デバイスの所有権は Host にあります。
異なるコンテキスト間では GPU バッファを共有できないので、`frame_gpu` と `PreparedRender::Gpu` が意味を持つのは Host が `gpu_device` も提供する場合に限られます。
どちらも提供しない Host では現在と同じ動作になり、aexlo が自前のデバイスで実行して CPU バッファへ読み戻します。

### 観測と検査

```rust
fx.set_observer(observer: Option<Arc<dyn Observer>>, level: ObserveLevel);
fx.set_parallel_iterate(parallel: bool);
fx.parallel_iterate() -> bool;
fx.debug_state() -> DebugState;
fx.read_allocation(address: usize, offset: usize, len: usize) -> Option<Vec<u8>>;
```

- `aexlo` 本体は strict モード（`Strict` / `StrictReport` / `finish`）を持ちません。
  割り当てリークとチェックアウト規約違反の検査は `Observer`（`CheckoutEvent` に `address` を含める）の上で、未書き込みピクセルと出力バッファの範囲外書き込みの検査は `render_into` に渡す `ImageMut` への事前塗りつぶしと余白付きバッファで、別クレートとして実装します。
  プラグインが `PF_NewWorld` で一時確保するスクラッチワールドのガードバンドだけは外出しできないため、`aexlo` では扱わず割り切ります。
- `debug_state()` は `aexlo inspect` 向けに `global_data` / `sequence_data` や直前の `PF_OutData` を覗くための低レベルスナップショットであり、プロジェクト保存用のシリアライズ状態とは明確に区別します。

## 5. Host のメソッドに共通する約束

- **境界を越えるのは所有権のある値だけにする。**
  Host が生ポインタを見ることはありません。
- **すべてのメソッドが `HostResult<T>` を返し、デフォルトを `Unsupported` にする。**
  `HostError::Unsupported` が返ると、aexlo はプラグインには対応する SDK の `PF_Err` を返し、observer には `UnsupportedEvent` を記録します。
  これにより、`aexlo compat` でその Host に足りない機能を測れます。
  `Unsupported` を返さない唯一の例外は、エフェクトの契約そのものから導ける最小の答えです（エフェクトは、入力と同じ大きさのコンポジションを満たす1枚のレイヤーに乗っている）。
- **型付きの ID と拡張可能な enum を使う。**
  ID には型を付け（`EffectId`、`LayerId` など）、SDK の enum は `#[non_exhaustive]` としたうえで `Raw(i32)` の逃げ道を持たせます。
- **呼び出し元のインスタンスへ再入しない。**
  Host のメソッドにはコールバックを起こした `PluginInstance` を渡さないため、コマンドの実行中にそのインスタンスを触ることはできません。
- **`Send + Sync` を満たす。**
  プラグインが自前で起動したスレッドから SDK スイートを呼ぶことがあるためです。
- **C API で表現できる形に保つ。**
  すべてのメソッドは「関数ポインタの構造体 + `user_data`」として表現できる必要があります。
  ジェネリクスや、借用を返す戻り値は使いません。
- **1回のレンダリング中は答えを変えない。**
  レンダリング中に AEGP の回答が変わらないようにするのは Host の責任です。
  パラメータの状態については aexlo が保証します。

## 6. ポインタの寿命

プラグインが保持するポインタはすべて aexlo が所有し、SDK の契約上解放してよい時点までそのメモリを保持します。

| ポインタ | 有効な期間（SDK の契約） | aexlo の扱い |
| --- | --- | --- |
| `in_data`、`params[]`、出力ワールド、`extra` | そのコマンドの実行中 | インスタンスかスタックに置き、コマンド終了時に破棄する |
| チェックアウトしたパラメータとレイヤーのピクセル（`PF_CHECKOUT_PARAM`、`checkout_layer_pixels`） | チェックインまで、またはコマンド終了まで | Host が返した `Image` をそれまで保持する |
| プラグインが確保を要求したメモリ（`PF_NEW_HANDLE`、Handle Suite、`PF_NEW_WORLD`） | プラグインが破棄するまで | 確保を記録し、未知のハンドルは拒否する |
| `global_data`、`sequence_data` | setdown まで | インスタンス上でコマンドをまたいで保持する |
| AEGP で返す文字列（`AEGP_MemHandle`） | `AEGP_FreeMemHandle` まで | 確保して追跡する |
| AEGP ハンドル（`AEGP_LayerH`、`AEGP_StreamRefH` など） | 破棄されるまで（破棄されないものもある） | Host の ID を包み、同じ値は二度と発行しない |

プラグインがホストへ預けるもの（arbitrary data のハンドル、AEGP フックのコールバックとその `refcon`）も aexlo が管理し、ライブラリのアンロード後に呼ばれないようにします。
AEGP ハンドルが指す対象を Host が削除しても、ハンドルのメモリ自体は引き続き aexlo の所有物であり、Host はその ID への次の問い合わせにエラーを返すだけです。
Host がポインタの寿命を考える必要はありません。

## 7. 利用例：Motolii

動画エディタの [Motolii](https://github.com/oshikaidesu/motolii)（Dart と C++、macOS）は、aexlo v0.1.1 を独立したワーカープロセス（`motolii_ae_worker`）に組み込んでいます。
プラグインがクラッシュしたりハングしたりしても、エディタ本体が巻き込まれないようにするためです。
Motolii は aexlo でプラグインを調査し（about 情報、対応機能、パラメータ定義）、フレームをレンダリングします。
フレームごとに downsample、レンダリングサイズ、時刻を設定し、入力レイヤー、パラメータ値、レイヤーパラメータを渡して `render_frame` を呼び、出力を受け取ります。
利用しているのはデフォルトの headless ホストだけで、`AppHost`、プロジェクト、トラック、マスク、テキストはいずれも使っていません。

Motolii の事例からこの設計について分かること：

1. **パラメータ値のフックは最初から必要。**
   Motolii は After Effects のエクスプレッションを含む独自のアニメーションを評価し、フレームごとの値をワーカーへ送っています。
   こうした値は `Track` へ変換できないため、`param_value` がなければ別時刻の `PF_CHECKOUT_PARAM` に現在フレームの値しか返せません。
2. **`frame()` が埋める欠落は実際に起きている。**
   入力画像とレイヤーパラメータがフレームごとに1枚ずつ届く仕組みでは、別時刻のピクセルを求めるプラグインに応えられません。
3. **`RenderRequest` は現在のレンダリング手順と一致する。**
   Motolii ではすでに、各フレームのレンダリング直前に時刻、サイズ、downsample を設定しています。
4. **ARGB の画像型と明示的な変換が自然に合う。**
   Motolii は RGBA との変換をすでに自前で行っています。
5. **時刻の扱いには補助関数が要る。**
   Motolii は NTSC のフレームレート（23.976、29.97、59.94）を手動で判定しています。
6. **pull 型のコールバックには別プロセス構成ならではのコストがある。**
   `frame()` や `param_value` を使うには、ワーカーからエディタへ問い合わせを返せるように Motolii 独自の IPC を拡張する必要があります。

## 8. 採らなかった案

| 案 | 採らなかった理由 |
| --- | --- |
| 生のスイートを差し替える | スイートのバージョン、ハンドル、`AEGP_MemHandle`、時間単位、エラーコード、FFI 境界を Host ごとに再実装することになる。これらはどの Host でも同じ |
| プロジェクト／コンポジション／レイヤーのモデルを aexlo の中に持つ | After Effects のアプリケーションモデルそのものであり、aexlo がクローンになってしまう。Premiere のようにコンポジションを持たずにエフェクトを動かすアプリケーションもある |
| `Scene` トレイト、またはメモリ上の scene 実装 | Host が SDK の呼び出しに直接答えられるのに、間に余計な概念を挟むことになる。モデルを別 crate に移してもクローンである点は変わらない |
| パラメータ値をすべて Host が直接答える | 値やキーフレームの保持と After Effects の意味論に基づく評価はエフェクトの契約の一部であり、どの Host でも同じ。Host が上書きするのは自前で評価する値だけでよい |
| `value()` に並べて一括の `values()` を置く | 速度のための案だったが、Host もプラグインも未定の段階では aexlo にも Host にも計測できない。パラメータの状態を aexlo が持つ設計にしたことで、問い自体が不要になった |
| プロセス全体の Host（`Host::install`） | 同じプロセスで aexlo を使う独立した2つの利用者が衝突し、テストもそれぞれの Host を使えなくなる |
| 事前オプションではなく setup を遅延させる | 順序の制約が実行時エラーになる。どの呼び出しが setup を引き起こすか覚えておく必要があり、setup のエラーが無関係な呼び出しから表面化し、プラグインの副作用（ライセンスダイアログなど）がレンダリングの途中で起こりうる |
| `Runtime` オブジェクト | 共有状態（AEGP の登録、persistent data）はプロセスに属するため、オブジェクトに包んでも所有関係を正しく表せない |
| 独立した `PluginLoader` ビルダー型を置く | 事前設定をプレーンな `LoadOptions` 構造体で表す場合、別型としての `PluginLoader` は状態を持たない単なる名前空間になるか、共通設定（`Host`, `parallel_iterate`）とインスタンス個別設定（`EffectId`）の2分割を強いることになる。`PluginInstance::load` / `load_with` と `Clone` 可能な `LoadOptions` の組み合わせなら、公開型を最小に保ちつつ `..base.clone()` で共通設定を再利用でき、C API へも 1:1 で写像できる |
| インスタンス型を `Effect` または `EffectInstance` にする | `Effect` は組み込み先アプリ自身のドメイン型と衝突しやすく、`inspect` や `bench` のようにレンダリングを主目的としないツール視点ともズレる。`PluginInstance` はロード済みプラグインの生きた実体を表し、JUCE（`AudioPluginInstance`）などプラグインホスト領域の語彙とも一致する |
| ガードなしの2メソッド `prepare(&req)` + `render_into(&req, ...)` | 異なる `RenderRequest` の誤指定、間の状態変更、未描画時の `pre_render_data` 解放漏れが実行時問題になる。`PreparedRender<'_>`（`Cpu` / `Gpu` の enum）ならこれらをコンパイル時と `Drop` で防げる |
| `strict` モードを `aexlo` 本体に持つ | 割り当てリーク、チェックアウト規約、未書き込みピクセル、出力バッファの範囲外書き込みはいずれも `Observer` と非クリアの `render_into` だけで別クレートに外出しできる。残る `PF_NewWorld` のガードバンドだけのためにランタイム本体へ検査機構を抱え込む割に合わない |
| `DeviceImage` / `RenderControl` という命名 | `Device` は CUDA の Host/Device 対比の語彙だが、`aexlo` では `Host` がすでに組み込みアプリを指すため衝突する（`GpuImage` に統一）。`RenderControl` は実際には協調的キャンセルと進捗通知しか行わないため大げさであり、`RenderMonitor` の方が実態に即する |
| `Drop` 時にプラグインのバイナリをアンロードする（または `keep_loaded` オプションを置く） | After Effects は実行中にプラグインをアンロードしないため、実在のプラグインは `dlclose` / `FreeLibrary` に耐える設計になっていない（`GLOBAL_SETDOWN` 以降も残るスレッドや静的状態でプロセスがクラッシュする）。無条件に保持し続ける方が After Effects の契約に一致し危険なデフォルトを避けられる。スキャンやホットリロードで解放が必要な場合はワーカープロセス分離で対応する |
