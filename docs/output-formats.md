# 出力形式の調査メモ

2026-11-02 の調査をもとに実装した。各サービスの条件は公式の文書では確認できておらず、第三者の情報。実際のサービスにアップロードしての確認はしていない。

## Mixcloud（CUE）

Mixcloud にアップロードする録音と一緒に使う CUE シートを出す。形は、Mixcloud 向けの一般的な .cue と同じ。

```
REM DATE 2026-01-01 09:00 PM
REM RECORDED_BY "rekordbox-setlist-recorder"
TITLE "<タイトル>"
PERFORMER "<DJ 名>"
FILE "<タイトル>.wav" WAVE
	TRACK 01 AUDIO
		TITLE "<曲名>"
		PERFORMER "<アーティスト>"
		INDEX 01 MM:SS:00
```

- UTF-8（BOM なし）、改行は LF、インデントはタブ、最後は改行で終わる。
- `REM DATE`：基準の曲の開始時刻を、設定の時刻帯の現地時刻で `YYYY-MM-DD HH:MM AM/PM`（12 時間制）にする。
- `TITLE`：出力時のタイトル。なければ `Setlist YYYY-MM-DD`（先頭の曲の現地日付）。
- `PERFORMER`（先頭）：設定の DJ 名。
- `FILE`：`<タイトル>.wav`。ファイル名に使えない `\ / : * ? " < > |` は `_` にする。
- 値の中の `"` は `'` にする（CUE にエスケープがないため）。改行は空白にする。
- `INDEX`：基準の曲からの経過時間を切り捨てて `分:秒:00` にする。分は 60 以上でもそのまま（89:09:00、100 分以上は 3 桁）。
- 基準より前に始まった曲は除き、警告を出す。TRACK 番号は残った曲で 01 から振る。
- 99 曲を超えると警告を出す。番号はそのまま 3 桁で出す。

以前の版にあった Mixcloud のテキストと sections JSON の出力は廃止した。参考として、Mixcloud の API の情報を残す（どれも公式の文書では未確認）。

- 現行のアップロード API は `sections` という配列で曲ごとの区切りを受け取るとされる。各要素は次のどちらか。
  - 曲：`artist`、`song`、`start_time`（秒の整数）
  - 区切り：`chapter`、`start_time`
- 編集の API は `sections` を丸ごと置き換える。追加するときも全件を送り直す。

出典：

- [aiomixcloud の使い方](https://aiomixcloud.readthedocs.io/en/latest/usage.html)
- [Mixcloud MCP server の upload_show](https://glama.ai/mcp/servers/djornii/mixcloud-mcp-server/tools/upload_show)

## YouTube のタイムスタンプ（チャプター）

概要欄に `0:00 曲名` の形で並べると、チャプターになる。チャプターとして認識される条件として、次が挙げられている。

- 最初は `0:00` から始める
- 3 つ以上ある
- 各区間が 10 秒以上ある
- 昇順に並ぶ
- 1 時間を超える動画は `H:MM:SS`

チャプターにしない単なるタイムスタンプ（コメント欄など）なら、これらの条件は要らない。

今の実装（`src-tauri/src/export/youtube.rs`）：

- 出力は 1 種類。チャプター用とそれ以外を選ぶ機能はない。
- 1 行は `経過時間 アーティスト - 曲名`（アーティストがなければ曲名だけ）。UTF-8、改行は LF、最後は改行で終わる。
- 経過時間は基準の曲からの時間を切り捨てる。1 時間以上の曲があれば、全行を `H:MM:SS` にする。
- 基準より前に始まった曲は除き、警告を出す。
- 上の条件に合わないとき（先頭が `0:00` でない、3 曲未満、間隔が 10 秒未満、昇順でない）は警告を出すだけで、出力は止めない。

出典：

- [How to Add Chapters to a YouTube Video（Storyblocks）](https://www.storyblocks.com/resources/tutorials/how-to-add-chapters-to-youtube-video)
- [YouTube – Adding Video Chapters（Dickinson College）](https://blogs.dickinson.edu/mediacenter/2026/01/12/youtube-adding-video-chapters/)
- [YouTube chapters requirements（AdaptlyPost）](https://adaptlypost.com/blog/youtube-chapters-requirements)

## その他

- **CSV / JSON**：実装済み（`src-tauri/src/export/tabular.rs`）。基準より前に始まった曲も除かず、`offset_sec` を負の値で出す。
  - CSV の列：`index`、`start_local`、`start_utc`、`created_at_utc`、`played_time_sec`、`offset_sec`、`title`、`artist`、`album`、`genre`、`bpm`、`key`、`song_history_id`、`content_id`、`history_id`、`spotify_track_id`。UTF-8（BOM つき）、改行は CRLF。
  - JSON：`meta`（`tool`、`tool_version`、`exported_at_utc`、`time_zone`、`played_time_sec`、`played_time_source`、`base_song_history_id`、`start_formula`、`dj_name`）と `tracks`。`tracks` の各要素は CSV と同じ項目に、`end_utc`（`start_utc` の次）、`encrypted_fields`、`track_no`、`length_seconds` を足したもの。UTF-8、最後は改行で終わる。
    - `meta.dj_name`：書き出すたびに画面の入力欄で入れる DJ 名（初期値は前に入れた値、まだなら設定の DJ 名）。前後の空白を除いて 200 文字まで。空なら `null`。
    - `tracks[].end_utc`：履歴上の次の曲（一覧で選んでいない曲も含む）の `start_utc`。一覧の最後の曲は `null`。
    - 2026-11-26 に `meta.dj_name` と `tracks[].end_utc` を足した。既存のキー、値、順番、書式は変えていない。
  - 時刻は `start_utc`、`end_utc`、`created_at_utc` が `YYYY-MM-DDTHH:MM:SS.mmmZ`、`start_local` が表示の時刻帯の時差つき。
  - `start_utc` と `end_utc` は `created_at − playedTime` の推定で、誤差は検証していない（`docs/rekordbox-history.md` の「検証が必要な仮説」の 1）。分かったらここに書き足す。
- **相対キュー**：専用の形式はない。基準の曲からの経過時間は、YouTube と Mixcloud CUE（どちらも基準より前の曲は除く）、CSV と JSON（負の値で出す）に入る。録音の開始を基準にする機能はない。
- **ランダムダンスの集計用形式**：上の JSON を使う（VRChat のダンス人数ログと時刻で突き合わせる別ツールが読む）。1 台の PC で複数の DJ が回すときは、DJ ごとに曲を選んで書き出し、`meta.dj_name` で分ける。
- **公開用の HTML セトリ**：実装済み（`src-tauri/src/export/html.rs`）。同梱のテンプレートは 4 種（`templates/setlist/`）。ユーザーのフォルダに置いて足したり差し替えたりできる。
