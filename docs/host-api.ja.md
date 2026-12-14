# Host API — アプリケーションがホストを再実装できるようにする

[English](host-api.md) | 日本語

**ステータス：設計。** ここに書いたものはまだ実装されていません。
アプリケーションごとに異なる After Effects の部分をアプリケーション自身が答えられるよう、aexlo が目指す API です。
現在の API との互換性は考慮せずに設計しています。

プラグインから見れば、aexlo がホストです。
この文書では、アプリケーションが実装するトレイトを **Host**、そのトレイトとプラグインの間に立つ crate を **aexlo** と呼びます。

- [1. 前提](#1-前提)
- [2. 原則](#2-原則)
- [3. 何を誰が持つか](#3-何を誰が持つか)
- [4. API](#4-api)
- [5. Host のメソッドに共通する約束](#5-host-のメソッドに共通する約束)
- [6. ポインタの寿命](#6-ポインタの寿命)
- [7. 利用例：Motolii](#7-利用例motolii)
- [8. 採らなかった案](#8-採らなかった案)

## 1. 前提

プラグインが公開する入口は `EffectMain(cmd, in_data, out_data, params, output, extra)` の1つだけです。
ホストはこれを決まった順序のコマンドで呼びます（`GLOBAL_SETUP`、`PARAMS_SETUP`、`SEQUENCE_SETUP`、レンダリング、setdown）。
コマンドの実行中にプラグインがホストへ頼む経路は、次の3つしかありません。

- `in_data->utils`（古いコールバック表 `PF_UtilCallbacks`）
- `in_data->pica_basicP->AcquireSuite(name, version)`（スイート）
- `params[]`、`out_data`、`extra` の値

設計はこの制約の上に成り立ちます。

1. ABI は C で、SDK のヘッダで固定されている。
2. プラグインはホストから受け取ったポインタを保持するので、そのメモリを誰かが持ち続けなければならない。
3. 呼び出しは同期的で再入する。プラグインは自分のコマンドの実行中にホストを呼び返す。
4. Rust の panic も構造化例外も FFI 境界を越えられない。
5. インスタンスは `!Send` で、Linux では Windows のプラグインが別プロセス（Wine）で動く。

差し替える単位はスイートではなく**意味**です。アプリケーションが実装するのは C の関数表ではなく Rust のトレイトです。

## 2. 原則

1. **aexlo はエフェクトの契約（PF API）のランタイムに徹する。**
   AEGP が見せている After Effects のアプリケーションモデル（project、comp、layer）は Host のものです。
   aexlo はそのモデルを持たず、After Effects のクローンにはなりません。
2. **SDK の呼び出しには、薄いアダプタを通して Host が直接答える。**
   aexlo は呼び出しごとに C の引数をデコードし、Host のメソッドを1つ呼び、答えをエンコードします。
   scene のような中間の概念は置きません。
   C ABI が影響するのはこのデコードとエンコードだけで、Host が何を答えるかには影響しません。
3. **公開 API の形は意味で決める。**
   aexlo の内部の都合でも速度でもありません。Host もプラグインも事前には分からないので、形を正当化するための計測はできません。
4. **契約は After Effects の意味で話す**（キーフレーム、補間、時間の変換、親子関係）。
   Host は自分のモデルをその意味に翻訳します。

## 3. 何を誰が持つか

### aexlo

- ABI：スイートとそのバージョン、Rust の値と C 構造体の変換、ハンドルとメモリの寿命、FFI 境界。
- エフェクトインスタンス：読み込んだライブラリと、プラグイン自身の状態（global/sequence data、UI コンテキスト）。
- **パラメータの状態**：値とトラック、After Effects のキーフレームの意味での評価、SDK の全経路
  （`params[]`、`PF_CHECKOUT_PARAM`、AEGP のストリーム、Keyframe Suite、Param Utils Suite）への配布、型の照合、プラグインが読んだ時刻。
- プラグインの書き込み：コマンドの実行中はプラグインに重ねて見せ、コマンドの終了時に1つの変更セットとして確定する。
- コマンドの順序、SDK の計算（iterate、transform、sampling）、strict モード、観測。

### Host

| 面 | 答えるもの |
|---|---|
| AEGP の問い | layer、comp、ストリーム、マスク、テキスト。ID は Host が決める不透明な値。時間の変換や行列も Host が答える |
| パラメータ値 | 任意。Host 自身の評価器から来る値（エクスプレッション、外部入力）について、ある時刻のパラメータ値 |
| フレーム | ある時刻の layer のピクセル |
| GPU | プラグインがレンダリングするデバイス |
| UI とプラットフォーム | 色、フォント、言語、進捗ダイアログ、Info パネル、ツール、ウィンドウ |
| 変更 | プラグインが変えたもの。コマンドごとに1回（undo の単位） |

パラメータの状態は、Host が `set_param` と `set_param_track` で設定します。
Host のメソッドを複数のトレイトに分けるかどうかは整理の仕方の問題で、構造の問題ではありません。トレイトを1つにすれば API が小さく保てます。

## 4. API

### Host

```rust
pub enum HostError { Unsupported, Failed(String) }
pub type HostResult<T> = Result<T, HostError>;

// 不透明な ID。意味は Host が決める
pub struct EffectId(u64);
pub struct LayerId(u64);
pub struct CompId(u64);
pub struct StreamId(u64);

pub trait Host: Send + Sync {
    // AEGP の問い。エフェクト自身の layer には最小の答えのデフォルトがあり、
    // それ以外のデフォルトは Unsupported
    fn effect_layer(&self, e: EffectId) -> HostResult<LayerId> { /* 最小の答え */ }
    fn layer_name(&self, l: LayerId) -> HostResult<String> { Err(HostError::Unsupported) }
    // … comp、ストリーム、マスク、テキスト

    // Host 自身の評価器から来るパラメータ値。
    // Unsupported なら、aexlo が set_param / set_param_track で設定された状態から答える
    fn param_value(&self, e: EffectId, index: usize, time: TimePoint) -> HostResult<ParamValue> { Err(HostError::Unsupported) }

    // ピクセル
    fn frame(&self, req: &FrameRequest) -> HostResult<Image> { Err(HostError::Unsupported) }
    // Unsupported なら、aexlo が frame() をアップロードする
    fn frame_gpu(&self, req: &FrameRequest) -> HostResult<DeviceImage> { Err(HostError::Unsupported) }

    // Unsupported なら、aexlo が自分でデバイスを作る
    fn gpu_device(&self) -> HostResult<GpuDevice> { Err(HostError::Unsupported) }

    // UI とプラットフォーム
    // …

    // 変更の通知。コマンドごとに1回
    fn params_changed(&self, e: EffectId, c: &ParamChanges) {}
    fn apply_aegp(&self, c: &AegpChanges) -> HostResult<()> { Err(HostError::Unsupported) }
}
```

### 読み込み

```rust
let mut fx: EffectInstance = aexlo::loader(path)
    .host(host.clone())   // 省略可：省略するとデフォルトの Host
    .id(EffectId(..))     // 省略可：省略すると aexlo が採番する
    .load()?;             // ここで GLOBAL_SETUP、PARAMS_SETUP、SEQUENCE_SETUP を実行する
```

- `.load()` までは何も実行しません。プラグインは `SEQUENCE_SETUP` の時点で AEGP に問い合わせることがあるので、ID と Host はそれまでに決まっている必要があります。
  読み込み時に決める他の設定（observer、strict モード、ライブラリをアンロードしない設定）も同じチェーンに並べます。
- Host は `Arc<dyn Host>` です。インスタンスはこれを共有し、プラグインが呼び返す可能性がある間は各インスタンスが生かしておきます。
- プロセス全体の Host は置きません。一度しか設定できないグローバルがあると、同じプロセスの独立した2つの crate が両方とも aexlo を使うことができず、テストもそれぞれの Host を使えません。
  1つのアプリケーションが複数のドキュメントを扱う場合は、`EffectId` で区別します。
- `EffectId` は Host の世界でのエフェクトの名前です。AEGP の問いに答えない Host は省略できます。

### パラメータ

```rust
fx.param_defs() -> &[ParamDef];
fx.set_param(index, ParamValue)?;
fx.set_param_track(index, Track<ParamValue>)?;
```

### レンダリング

```rust
let spec: OutputSpec = fx.prepare(&RenderRequest { time, downsample, region, depth })?;
fx.render_into(&req, &mut ImageMut, &dyn RenderControl)?;
fx.render_into_device(&req, &mut DeviceImageMut, &dyn RenderControl)?;
let img: Image = fx.render(&req, &dyn RenderControl)?;   // prepare + render_into
```

- 時刻は状態ではなく引数です。`in_data` と同じです。
- abort と進捗は Host ではなく1回のレンダリングに属するので、`&dyn RenderControl` として渡します。
- 出力の矩形はプリレンダリングの後でないと分かりません（`result_rect`。glow は入力の外へ広がります）。
  そのため、呼び出し側のバッファに描かせる場合は2段階になります。`render()` は両方を実行してバッファを確保します。

### 画像

```rust
pub struct Image;              // 所有
pub struct ImageRef<'a>;       // 共有借用、rowbytes あり
pub struct ImageMut<'a>;       // 可変借用、rowbytes あり
pub struct DeviceImage;        // Host または aexlo の GPU デバイス上
pub struct DeviceImageMut<'a>;
pub fn convert(src: &ImageRef, dst: &mut RgbaMut);
```

- 画像はすべて After Effects のレイアウトです。ARGB の順で、値域も After Effects と同じです（8 bpc は `0..=255`、16 bpc は `0..=32768`、32 bpc は float）。
  型がこれを強制するので、`render_into` が呼び出し側の知らないところで変換することはありません。RGBA が必要なら `convert` を呼びます。
- aexlo がコピーを行うのは、呼び出し側が選んだ場合だけです。strict モード（番兵領域と poison に専用のバッファが必要）と GPU 経路です。
- これらの型を `Layer` とは呼びません。AEGP の layer とぶつかるからです。

### GPU

After Effects ではホストがデバイスを選び、プラグインは GPU Device Suite を通してそれを使います。つまりデバイスは Host に属します。
異なるコンテキストのバッファは共有できないので、`frame_gpu` が意味を持つのは Host が `gpu_device` も提供する場合だけです。
どちらも提供しない Host では今と同じ動作になり、aexlo がデバイスを持って CPU からフレームをアップロードします。

## 5. Host のメソッドに共通する約束

- 境界を越えるのは所有権のある値だけです。Host が生ポインタを見ることはありません。
- すべてのメソッドは `HostResult<T>` を返します。デフォルトは `Unsupported` で、aexlo はこれをプラグインには SDK の `PF_Err` として、observer には `UnsupportedEvent` として伝えます。
  これで `aexlo compat` が Host に足りないものを測れます。
  唯一の例外は、エフェクトの契約から導ける最小の答えです（エフェクトは、入力と同じ大きさの comp を満たす1枚の layer に乗っている）。
- ID には型を付けます（`EffectId`、`LayerId` など）。SDK の enum は `#[non_exhaustive]` にして `Raw(i32)` の逃げ道を付けます。
- 再入しません。Host のメソッドには呼び出し中のインスタンスを渡さないので、触ることができません。
- `Send + Sync` にします。プラグインが自分のスレッドからスイートを呼ぶことがあるからです。
- どのメソッドも、C API で「関数ポインタの構造体 + `user_data`」として表現できるようにします。ジェネリクスも、借用を返す戻り値も使いません。
- 1回のレンダリングの間に AEGP の答えが変わらないことは Host の責任です。パラメータの状態については aexlo が保証します。

## 6. ポインタの寿命

プラグインが保持するポインタはすべて aexlo が持ち、SDK が解放してよいとする時点まで保持します。

| ポインタ | 有効な期間（SDK の契約） | aexlo がすること |
|---|---|---|
| `in_data`、`params[]`、出力ワールド、`extra` | そのコマンドの間 | インスタンスかスタックに置き、コマンドの終了で破棄する |
| チェックアウトしたパラメータと layer のピクセル（`PF_CHECKOUT_PARAM`、`checkout_layer_pixels`） | チェックインまで、またはコマンドの終わりまで | Host が返した `Image` をそれまで保持する |
| プラグインが確保を頼んだメモリ（`PF_NEW_HANDLE`、Handle Suite、`PF_NEW_WORLD`） | プラグインが破棄するまで | 記録しておき、知らないハンドルは拒否する |
| `global_data`、`sequence_data` | setdown まで | インスタンスがコマンドをまたいで持ち回る |
| AEGP で返す文字列（`AEGP_MemHandle`） | `AEGP_FreeMemHandle` まで | 確保して追跡する |
| AEGP のハンドル（`AEGP_LayerH`、`AEGP_StreamRefH` など） | 破棄されるまで（破棄されないものもある） | Host の ID を包む。同じ値は二度と発行しない |

プラグインが aexlo に預けるもの（arbitrary data のハンドル、AEGP のフックのコールバックとその `refcon`）も aexlo が持ち、ライブラリのアンロード後に呼ばないようにします。
AEGP のハンドルが指すものを Host が消しても、ハンドルのメモリは aexlo のものです。Host はそれについての次の問いにエラーで答えるだけです。
Host がポインタの寿命を考えることはありません。

## 7. 利用例：Motolii

動画エディタの [Motolii](https://github.com/oshikaidesu/motolii)（Dart と C++、macOS）は、aexlo v0.1.1 を独立したワーカープロセス（`motolii_ae_worker`）に組み込んでいます。
プラグインがクラッシュやハングをしてもエディタが巻き込まれないようにするためです。
プラグインを調べ（about、対応する機能、パラメータの定義）、フレームを返します。
フレームごとに downsample、レンダリングサイズ、時刻を設定し、続けて入力 layer、パラメータ値、layer パラメータを設定して `render_frame` を呼び、出力を返します。
デフォルトの headless なホストを使い、`AppHost`、project、トラック、マスク、テキストはどれも使っていません。

この設計について分かること：

1. **パラメータ値のフックは最初から必要。**
   Motolii は After Effects のエクスプレッションを含む自前のアニメーションを評価し、フレームごとの値を送っています。
   その値は `Track` に翻訳できないので、`param_value` がなければ、別の時刻の `PF_CHECKOUT_PARAM` には今の値が返ります。
2. **`frame()` が埋める欠落は実際に起きている。**
   入力と layer パラメータはフレームごとに1枚の画像として届くので、別の時刻を要求するプラグインには応えられません。
3. **`RenderRequest` は今のレンダリングの手順と一致する。** 時刻、サイズ、downsample を設定してからレンダリングしています。
4. **ARGB の型と明示的な `convert` が合う。** Motolii はすでに RGBA との変換を自前で行っています。
5. **時刻には補助が要る。** Motolii は NTSC のフレームレート（23.976、29.97、59.94）を自前で判定しています。
6. **pull 型は別プロセスで使う利用者にコストを課す。**
   `frame()` や `param_value` を使うには、ワーカーからエディタへ問い合わせを返せるよう、Motolii 独自の IPC を変える必要があります。

## 8. 採らなかった案

| 案 | 採らなかった理由 |
|---|---|
| 生のスイートを差し替える | スイートのバージョン、ハンドル、`AEGP_MemHandle`、時間の単位、エラーコード、FFI 境界を Host ごとに実装し直すことになる。これらはどの Host でも同じ |
| project/comp/layer のモデルを aexlo の中に持つ | After Effects のアプリケーションモデルそのもので、aexlo がクローンになる。Premiere のように comp を持たずにエフェクトを動かすアプリケーションもある |
| `Scene` トレイト、またはメモリ上の scene 実装 | SDK の呼び出しと Host の間の中間の概念で、Host は呼び出しに直接答えられる。モデルを別の crate へ移してもクローンであることは変わらない |
| パラメータ値をすべて Host が答える | 値とキーフレームの保持、After Effects の意味での評価は、エフェクトの契約に含まれ、どの Host でも同じ。Host が上書きするのは自分で評価する値だけでよい |
| `value()` に並べて一括の `values()` を置く | 速度のための提案だったが、Host もプラグインも分からない以上、aexlo にも Host にも計測できない。パラメータの状態は aexlo が持つので、問い自体がなくなった |
| プロセス全体の Host（`Host::install`） | 同じプロセスで aexlo を使う独立した2つの利用者が衝突し、テストがそれぞれの Host を使えない |
| ビルダーではなく setup を遅延させる | 順序の制約が実行時のエラーになる。どの呼び出しが setup を引き起こすか覚えておく必要があり、setup のエラーが無関係な呼び出しから出てきて、プラグインの副作用（ライセンスのダイアログ）がレンダリングの途中で起きる |
| `Runtime` オブジェクト | 共有状態（AEGP の登録、persistent data）はプロセスに属するので、オブジェクトにしても所有関係を表せない |
