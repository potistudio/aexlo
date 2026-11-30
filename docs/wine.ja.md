# Wine を使って Linux で aexlo を動かす（実験的）

[English](wine.md) | 日本語

aexlo は Linux ではそのまま動きません。
ただし、Windows 向けの aexlo CLI をビルドして [Wine](https://www.winehq.org/) で動かせば、Linux 上で Windows の `.aex` プラグインを動かせます。
これは実験的な方法です。CI では確認しておらず、下記の[制限](#4-制限)があります。

- [1. Windows 向け CLI のビルド](#1-windows-向け-cli-のビルド)
- [2. 実行](#2-実行)
- [3. CUDA](#3-cuda)
- [4. 制限](#4-制限)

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
wine target/x86_64-pc-windows-msvc/debug/aexlo.exe info fixtures/plugins/windows/MyEffect.aex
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

## 4. 制限

- 動くのは Windows のプラグインだけです。macOS の `.plugin` バンドルは動きません。
- ダイアログ（ライセンスの確認、ドライバの確認など）を開くプラグインは、ダイアログが閉じられるまで止まります。そうなった状況は `timeout` になります。読み込み中にダイアログが開いた場合、`compat` は読み込みのタイムアウトを過ぎてもダイアログが閉じられるまで待ち続けます。
- Windows 実機ではプラグインがクラッシュする状況が、`crash` ではなく `timeout` になることがあります（HEISEI_DEMO の `size:1x1` で確認）。Wine のクラッシュ報告ダイアログが閉じられるのを待っているためだと思われます。
- Linux のプログラムから `aexlo` クレートを使って、同じプロセスでプラグインを読み込むことはできません。ホスト全体が Wine の中で動きます。
