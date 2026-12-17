<h2 id="hook-timing"><span class="inline-block">フックの</span><span class="inline-block">実行タイミング</span></h2>

コマンドを実行する直前に止めたい。回答を返す前にもう一度確認したい。そんなときはフックを使います。1 ターンの例で、メインエージェントが各フックを呼び出す順序を見てみましょう。

移動先 [session_start](#1-session_start) · [before_turn](#2-before_turn) · [before_step](#3-before_step) · [build_context](#4-build_context) · [before_tool_call](#5-before_tool_call) · [after_tool_call](#6-after_tool_call) · [after_step](#7-after_step) · [before_finish](#8-before_finish).

<h3 id="follow-one-turn">ターンを追う</h3>

<div id="hook-walkthrough">

1. **ターン開始**
   - [`session_start`](#1-session_start) · インスタンスごと
   - 入力を履歴に追加
   - [`before_turn`](#2-before_turn) · ターンごとに 1 回

2. **ステップ 1 · ツール実行**
   - [`before_step`](#3-before_step) · `ctx.index = 1`
   - [`build_context`](#4-build_context) → モデル
   - [`before_tool_call`](#5-before_tool_call) × 2
   - 並行実行

     <div class="hook-runs">
       <div><code>grep</code> <span>2 番目に完了</span></div>
       <div><code>file_read</code> <span>最初に完了</span></div>
     </div>

   - 保存順は `grep` → `file_read`
   - [`after_tool_call`](#6-after_tool_call) × 2
   - [`after_step`](#7-after_step) · `ctx.final = false`

3. **ステップ 2 · 下書きを確認**
   - [`before_step`](#3-before_step) · `ctx.index = 2`
   - [`build_context`](#4-build_context) → モデル
   - [`after_step`](#7-after_step) · `ctx.final = true`
   - [`before_finish`](#8-before_finish) → **continue**
   - 下書きを残し、根拠を確認。

4. **ステップ 3 · 回答を採用**
   - [`before_step`](#3-before_step) · `ctx.index = 3`
   - [`build_context`](#4-build_context) → モデル
   - [`after_step`](#7-after_step) · `ctx.final = true`
   - [`before_finish`](#8-before_finish) → **accept**
   - セッションを保存

</div>

<h3 id="try-a-hook">フックを試す</h3>

例を `.oven/plugins/<plugin-id>.js` に保存し、`/plugins reload` を実行して確認・承認します。各フックは一度だけ宣言します。ターン内で `ctx.turn.id`、`ctx.mode` とプラグイン固有の `ctx.turn.state` を共有します。

### 1. session_start

登録確認後、**新しいインスタンスごとに 1 回**実行します。会話の消去で新規作成し、圧縮では維持します。

<pre data-example="session_start"></pre>

### 2. before_turn

**入力が履歴に入った後**、ステップ 1 の前に実行します。指示はターン全体に適用されます。

<pre data-example="before_turn"></pre>

### 3. before_step

**各リクエストの前**に実行します。最初はツールを二つに限定し、以降は通常の権限を使います。

<pre data-example="before_step"></pre>

### 4. build_context

**すべての before_step の後**、モデル呼び出しの前です。両フックとも `instruction`、`tools`、`prefer_tools` を受け付けます。ツールは共通部分だけが残り、優先設定は権限を与えません。

<pre data-example="build_context"></pre>

### 5. before_tool_call

**各呼び出しを解決した後**、権限確認と承認の前です。JavaScript の条件で名前と引数を照合します。

<pre data-example="before_tool_call"></pre>

- `bash` は引数を問わずブロック。
- `file_write` で `path = "README.md"` ならブロック。
- `file_write` で `path = "./README.md"` の場合や `file_edit` は通常の確認に進みます。文字列が完全一致する場合のみ対象です。

`null` または `{block = false}` を返すと確認を続けます。どのプラグインも拒否できます。不正な JSON や不明なツールはフックの前に失敗する場合があります。

### 6. after_tool_call

**全結果を記録後**、要求順に呼び出しごとに一度実行します。結果は `success`、`failed`、`rejected`、`cancelled` です。

<pre data-example="after_tool_call"></pre>

### 7. after_step

**ツールの結果を観測後**、ステップ終了前です。ツールを呼ばない応答は `ctx.final = true` ですが、まだレビューを待ちます。

<pre data-example="after_step"></pre>

### 8. before_finish

**after_step の後**、下書きごとに一度実行します。追加確認を一度要求して次の下書きを採用します。

<pre data-example="before_finish"></pre>

- `null` で**採用**。
- **続行**には次回の空でない指示が必要です。複数の要求は予算内で 1 ステップにまとめます。
- `{action = "abort", reason = "Missing evidence"}` で**中止**します。続行より優先し、下書きを破棄します。

<details>
<summary>コールバックの順序、状態、エラー</summary>

- 有効な組み込みコマンド、外部プラグインの ID 順に実行します。通常の入力でもフックは動作します。
- コンテキストはコピーです。ターンのフラグは `ctx.turn.state`、インスタンスのフラグは `ctx.session.state` に保存します。`before_tool_call` で `ctx.index` が必要なら `before_step` で保存します。
- 権限があれば `after_tool_call`、`after_step`、`before_finish` のみワークスペースの読み取りを要求できます。読み取りと制御は別プラグインにします。委任された読み取りで観測なしに制御が動くことがあります。
- 各コールバックは 2 秒以内です。`session_start` のエラーで有効化を中止し、リクエストフックのエラーでターンを停止します。`before_tool_call` のエラーや不正な判定では呼び出しを拒否します。
- 観測の戻り値は無視します。観測、`before_turn`、外部 `before_finish` のエラーは記録します。組み込みコマンド自体の終了エラーは処理を停止します。
- 失敗や中止で残りのフックを飛ばすことがあります。レビュー中の中止では下書きを破棄します。

</details>
