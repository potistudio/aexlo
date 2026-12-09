# C API

[English](capi.md) | 日本語

`crates/aexlo-capi` は aexlo を C のライブラリとしてビルドします。C の FFI を持つ言語であれば、どの言語のプログラムからでも After Effects プラグインを読み込んで描画できます。ヘッダは [`crates/aexlo-capi/include/aexlo.h`](../crates/aexlo-capi/include/aexlo.h) です。

- [1. ビルド](#1-ビルド)
- [2. 使用例](#2-使用例)
- [3. 決まりごと](#3-決まりごと)
- [4. 関数](#4-関数)
- [5. API を変更する](#5-api-を変更する)
- [6. 制限](#6-制限)

## 1. ビルド

```sh
cargo build -p aexlo-capi --release
```

`target/release` には次のファイルができます。

| プラットフォーム | 共有ライブラリ | インポートライブラリ | 静的ライブラリ |
| --- | --- | --- | --- |
| Windows | `aexlo_capi.dll` | `aexlo_capi.dll.lib` | `aexlo_capi.lib` |
| macOS | `libaexlo_capi.dylib` | | `libaexlo_capi.a` |

静的ライブラリをリンクする場合は、Rust の標準ライブラリが使うシステムライブラリも必要です。どれが必要かは `cargo rustc -p aexlo-capi --crate-type staticlib -- --print native-static-libs` で確認できます。

## 2. 使用例

[`crates/aexlo-capi/examples/render.c`](../crates/aexlo-capi/examples/render.c) は、プラグインを読み込んでパラメータを一覧表示し、1 フレームを描画して PPM 画像として保存します。Windows では次のように実行します。

```sh
cargo build -p aexlo-capi
clang crates/aexlo-capi/examples/render.c -I crates/aexlo-capi/include \
  -L target/debug -laexlo_capi.dll -o render.exe
cp target/debug/aexlo_capi.dll .
./render.exe fixtures/plugins/windows/FillColor.aex out.ppm
```

主な処理は次のとおりです。

```c
AexloLoadOptions opts = {0};
opts.struct_size = sizeof opts;
opts.width = 1920;
opts.height = 1080;

AexloInstance *fx = NULL;
if (aexlo_load("MyEffect.aex", &opts, &fx) != AEXLO_OK) {
  char message[512];
  aexlo_last_error(message, sizeof message, NULL);
  /* ... */
}

AexloParamValue amount = {AEXLO_PARAM_FLOAT_SLIDER};
amount.v.f = 0.5;
aexlo_set_param(fx, 1, &amount);

aexlo_set_time(fx, (AexloTime){0, 1, 30});
aexlo_render(fx, AEXLO_RENDER_AUTO);

AexloImage out = {1920, 1080, AEXLO_DEPTH_U8, AEXLO_ORDER_RGBA, 0, pixels};
aexlo_read_output(fx, &out);
aexlo_free(fx);
```

## 3. 決まりごと

すべての関数は次の決まりに従います。

- **ステータスコード**：失敗しうる関数は `AexloStatus` を返します。`AEXLO_OK` は成功を表します。それ以外のコードが返ったときは、`aexlo_last_error` でメッセージを取得できます。メッセージはスレッドごとに保持され、呼び出しが成功しても消えません。
- **結果はポインタで返す**：結果の値は、引数に渡したポインタを通して返します。
- **文字列**：渡す文字列は、NUL 終端の UTF-8 にします。文字列を返す関数は、呼び出し側が用意したバッファに書き込みます。そのため、aexlo が確保したメモリを呼び出し側が解放することはありません。先に長さだけを知りたいときは、`buf` に NULL、`cap` に 0 を渡します。バッファが足りない場合は、途中で切った文字列を書き込み、`AEXLO_ERR_BUFFER_TOO_SMALL` を返します。

  ```c
  size_t len = 0;
  aexlo_about(fx, NULL, 0, &len);
  char *about = malloc(len + 1);
  aexlo_about(fx, about, len + 1, &len);
  ```

- **インスタンスは 1 つのスレッドで使う**：インスタンスは、それを読み込んだスレッドに属します。別のスレッドから呼び出すと、`aexlo_free` も含めて `AEXLO_ERR_WRONG_THREAD` を返し、何もしません。プラグインは GPU コンテキストやウィンドウハンドルのような状態をスレッドごとに持っています。そのため After Effects も、1 つのインスタンスを同時に 1 つのスレッドからしか動かしません。別々のインスタンスであれば、別々のスレッドで同時に動かせます。
- **パニックを C 側に伝えない**：aexlo の内部でパニックが起きた場合は、`AEXLO_ERR_PANIC` を返します。その後はインスタンスを解放してください。
- **拡張できる構造体**：`AexloLoadOptions` と `AexloParamInfo` の先頭には `struct_size` があります。ここには構造体の `sizeof` を入れます。ヘッダよりライブラリが古い場合、ライブラリは自分が知らないフィールドがすべて 0 のときに限って、大きい構造体を受け付けます。こうすることで、指定された設定を黙って無視することがありません。
- **列挙型は整数**：`AexloDepth` や `AexloParamKind` などの列挙型は、`int32_t` と `#define` の定数で表します。どの定数にも当たらない値を渡すと、`AEXLO_ERR_INVALID_ARGUMENT` を返します。
- **バージョン**：`aexlo_abi_version()` は、ライブラリが実装している C API のバージョンを返します。ヘッダの `AEXLO_ABI_VERSION` と比べて確認してください。

## 4. 関数

| 関数 | 内容 |
| --- | --- |
| `aexlo_abi_version` | ライブラリが実装している C API のバージョン |
| `aexlo_last_error` | このスレッドで最後に失敗した呼び出しのメッセージ |
| `aexlo_load` | ファイルからプラグインを読み込み、セットアップを実行する |
| `aexlo_load_entry` | プログラムにリンクしたプラグインなど、プロセス内にあるエントリポイントを動かす |
| `aexlo_free` | セットダウンを実行し、インスタンスを解放する |
| `aexlo_about` | プラグインの About テキスト |
| `aexlo_param_count` | パラメータの数（インデックス 0 の入力レイヤーを含む） |
| `aexlo_param_info` | パラメータの種類、フラグ、スライダーの範囲、選択肢の数 |
| `aexlo_param_name` | パラメータの名前 |
| `aexlo_param_choice` | ポップアップパラメータの選択肢のラベル（1 始まり） |
| `aexlo_get_param` / `aexlo_set_param` | パラメータの値を読み書きする |
| `aexlo_set_input` | 画像のコピーを入力レイヤーに設定する |
| `aexlo_set_output_size` | 出力フレームのサイズを設定する |
| `aexlo_set_time` | 次に描画する時刻を設定する |
| `aexlo_render` | 指定した描画経路で描画する |
| `aexlo_output_info` | 出力フレームのサイズとビット深度 |
| `aexlo_read_output` | 出力を画像にコピーする（ビット深度とチャンネルの並びは変換する） |

`AexloParamValue` は、`kind` と共用体 `v` の組です。`kind` が示すメンバーを読み書きします。たとえば float スライダーなら `f`、チェックボックスなら `checkbox` です。共用体のサイズは 64 バイトに固定しているので、あとでメンバーを追加してもサイズは変わりません。

## 5. API を変更する

ヘッダは cbindgen でクレートから生成します。コミットされているヘッダが古いと、`cargo test -p aexlo-capi --test header` が失敗します。API を変更したら、次のコマンドでヘッダを生成し直してください。

```sh
AEXLO_CAPI_UPDATE_HEADER=1 cargo test -p aexlo-capi --test header
```

API を公開したあとは、関数のシグネチャや構造体のレイアウトを変えないでください。代わりに新しい関数を追加するか、`struct_size` を持つ構造体の末尾にフィールドを追加します。追加するフィールドは、0 のときに以前と同じ動作になるようにします。互換性を壊す場合は `AEXLO_ABI_VERSION` を上げます。

## 6. 制限

- プラグインは呼び出し側のプロセスの中で動きます。aexlo 自身のパニックは捕まえますが、プラグインの中でクラッシュするとプログラムごと落ちます。落ちては困る場合は、`aexlo` CLI と同じようにプラグインを別プロセスで動かすか、[`aexlo-bridge`](wine.ja.md#4-linux-のプログラムから使う) を使ってください。
- ホストサービス（`AppHost`）、オブザーバー、キーフレーム、レイヤーパラメータ、マスク、テキストレイヤー、プロジェクトは、まだ C API にありません。
