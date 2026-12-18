# クラッシュ保護戦略

[English](crash.md) | 日本語

**ステータス：設計。**
この文書では、After Effects エフェクトプラグインを実行するホストランタイムとして `aexlo` がどの異常をどこまで背負い、どの境界でどう振る舞うかを定めます。
Rust 埋め込み（`aexlo` クレート）と C ABI 埋め込み（将来の `aexlo-capi`）の両方を対象とします。

- [1. 責務の境界](#1-責務の境界)
- [2. 想定されるクラッシュパターン](#2-想定されるクラッシュパターン)
- [3. コールバック内 panic の伝播（`resume_unwind`）](#3-コールバック内-panic-の伝播resume_unwind)
- [4. 異常後のインスタンス状態（Poisoning）](#4-異常後のインスタンス状態poisoning)
- [5. 埋め込み経路ごとの契約](#5-埋め込み経路ごとの契約)
- [6. ワーカープロセス分離を使う場合の指針](#6-ワーカープロセス分離を使う場合の指針)
- [7. 採らなかった案](#7-採らなかった案)

## 1. 責務の境界

`aexlo` は純 Rust で実装されたインプロセスの PF ランタイムに徹します。
クラッシュ保護における責務は次の2つに明確に切り分けます。

### `aexlo` が背負うもの

- **FFI 境界の健全性（soundness）。**
  Rust の panic が `extern "C"` 境界を越えてプラグインや C 呼び出し元へ漏れることを絶対に防ぎます。
- **Unwind safety。**
  `aexlo` や `Host` の途中で panic が起きても、巻き戻しや `Drop` の過程で未定義動作（UB）、二重解放、double panic による abort を起こさない状態を保ちます。
- **防御的バリデーション。**
  プラグインから渡される不正な引数（null ポインタ、範囲外インデックス、未知ハンドル等）を拒否し、ロード済みプラグインバイナリをアンロードしないことで、ホスト側の不備によるクラッシュを未然に防ぎます。

### `aexlo` が背負わないもの

- **プラグイン自身の暴走からのインプロセス生存保証。**
  プラグインは同一アドレス空間で動くネイティブコードであり、segfault、メモリ破壊、未捕捉の C++ 例外、無限ループ（ハング）、バックグラウンドスレッドの異常を同一プロセス内で安全に隔離することはできません。
- **プロセス全体の設定変更。**
  シグナルハンドラの登録や Windows の `SetErrorMode` など、プロセス全体に影響する設定はライブラリ側で勝手に変更しません。
- **プロセス分離と Wine 実行のインフラ。**
  クラッシュ・ハング隔離や Linux 上の Wine 実行は、組み込み先アプリケーション（または CLI ツール）がワーカープロセスで担います。
  `aexlo` 本体を純 Rust に保つことで、アプリ側が Wine 向けワーカーをクロスビルドしやすい状態を維持します。

## 2. 想定されるクラッシュパターン

プラグイン、aexlo、組み込み先アプリケーション（`Host` / `Observer` / `RenderMonitor`）の3者が関わるため、異常は5パターンに分けて扱います。

| パターン | 発生源と内容 | インプロセスでの扱い | 保護手段 |
| --- | --- | --- | --- |
| **1. プラグインの segfault 等** | SIGSEGV / SIGBUS / ACCESS_VIOLATION、ヒープ破壊、スタック破壊、ハング | 捕捉しない（プロセス終了） | ワーカープロセスによる分離 |
| **2. プラグインの未捕捉例外** | C++ `throw` / Objective-C `@throw` 等が `EffectMain` から漏れる | 捕捉しない（`extern "C"` 境界で abort） | ワーカープロセスによる分離 |
| **3. aexlo 自身のコールバックバグ** | プラグイン → aexlo コールバック内での Rust panic | 入口で `catch_unwind` → 退避 → コマンド終了後に `resume_unwind` | FFI ガード + poisoning |
| **4. 埋め込み側コールバックのバグ** | aexlo → `Host` / `Observer` / `RenderMonitor` 内の Rust panic・C++ 例外 | Rust panic は 3 と同じ枠で `resume_unwind`。C ABI コールバックの C++ 例外は契約違反 | Rust は 3 と統一。C ABI は `noexcept` を契約化 |
| **5. aexlo 自身のランタイムバグ** | コマンド前後での aexlo 側 Rust panic | Rust 埋め込みは通常の panic、C ABI は全エクスポート関数で `catch_unwind` | unwind safety + C ABI ガード + poisoning |

## 3. コールバック内 panic の伝播（`resume_unwind`）

プラグインのコマンド実行中、コールスタックは次のサンドイッチ構造になります。

```text
呼び出し元（Rust アプリ / aexlo-capi）
  └─ aexlo: call_command_at()
       └─ [FFI 境界] ──→ プラグイン: EffectMain()
                            └─ [FFI 境界] ──→ aexlo コールバック（→ Host / Observer 等）
```

コールバック内で Rust の panic が起きた場合、そのまま C のフレームを越えて巻き戻すことは未定義動作（または即 abort）になるため、次の手順で安全に Rust 側へ運びます。

1. **コマンド実行コンテキストの登録。**
   `call_command_at` の開始時に、`CommandContext` へ panic 退避スロット（`Mutex<Option<Box<dyn Any + Send>>>` 等）を持たせ、RAII ガードで現在のスレッドの thread-local に登録します（コマンド終了・巻き戻し時に必ず復元します）。
2. **全コールバック共通の `catch_unwind`。**
   すべての `extern "C"` コールバック入口を単一の共通ガードで包みます。
   - `effect_ref` を受け取るコールバックは `CommandContext` に直接退避します（プラグインが自前で起動した別スレッドから呼ばれても安全に記録できます）。
   - `effect_ref` を受け取らないコールバック（`PF_ANSICallbacks`、`SPBasicSuite`、`AEGP_*` スイート等）は thread-local に登録された現在の `CommandContext` に退避します。コマンド外や紐づけられない別スレッドで起きた場合はエラーコードの返却のみにフォールバックします。
   - 最初に発生した panic のみを保持し、後続のコールバックで追加の panic が起きても上書きしません。
   - プラグインへはそのコールバック仕様に応じたエラー値（`PF_Err` なら `PF_Err_INTERNAL_STRUCT_DAMAGED`、`sprintf` なら `-1` など）を即座に返し、C のフレームを通常通りに抜けさせます。
3. **コマンド終了後の `resume_unwind`。**
   `EffectMain` から Rust 側へ制御が戻った直後に、退避された panic があれば：
   - インスタンスを poisoned 状態にします（[4. 異常後のインスタンス状態](#4-異常後のインスタンス状態poisoning)）。
   - `!std::thread::panicking()` を確認したうえで `std::panic::resume_unwind(payload)` を呼び、元の panic として巻き戻しを再開します。
   - すでに巻き戻し中（例：`Drop` の実行中）であれば double panic による abort を避けるため `resume_unwind` は呼ばず、エラーとして終了します。

この仕組みにより、以下が一貫して成り立ちます。

- `PF_InteractCallbacks` でも `AEGP_*` スイートでも、コールバック経由の panic が漏れなく同じ扱いになる。
- プラグインが `PF_Err_INTERNAL_STRUCT_DAMAGED` を無視して `PF_Err_NONE` を返しても、panic が握りつぶされない。
- Rust 埋め込みでは元の panic hook（ファイル・行番号・メッセージ）を二重発火させずに通常の Rust panic として呼び出し元へ届く。
- C ABI 埋め込みでは、外側のエクスポート関数の `catch_unwind` がそのまま受け止めてエラーコード＋メッセージに変換できる。

## 4. 異常後のインスタンス状態（Poisoning）

コマンド実行中にコールバックが panic した場合、プラグイン側の `global_data` / `sequence_data` や aexlo 側のチェックアウト状態・パラメータ変更状態が不整合なまま残っている可能性があります。

- `PluginInstance`（内部の `InstanceCore`）は **poisoned** フラグを持ちます。
- コールバック内での panic を検知した時点でインスタンスを poisoned にします（`resume_unwind` を呼ぶより前にフラグを立てます）。
- poisoned なインスタンスの振る舞い：
  - 以降のプラグインコマンド実行はすべて拒否し、`PluginRuntimeError::Poisoned`（仮称）を返します。
  - `Drop` 時も `PF_Cmd_GLOBAL_SETDOWN` や `PF_Cmd_SEQUENCE_SETDOWN` などのプラグイン呼び出しをスキップします。壊れた状態のプラグインを `Drop` で再度呼び出すことによる segfault や double panic を防ぐためです。
  - aexlo 自身が所有している Rust 側のメモリ・ハンドル管理領域は通常通り安全に解放します。

## 5. 埋め込み経路ごとの契約

### Rust 埋め込み（`aexlo` クレート）

- **panic の伝播。**
  aexlo ランタイム本体、aexlo コールバック、および `Host` / `Observer` / `RenderMonitor` のバグによる Rust panic は、通常の Rust panic として呼び出し元へ伝播します。呼び出し元は通常の Rust の仕組み（スレッド境界、`catch_unwind`、panic hook）で扱えます。
- **Unwind safety。**
  `PreparedRender<'_>` や `PluginInstance` を含むすべての公開型は、メソッド途中で panic しても `Drop` が安全に完了することを保証します。
- **`panic = "abort"` に関する前提。**
  埋め込み先バイナリが `panic = "abort"` でビルドされている場合、`catch_unwind` は機能せず、コールバック内の panic でも即座にプロセスが終了します。コールバック保護や C ABI でのエラー変換を有効にするには `panic = "unwind"` が必要です。

### C ABI 埋め込み（将来の `aexlo-capi`）

- **全エクスポート関数のガード。**
  `destroy` / `free` 系を含め、すべての `extern "C"` エクスポート関数を `catch_unwind` で包みます。Rust の panic は決して C 側へ漏らさず、専用ステータスコード（例：`AEXLO_ERR_PANIC`）を返し、詳細メッセージを thread-local のエラー領域へ記録します。
- **panic 後のハンドル。**
  C API 経由の呼び出しで panic が捕捉された場合、そのインスタンスハンドルは poisoned として扱い、以降の操作は拒否し、解放（`destroy` / `free`）のみを安全に受け付けます。
- **C 側コールバックの契約。**
  組み込み先が C ABI 経由で渡す `Host` 等の関数ポインタは、C++ 例外や構造化例外を送出してはなりません（C++ では `noexcept` を必須とします）。C コールバックから例外が漏れた場合の挙動は未定義（abort）です。
- **ビルド設定。**
  `aexlo-capi` の `cdylib` / `staticlib` は `panic = "unwind"` を前提とします。

## 6. ワーカープロセス分離を使う場合の指針

プラグインの segfault、未捕捉の C++ 例外、ハング、アンロード不可に伴うメモリ蓄積から本体アプリケーションを守る場合や、Linux から Wine 経由で Windows プラグインを動かす場合は、組み込み先アプリケーションがワーカープロセスを立て、その内側で `aexlo`（または `aexlo-capi`）を動かします。

- **ワーカー側（`main`）の責務：**
  - Windows / Wine 環境ではクラッシュダイアログ（WER / `winedbg`）を抑止し、プラグインがクラッシュしたらハングせず即座にワーカーが終了するようにする（例：`SetErrorMode`）。
  - 親プロセス側でワーカーの異常終了とタイムアウトを検知し、必要に応じて再起動する。
  - 隔離粒度（1プラグイン1ワーカーか、常駐ワーカーに複数インスタンスを同居させるか）をアプリの要件に合わせて選ぶ。
- **`aexlo` が提供する診断の足がかり：**
  - `Observer` を通じて直前に実行していたコマンドやスイート呼び出しを記録できるため、ワーカーが落ちた際の原因特定に使える。
  - `aexlo-capi` が `AEXLO_ERR_PANIC` を返すため、アプリ側は「プラグインによるワーカー異常終了」と「aexlo / Host 側の panic」を切り分けて記録できる。

## 7. 採らなかった案

| 案 | 採らなかった理由 |
| --- | --- |
| POSIX シグナルハンドラ（`sigsetjmp` / `siglongjmp`）や Windows SEH で segfault を捕捉して復帰する | メモリ破壊・ヒープ破損・ロック残留・デストラクタ未実行のまま実行を継続することになり安全に復旧できない。またライブラリがプロセス全体のシグナルハンドラを奪うと、埋め込み先アプリのクラッシュレポータ等と衝突する |
| 薄い C++ シム（`seh_call.cpp` / `try-catch`）でプラグインの未捕捉 C++ 例外をインプロセス捕捉する | AE SDK の契約上、`EffectMain` から例外を漏らさないのはプラグインの責務。捕捉してもプラグイン内部状態は信用できず、さらに `cc` とプラットフォーム別 C++ ランタイムへの依存が増えてクロスビルド（Wine 向けワーカー含む）が複雑になる。プラグイン側の異常終了はワーカープロセス分離に一本化する |
| `aexlo` 本体（または必須ブリッジ）にプロセス分離・Wine IPC を組み込む | `Host` トレイト（任意時刻の `frame()`、`param_value()`、AEGP 問い合わせ）を汎用 IPC で包むと、アプリ独自のキャッシュやモデルと二重管理になる。ワーカーはアプリ側（または必要に応じて別クレート）が持つ方が `aexlo` コアを小さく保てる |
| コールバック内 panic を `PF_Err_INTERNAL_STRUCT_DAMAGED` の返却だけで握りつぶす | `Host` や aexlo のバグが静かに消え、さらにエラーコードを無視するプラグインによって完全に隠蔽される。コマンド終了後の `resume_unwind` なら Rust 埋め込みと C ABI 埋め込みの両方で一貫して表面化できる |
| `effect_ref` を持つコールバックだけ `resume_unwind` し、持たないコールバックはエラー返却のみにする | `AEGP_*` スイートなど `Host` を呼ぶコールバックの多くは `effect_ref` を取らないため、呼び出し経路によって `Host` の panic が伝播したり握りつぶされたりする不整合が生じる。`call_command_at` の小さな RAII ガードで thread-local に紐づける方が契約が一貫する |
| コールバック内 panic 後も `PluginInstance` の再利用や `Drop` 時の setdown を続行する | 中途半端な状態のままプラグインを再呼び出しすると、二次的な segfault や double panic（即 abort）を誘発しやすい。poisoned にして以後の呼び出しと setdown を止める方が安全 |
