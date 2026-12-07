# Wine を使って Linux で aexlo を動かす（実験的）

[English](wine.md) | 日本語

aexlo は Linux ではそのまま動きません。
ただし、Windows 向けの aexlo CLI をビルドして [Wine](https://www.winehq.org/) で動かせば、Linux 上で Windows の `.aex` プラグインを動かせます。
これは実験的な方法です。CI では確認しておらず、下記の[制限](#5-制限)があります。

- [1. Windows 向け CLI のビルド](#1-windows-向け-cli-のビルド)
- [2. 実行](#2-実行)
- [3. CUDA](#3-cuda)
- [4. Linux のプログラムから使う](#4-linux-のプログラムから使う)
- [5. 制限](#5-制限)

## 1. Windows 向け CLI のビルド

`crates/aexlo/src/seh_call.cpp` は `<windows.h>` と MSVC の `__try` を使うため、ビルドには Windows SDK と MSVC の CRT が必要です。
[cargo-xwin](https://github.com/rust-cross/cargo-xwin) はこの 2 つをダウンロードし、`clang-cl` と `lld-link` でビルドします。

```sh
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin --locked
cargo xwin build --target x86_64-pc-windows-msvc -p aexlo-cli
```

初回のビルドでは SDK と CRT を `~/.cache/cargo-xwin` にダウンロードするため、数分かかります。
できあがるのは `target/x86_64-pc-windows-msvc/debug/aexlo.exe` です。

## 2. 実行

```sh
export WINEDEBUG=-all
wine target/x86_64-pc-windows-msvc/debug/aexlo.exe info fixtures/plugins/windows/SDK_Noise.aex
wine target/x86_64-pc-windows-msvc/debug/aexlo.exe compat fixtures/plugins/windows
```

カレントディレクトリからの相対パスはそのまま使えます。
初回は Wine の環境（prefix）を作るため 1 分以上かかりますが、2 回目以降は 1 秒ほどで起動します。
`compat`・`test`・`check` は worker を Wine の中で `aexlo.exe worker` として起動するので、追加の設定はいりません。

## 3. CUDA

Wine には `nvcuda.dll` が含まれていません。
そのため、CUDA を使うプラグインと aexlo 自身の GPU 経路（`render:gpu@*`）は「No GPU device available」で失敗します。
[nvidia-libs](https://github.com/SveSop/nvidia-libs) がこの DLL を提供しています（Arch Linux では AUR の `wine-nvidia-libs-bin`）。
パッケージが Wine 本体の DLL フォルダに入っていれば、新しく作った環境には自動で組み込まれます。

```sh
export WINEPREFIX=~/.local/share/wineprefixes/aexlo
wineboot -u
```

CUDA 13 以降でビルドされたプラグインには、`nvcudart_hybrid64.dll` も必要です。
これは Windows 版の NVIDIA ドライバにしか含まれていません。詳しくは nvidia-libs の README を参照してください。

## 4. Linux のプログラムから使う

Linux のプログラムは、Windows のプラグインを自分のプロセスに読み込めません。
代わりに `aexlo-bridge` クレートが、プラグインを Wine のプロセスで動かします。
Windows 向けにビルドしたサーバーが aexlo でプラグインを動かし、プログラムは `PluginInstance` と同じ形の `Bridge` と `RemoteInstance` で操作します。
要求はサーバーの stdin と stdout で送り、フレームは両方が写像する `/dev/shm` のファイルで渡すので、フレームをパイプでコピーしません。

```sh
cargo xwin build --release --target x86_64-pc-windows-msvc -p aexlo-bridge
```

```rust
use aexlo::{Depth8, Layer, ParamValue};
use aexlo_bridge::{Bridge, BridgeConfig};

let bridge = Bridge::spawn(BridgeConfig::wine("target/x86_64-pc-windows-msvc/release/aexlo-bridge.exe"))?;
let mut fx = bridge.load("fixtures/plugins/windows/SDK_Noise.aex")?;
fx.set_input_layer(Layer::<Depth8>::black(1920, 1080))?;
fx.set_render_size(1920, 1080)?;
fx.set_param(1, ParamValue::Float(0.5))?;
fx.render_frame()?;
let output = fx.output();
```

いまのところ中継できるのは、読み込み、パラメータ、入力レイヤー、描画サイズ、時刻、描画、出力です。
キーフレーム、マスク、テキストレイヤー、レイヤーパラメータ、カスタム UI、`AppHost` と `Observer` の呼び出しはまだ中継できません。
プラグインがクラッシュするとサーバーが終了し、その `Bridge` への以降の呼び出しはすべて `Error::Crashed` になります。互いに巻き込みたくないプラグインは、別々の `Bridge` に読み込んでください。

`cargo run -p aexlo-bridge --example preview --release -- <aexlo-bridge.exe> <plugin>` で、プレビューの繰り返しにかかる時間を測れます。
1920×1080、8 bpc では、ブリッジ経由の描画は Wine 内で直接描画した場合と同じ時間でした（FillColor 18.7 ms、DeepGlow2 45 ms）。パラメータの変更は 1 回約 20 µs でした。

`AEXLO_BRIDGE_SERVER` に Windows 版のサーバーを指定すると、`cargo test -p aexlo-bridge --test wine` が Windows のフィクスチャをブリッジ経由で動かします。

## 5. 制限

- 動くのは Windows のプラグインだけです。macOS の `.plugin` バンドルは動きません。
- 自分でダイアログ（ライセンスの確認、ドライバの確認など）を開くプラグインは、ダイアログが閉じられるまで止まります。そうなった状況は `timeout` になります。
- Linux のプログラムから `aexlo` クレートを使って、同じプロセスでプラグインを読み込むことはできません。`aexlo-bridge` を使ってください（[4](#4-linux-のプログラムから使う)）。
