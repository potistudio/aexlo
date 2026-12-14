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
   エフェクトインスタンスは `!Send` であり、Linux では Windows 向けプラグインが Wine 下の別プロセスで動きます。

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
- **エフェクトインスタンス：** 読み込んだプラグインライブラリと、プラグイン自身の状態（`global_data`、`sequence_data`、UI コンテキスト）。
- **パラメータの状態：** 値とトラック、After Effects のキーフレームの意味論による評価、SDK の全経路（`params[]`、`PF_CHECKOUT_PARAM`、AEGP ストリーム、Keyframe Suite、Param Utils Suite）への供給、型チェック、プラグインが読み取った時刻の記録。
- **プラグインの書き込み：** コマンドの実行中はプラグイン自身の書き込み結果をプラグインに見せ続け、コマンド終了時に1つの変更セットとして Host へ確定する処理。
- **実行制御とツール機能：** コマンドの順序、SDK 組み込みの計算（iterate、transform、sampling）、strict モード、観測（observation）。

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
    fn frame_gpu(&self, req: &FrameRequest) -> HostResult<DeviceImage> { Err(HostError::Unsupported) }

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

```rust
let mut fx: EffectInstance = aexlo::loader(path)
    .host(host.clone())   // 省略可：省略するとデフォルトの Host を使う
    .id(EffectId(..))     // 省略可：省略すると aexlo が採番する
    .load()?;             // ここで GLOBAL_SETUP、PARAMS_SETUP、SEQUENCE_SETUP を実行する
```

- `.load()` を呼ぶまでは何も実行されません。
  プラグインは `SEQUENCE_SETUP` の時点で AEGP に問い合わせることがあるため、`EffectId` と `Host` はセットアップ開始前に決まっている必要があります。
  読み込み時に決める他の設定（observer、strict モード、ライブラリをアンロードしない設定）も同じビルダーチェーンに並べます。
- Host は `Arc<dyn Host>` として渡します。
  複数のインスタンスで共有でき、プラグインが呼び返す可能性がある間は各インスタンスが Host を生かし続けます。
- プロセス全体のグローバルな Host は置きません。
  一度しか設定できないグローバルがあると、同一プロセス内の独立した2つの crate が両方とも aexlo を使うことができず、テストもそれぞれ独自の Host を使えなくなります。
  1つのアプリケーションが複数のドキュメントを扱う場合は、`EffectId` で区別します。
- `EffectId` は Host の世界におけるエフェクトの識別子です。
  AEGP の問い合わせに答えない Host では省略できます。

### パラメータ

読み込み後、呼び出し側はプラグインが宣言したパラメータ定義を読み取り、固定値やキーフレーム付きのトラックを aexlo のパラメータ状態へ設定します。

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

- 時刻はインスタンスの状態ではなく引数として渡します。
  After Effects の `in_data` と同じ扱いです。
- 中断（abort）の確認と進捗の通知は Host ではなく1回のレンダリングに属するため、`&dyn RenderControl` として渡します。
- 出力の矩形（`result_rect`）はプリレンダリングの後でないと確定しません（例えばグローは入力の外へ広がります）。
  そのため、呼び出し側が用意したバッファへ描かせる場合は、`prepare` で出力仕様を得てから `render_into` または `render_into_device` を呼ぶ2段階になります。
  `render()` は両方をまとめて実行し、出力用の `Image` を確保します。

### 画像

```rust
pub struct Image;              // 所有
pub struct ImageRef<'a>;       // 共有借用、rowbytes あり
pub struct ImageMut<'a>;       // 可変借用、rowbytes あり
pub struct DeviceImage;        // Host または aexlo の GPU デバイス上
pub struct DeviceImageMut<'a>;
pub fn convert(src: &ImageRef, dst: &mut RgbaMut);
```

- 画像はすべて After Effects のピクセルレイアウトを使います。
  チャンネル順は ARGB で、値域も After Effects に合わせます（8 bpc は `0..=255`、16 bpc は `0..=32768`、32 bpc は float）。
  型によってこれを強制しているため、`render_into` が呼び出し側の知らないうちに形式変換することはありません。
  RGBA が必要な場合は明示的に `convert` を呼びます。
- aexlo が画像バッファをコピーするのは、呼び出し側がコピーを要する経路を選んだときだけです。
  具体的には、strict モード（番兵領域と poison バイトに専用バッファが必要）と GPU 経路です。
- これらの型を `Layer` とは呼びません。
  AEGP のレイヤーと名前が重なるためです。

### GPU

After Effects ではホストが GPU デバイスを選び、プラグインは GPU Device Suite を通じてそれを使うため、デバイスの所有権は Host にあります。
異なるコンテキスト間では GPU バッファを共有できないので、`frame_gpu` が意味を持つのは Host が `gpu_device` も提供する場合に限られます。
どちらも提供しない Host では現在と同じ動作になり、aexlo がデバイスを所有して CPU からフレームをアップロードします。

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
  Host のメソッドにはコールバックを起こした `EffectInstance` を渡さないため、コマンドの実行中にそのインスタンスを触ることはできません。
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
4. **ARGB の画像型と明示的な `convert` が自然に合う。**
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
| ビルダーではなく setup を遅延させる | 順序の制約が実行時エラーになる。どの呼び出しが setup を引き起こすか覚えておく必要があり、setup のエラーが無関係な呼び出しから表面化し、プラグインの副作用（ライセンスダイアログなど）がレンダリングの途中で起こりうる |
| `Runtime` オブジェクト | 共有状態（AEGP の登録、persistent data）はプロセスに属するため、オブジェクトに包んでも所有関係を正しく表せない |
