# C API

[English](capi.md) | 日本語

`crates/aexlo-capi` は aexlo を C のライブラリとしてビルドします。C の FFI を使える言語であれば、どの言語のプログラムからでも After Effects プラグインを読み込んで描画できます。ヘッダファイルは [`crates/aexlo-capi/include/aexlo.h`](../crates/aexlo-capi/include/aexlo.h) です。

- [1. ビルド](#1-ビルド)
- [2. 使用例](#2-使用例)
- [3. 決まりごと](#3-決まりごと)
- [4. 関数](#4-関数)
- [5. API を変更する](#5-api-を変更する)
- [6. 制限](#6-制限)

## 1. ビルド

### ビルド済みライブラリ

各[リリース](https://github.com/potistudio/aexlo/releases) には、macOS（Apple Silicon と Intel）と
Windows x64 向けの C API を添付しています。`aexlo-capi-<tag>-<target>.tar.gz`（Windows では
`.zip`）をダウンロードして展開してください。

| パス | 内容 |
| --- | --- |
| `include/aexlo.h` | ヘッダファイル |
| `lib/` | 共有ライブラリと静的ライブラリ。Windows ではインポートライブラリも含みます |
| `lib/native-static-libs.txt` | 静的ライブラリとリンクするシステムライブラリ |
| `examples/` | `render.cpp` と `apply.cpp` |
| `docs/` | このドキュメント |

macOS の dylib のインストール名は `@rpath/libaexlo_capi.dylib` です。リンク時に
`-Wl,-rpath,<展開先>/lib` を渡すか、実行時に `DYLD_LIBRARY_PATH` を設定してください。
macOS 向けファイルは署名していないため、Gatekeeper が dylib を拒否する場合は
`xattr -dr com.apple.quarantine lib/libaexlo_capi.dylib` で隔離属性を外します。

### リポジトリからビルドする

```sh
cargo build -p aexlo-capi --release
```

ビルドすると、`target/release` に次のファイルが出力されます。

| プラットフォーム | 共有ライブラリ | インポートライブラリ | 静的ライブラリ |
| --- | --- | --- | --- |
| Windows | `aexlo_capi.dll` | `aexlo_capi.dll.lib` | `aexlo_capi.lib` |
| macOS | `libaexlo_capi.dylib` | | `libaexlo_capi.a` |

静的ライブラリをリンクする場合は、Rust の標準ライブラリが必要とするシステムライブラリもあわせてリンクしてください。ビルド済みライブラリでは `lib/native-static-libs.txt` に一覧があります。リポジトリでビルドした場合は、次のコマンドで確認できます。

```sh
cargo rustc -p aexlo-capi --crate-type staticlib -- --print native-static-libs
```

## 2. 使用例

[`crates/aexlo-capi/examples/render.cpp`](../crates/aexlo-capi/examples/render.cpp) は、プラグインを読み込んでパラメータを一覧表示し、1 フレームを描画して PPM 画像として保存するサンプルです。[`crates/aexlo-capi/examples/apply.cpp`](../crates/aexlo-capi/examples/apply.cpp) は、PPM 画像をプラグインの入力レイヤに渡して描画し、結果を保存します。入力レイヤを処理するエフェクトにはこちらを使ってください。どちらも C++17 のサンプルで、ビルド方法は同じです。Windows では `render.cpp` を次の手順でビルドして実行できます。

```sh
cargo build -p aexlo-capi
clang++ -std=c++17 crates/aexlo-capi/examples/render.cpp \
  -I crates/aexlo-capi/include -L target/debug -laexlo_capi.dll -o render.exe
cp target/debug/aexlo_capi.dll .
./render.exe fixtures/plugins/windows/FillColor.aex out.ppm
```

macOS では次のとおりです。

```sh
cargo build -p aexlo-capi
clang++ -std=c++17 crates/aexlo-capi/examples/render.cpp \
  -I crates/aexlo-capi/include -L target/debug -laexlo_capi -o render
DYLD_LIBRARY_PATH=target/debug ./render fixtures/plugins/macos/FillColor.plugin out.ppm
```

macOS では、`apply.cpp` は出力に加えて入力画像を取ります。

```sh
clang++ -std=c++17 crates/aexlo-capi/examples/apply.cpp \
  -I crates/aexlo-capi/include -L target/debug -laexlo_capi -o apply
DYLD_LIBRARY_PATH=target/debug ./apply \
  fixtures/plugins/macos/AOD_ColorChange.plugin in.ppm out.ppm
```

ヘッダは C99 と C++17 の両方で有効です。C++ では `= {0}` が `-Wextra` の `-Wmissing-field-initializers` を出すため、0 で初期化する構造体には `= {}` を使ってください。

主な処理の流れは次のとおりです。

```cpp
AexloLoadOptions opts = {};
opts.struct_size = sizeof opts;
opts.width = 1920;
opts.height = 1080;

AexloInstance *fx = nullptr;
if (aexlo_load("MyEffect.aex", &opts, &fx) != AEXLO_OK) {
  char message[512];
  aexlo_last_error(message, sizeof message, nullptr);
  /* ... */
}

AexloParamValue amount = {};
amount.kind = AEXLO_PARAM_FLOAT_SLIDER;
amount.v.f = 0.5;
aexlo_set_param(fx, 1, &amount);

aexlo_set_time(fx, AexloTime{0, 1, 30});
aexlo_render(fx, AEXLO_RENDER_AUTO);

AexloImage out = {1920, 1080, AEXLO_DEPTH_U8, AEXLO_ORDER_RGBA, 0, pixels};
aexlo_read_output(fx, &out);
aexlo_free(fx);
```

## 3. 決まりごと

すべての関数は次の決まりに従います。

- **ステータスコード**：失敗する可能性のある関数は `AexloStatus` を返します。`AEXLO_OK` が成功です。それ以外の値が返ったときは、`aexlo_last_error` でエラーメッセージを取得できます。メッセージはスレッドごとに保持され、その後に別の呼び出しが成功しても消えません。
- **結果はポインタで返す**：出力値は、引数として渡したポインタに書き込みます。
- **文字列**：入力文字列は NUL 終端の UTF-8 で渡します。文字列を返す関数は、呼び出し側が用意したバッファに結果を書き込みます。そのため、aexlo が確保したメモリを呼び出し側で解放する必要はありません。先にバイト長（NUL を除く）だけを取得したい場合は、`buf` に `NULL`、`cap` に `0` を渡して `out_len` を受け取ります。バッファが足りないときは、UTF-8 の文字境界で切り詰めた文字列を書き込み、`out_len` に元の長さを設定して `AEXLO_ERR_BUFFER_TOO_SMALL` を返します。

  ```c
  size_t len = 0;
  aexlo_about(fx, NULL, 0, &len);
  char *about = malloc(len + 1);
  aexlo_about(fx, about, len + 1, &len);
  ```

- **インスタンスは 1 つのスレッドで使う**：インスタンスは、それを読み込んだスレッドに紐づきます。別のスレッドから呼び出すと、`aexlo_free` を含めて何も実行せず `AEXLO_ERR_WRONG_THREAD` を返します。プラグインは GPU コンテキストやウィンドウハンドルなどの状態をスレッドごとに持つため、After Effects も 1 つのインスタンスを 1 つのスレッドからしか動かしません。別のインスタンスであれば、別々のスレッドで同時に動かせます。別スレッドからの `aexlo_free` は何も解放しないため、インスタンスはセットダウンも実行されないまま確保されたままになります。読み込んだスレッドで解放してください。
- **コールバックはプラグインのスレッドで呼ばれる**：`aexlo_set_abort_callback` と `aexlo_set_progress_callback` に渡した関数は、プラグインが問い合わせるたびに、問い合わせたスレッドから呼ばれます。複数のスレッドから同時に呼ばれることもあります。スレッドセーフにし、すぐに戻り、そのインスタンスに対して `aexlo_*` 関数を呼ばず、C++ の例外を投げないでください。期限を過ぎた描画を止めたいときは、コールバックの中で時計と期限を比べるか、別のスレッドが立てるフラグを読んでください。
- **パニックを C 側に伝えない**：aexlo の内部でパニックが起きても、C 側に巻き戻さず `AEXLO_ERR_PANIC` を返します。ただし、その前に Rust の既定のパニックフックが stderr にパニックを出力します。インスタンスの状態が不整合になっている可能性があるため、そのあとはインスタンスを解放してください。ただし、`aexlo_free` 自体が `AEXLO_ERR_PANIC` を返した場合は、インスタンスはすでに解放されています。
- **拡張できる構造体**：`AexloLoadOptions` と `AexloParamInfo` は、先頭に `struct_size` を持ちます。構造体を渡す前に、`struct_size` へ必ず構造体の `sizeof` を設定してください。`AexloLoadOptions` は、まず `= {0}` や `memset` で全体を 0 にしてから使ってください。古いライブラリは、未知のバイトがすべて 0 の場合にのみ大きい `AexloLoadOptions` を受け付け、未知の `AEXLO_LOAD_*` フラグは拒否します。そのため、指定した設定が黙って無視されることはありません。`AexloParamInfo` では、`struct_size` に収まるフィールドだけが書き込まれ、そのあと aexlo が知っているサイズが `struct_size` に書き戻されます。戻ってきた値が自分の `sizeof` より小さければ、ライブラリがヘッダより古いということです。どちらの構造体でも、1024 を超える `struct_size` は受け付けません。
- **列挙型は整数**：`AexloDepth`、`AexloOrder`、`AexloRenderPath`、`AexloParamKind`、`AexloStatus` は、`int32_t` 型と `#define` 定数で定義しています。該当する定数のない値を渡すと `AEXLO_ERR_INVALID_ARGUMENT` を返します（`aexlo_set_param` の `AexloParamKind` では `AEXLO_ERR_PARAM` になります）。
- **バージョン**：`aexlo_abi_version()` は、ライブラリが実装している C API のバージョンを返します。ヘッダの `AEXLO_ABI_VERSION` と一致するか確認してください。

## 4. 関数

| 関数 | 内容 |
| --- | --- |
| `aexlo_abi_version` | ライブラリが実装している C API のバージョンを返す |
| `aexlo_last_error` | このスレッドで最後に失敗した呼び出しのエラーメッセージを取得する |
| `aexlo_load` | ファイルからプラグインを読み込み、セットアップを実行する |
| `aexlo_load_entry` | プロセス内にあるエントリポイント（プログラムにリンクしたプラグインなど）から読み込み、セットアップを実行する |
| `aexlo_free` | セットダウンを実行し、インスタンスを解放する |
| `aexlo_about` | プラグインの About テキストを取得する |
| `aexlo_param_count` | パラメータ数（インデックス 0 の入力レイヤーを含む）を取得する |
| `aexlo_param_info` | パラメータの種類、フラグ、スライダーの範囲、選択肢の数を取得する |
| `aexlo_param_name` | パラメータの名前を取得する |
| `aexlo_param_choice` | ポップアップパラメータの選択肢ラベル（1 始まり）を取得する |
| `aexlo_get_param` / `aexlo_set_param` | パラメータの値を読み書きする |
| `aexlo_supports_depth` | プラグインが指定のビット深度で描画できるかを返す |
| `aexlo_supports_gpu` / `aexlo_supports_smart_render` | プラグインが GPU 描画またはスマートレンダーに対応すると宣言したかを返す |
| `aexlo_set_input` | 各辺 `AEXLO_MAX_SIZE`（30000）までの画像を入力レイヤーにコピーする。深度は描画の深度になるため、先に `aexlo_supports_depth` で確認する |
| `aexlo_input_info` | 入力レイヤーのサイズとビット深度を取得する |
| `aexlo_set_layer_param` / `aexlo_clear_layer_param` | 画像のコピーをレイヤーパラメータに割り当てる、または割り当てを外す |
| `aexlo_set_output_size` | 出力フレームのサイズを各辺 `AEXLO_MAX_SIZE`（30000）までの範囲で設定する |
| `aexlo_set_time` | 次回の描画に使う時刻を設定する |
| `aexlo_set_abort_callback` / `aexlo_set_progress_callback` | `PF_ABORT` と `PF_PROGRESS` が問い合わせる関数を設定し、描画の中断や進捗の受け取りに使う |
| `aexlo_set_downsample` | フレームをフル解像度の何分の一で描画するかをプラグインに伝える（Half なら `{1, 2}`） |
| `aexlo_render` | 指定した描画経路でフレームを描画する |
| `aexlo_output_info` | 出力フレームのサイズとビット深度を取得する |
| `aexlo_read_output` | 出力フレームを画像にコピーする（ビット深度とチャンネル順を変換） |

`AexloParamValue` は `kind` と共用体 `v` を持ちます。`kind` に対応するメンバー（たとえば float スライダーなら `f`、チェックボックスなら `checkbox`）を読み書きしてください。共用体のサイズは 64 バイトに固定しているため、あとからメンバーを追加してもサイズは変わりません。

## 5. API を変更する

ヘッダファイルは cbindgen でクレートから生成します。コミット済みのヘッダが古くなっていると、`cargo test -p aexlo-capi --test header` が失敗します。API を変更したら、次のコマンドでヘッダを再生成してください。

```sh
AEXLO_CAPI_UPDATE_HEADER=1 cargo test -p aexlo-capi --test header
```

API の公開後は、既存の関数シグネチャや構造体レイアウトを変更しないでください。API を拡張するときは、新しい関数や `AEXLO_LOAD_*` フラグを追加するか、`struct_size` を持つ構造体の末尾にフィールドを追加して、0 のときに従来の動作になるようにします。フィールドを追加したときに必ず `sizeof` が変わるよう、これらの構造体の末尾にはパディングを置かないでください。この点は `src/types.rs` のテストで確認しています。互換性を壊す場合は、`AEXLO_ABI_VERSION` を増やしてください。

## 6. 制限

- プラグインは呼び出し側のプロセス内で動作します。aexlo 自身のパニックは捕捉できますが、プラグイン内部のクラッシュは防げず、プロセスごと終了します。プロセスを分離したい場合は、`aexlo` CLI のように別プロセスで動かすか、[`aexlo-bridge`](wine.ja.md#4-linux-のプログラムから使う) を使ってください。
- フレームを確保する前に、aexlo はアロケータが必要なメモリを用意できるかを確認し、用意できなければ `AEXLO_ERR_LAYER` を返します。ただし、これは保証ではありません。たとえば、プラグインや別のスレッドがメモリを使ってあとで不足した場合は、ほかの Rust プログラムと同じようにプロセスが強制終了します。Linux と macOS は既定でメモリをオーバーコミットするため、アロケータが確保を断ることはほとんどなく、代わりにシステムがプロセスを終了させます。
- ホストサービス（`AppHost`）のうち C API に対応しているのは `PF_ABORT` と `PF_PROGRESS` だけです。オブザーバー、キーフレーム、マスク、テキストレイヤー、プロジェクトは、まだ C API に対応していません。
- 描画が途中で止まるのは、プラグインが `PF_ABORT` か `PF_PROGRESS` を呼び、返された中断をそのまま返したときだけです。問い合わせないプラグインはフレームの最後まで描画し、それより早く止めるにはプロセスを終了するしかありません。
