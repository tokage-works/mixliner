# 出力形式の調査メモ

2026-11-02 の調査をもとに実装した。各サービスの条件は、YouTube のチャプターを除いて公式の文書では確認できておらず、第三者の情報。実際のサービスにアップロードしての確認はしていない。

## Mixcloud（CUE）

Mixcloud にアップロードする録音と一緒に使う CUE シートを出す。形は、Mixcloud 向けの一般的な .cue と同じ。

```
REM DATE 2026-01-01 09:00 PM
REM RECORDED_BY "mixliner"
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
- `PERFORMER`（先頭）：DJ 名。セトリ編集・画像化から書き出すときは、その画面の入力欄の値。メイン画面からは設定の DJ 名（取り込んだデータの曲なら、書き出したときの DJ 名。無ければ設定の DJ 名）。
- `FILE`：`<タイトル>.wav`。`/ : * ? " < > |` は `_` にする（`\` は置き換えない）。
- 値の中の `"` は `'` にする（CUE にエスケープがないため）。改行は空白にする。
- `INDEX`：0:00 からの経過時間を切り捨てて `分:秒:00` にする。分は 60 以上でもそのまま（89:09:00、100 分以上は 3 桁）。
- 最初の曲が 0:00 より後に始まるときは、その曲の `INDEX 01` の前に `INDEX 00 00:00:00`（曲の前の間）を足して知らせる。ファイルの最初の INDEX は `00:00:00` という決まりのため（[Cue-Sheet Syntax](https://totalsonic.net/cuesheetsyntax.html)。CUE 一般の説明で、Mixcloud の条件は未確認）。
- 0:00 より前に始まった曲は除き、警告を出す。TRACK 番号は残った曲で 01 から振る。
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

チャプターにしない単なるタイムスタンプ（コメント欄など）なら、これらの条件は要らない（公式のヘルプにあるのは概要欄のチャプターの条件だけで、コメント欄の決まりは書かれていない）。

今の実装（`src-tauri/src/export/youtube.rs`）：

- 出力は 1 種類。チャプター用とそれ以外を選ぶ機能はない。
- 1 行は `経過時間 アーティスト - 曲名`（アーティストがなければ曲名だけ）。UTF-8、改行は LF、最後は改行で終わる。
- 経過時間は 0:00 からの時間を切り捨てる。1 時間以上の曲があれば、全行を `H:MM:SS` にする。
- 0:00 より前に始まった曲は除き、警告を出す。
- 最初の曲が 0:00 より後に始まるときは、先頭に `0:00 Intro` の行を足して知らせる（1 時間以上の曲があれば `0:00:00 Intro`）。この行もチャプターの 1 つに数える。
- 上の条件に合わないとき（3 つ未満、間隔が 10 秒未満、昇順でない）は警告を出すだけで、出力は止めない。

出典：

- [動画のチャプター（YouTube ヘルプ）](https://support.google.com/youtube/answer/9884579?hl=en)（0:00 から、3 つ以上、昇順、10 秒以上。2026-12-28 に確認）
- [How to Add Chapters to a YouTube Video（Storyblocks）](https://www.storyblocks.com/resources/tutorials/how-to-add-chapters-to-youtube-video)
- [YouTube – Adding Video Chapters（Dickinson College）](https://blogs.dickinson.edu/mediacenter/2026/01/12/youtube-adding-video-chapters/)
- [YouTube chapters requirements（AdaptlyPost）](https://adaptlypost.com/blog/youtube-chapters-requirements)

## データ一式（フォルダ）

左の一覧の右クリックで、1 か月分か 1 つの履歴の全曲を、1 つのフォルダに書き出す（`src-tauri/src/app/bundle.rs`）。別の PC で読み込んでセトリやセトリ画像を作り直すためのもの。取り込みはメニューの「ファイル」→「データを取り込む…」（`src-tauri/src/app/library.rs`。読むのは `src-tauri/src/app/imported.rs`）。

```
mixliner-data_2026-12/            月は mixliner-data_<YYYY-MM>、履歴は mixliner-data_<最初の曲の開始 YYYY-MM-DD_HHMM>（表示の時刻帯）
  data.json
  artwork/
    <SHA-256 の先頭 32 桁>.jpg|png
```

- フォルダは、選んだフォルダの中に新しく作る。同じ名前があれば `_2`、`_3`…を付け、上書きしない。途中で失敗したら、作ったフォルダを消す。`data.json` は最後に書く。
- `data.json`（UTF-8、インデント 2、最後は改行）：
  - `format`：`mixliner-data`。`format_version`：`1`（既存のキーの意味を変えたら上げる。キーを足すだけなら上げない）。
  - `meta`：`tool`、`tool_version`、`exported_at_utc`、`time_zone`、`played_time_sec`、`played_time_source`、`start_formula`、`dj_name`（設定の DJ 名。空なら `null`）、`scope`（`{"kind":"month","month":"2026-12"}` か `{"kind":"session","history_id":…,"name":…}`）。
  - `sessions`：曲が入っている履歴プレイリスト。`history_id`（無い行のまとまりは `null`）、`name`、`track_count`（履歴全体の曲数。月で書き出したときは月の外の曲も数える）、`first_created_at_utc`、`last_created_at_utc`。
  - `tracks`（再生順）：`song_history_id`、`rowid`、`history_id`、`track_no`、`content_id`、`created_at_utc`、`start_utc`（`created_at − playedTime`）、`title`、`artist`、`album`、`genre`、`label`、`key`（DB の値のまま）、`bpm`、`length_seconds`、`spotify_track_id`、`encrypted_fields`、`rating`（0〜5）、`comment`、`release_year`、`play_count`、`date_added`（rekordbox の追加日。djmdContent.StockDate。YYYY-MM-DD。なければ null）、`remixer`、`composer`、`original_artist`、`my_tags`、`artwork`。
  - VirtualDJ と Traktor の ID にはそれぞれ `virtualdj:`、`traktor:` を付ける。`content_id` は曲の場所を小文字にして SHA-256 でハッシュ化した先頭 128 ビットから作り、場所は保存しない。同一曲の再登場は別の `song_history_id` を持つ。アートワークはない。
  - VirtualDJ の `created_at_utc` は `lastplaytime`、Traktor は `STARTDATE` と `STARTTIME` を PC の時刻帯で解釈した UTC。`length_seconds` は曲長。Traktor の `DURATION` は使わない。どちらも下記の補正秒数と出どころをメタ情報に残し、取り込み時に復元する。
  - Serato の履歴では、`meta.played_time_source` が `serato_load`。ID は `serato:` で始まる。`content_id` は曲の場所から作ったハッシュで、場所そのものは入れない。`date_added` は Serato の `time_added` の日付（表示の時刻帯）。`track_no`、`original_artist`、`my_tags`、`artwork` は無い。
  - `tracks[].artwork`：フォルダからの相対パス（`artwork/<名前>`）。画像が無い、読めない曲は `null`。
- アートワークは、HTML セトリと同じ確認（share の中、jpg と png、2 MiB 以下）を通ったものだけを写す。名前は中身のハッシュなので、同じ画像は 1 つのファイルになり、別の書き出しと混ぜても名前がぶつからない。読めなかった曲があれば、画面に曲数を出す。
- 元の画像のパス（`ImagePath`）と鍵は書かない。
- 取り込み：`userData/library/<フォルダ名>/` に、`data.json` をバイト単位でそのまま写し、アートワークは `tracks[].artwork` が `artwork/<名前>.jpg|png` の形で、下の確認を通るものだけを写す。同じ `data.json`（SHA-256）を取り込み済みなら写さない。写す間は `library/.importing-<名前>/` に書き、すべて書けてから名前を変える（途中で終わったものは一覧に出ず、次の取り込みの前に消す）。
- 読み込み：`format` が `mixliner-data` でも改名前の `rekordbox-setlist-recorder-data` でもない、`format_version` がこの版より新しい、`meta.played_time_sec`（0〜9999 の整数）か `tracks` が無いものは読まない。`data.json` は 64 MiB まで、UTF-8。
  - 曲は `song_history_id` と `created_at_utc`（RFC 3339）が読めるものだけを取る（ID が重なれば後のものを除く）。ほかの項目は、型が違えば無いものとみなす。
  - 開始時刻は `created_at_utc − meta.played_time_sec`（`start_utc` は読まない）。履歴は `tracks` から作り直し、`sessions` からは名前だけを使う。
  - `tracks[].artwork` はフォルダの中の画像だけを読む（フォルダの外を指すもの、jpg と png 以外、2 MiB を超えるものは画像なし）。

## 曲名・アーティスト・アルバム（Ctrl+C）

メイン画面の Ctrl+C でコピーする（`src-tauri/src/export/tracklist.rs`。形式の id は `tracklist`）。画面にはコピーだけを出し、ファイルの保存は出さない。

- 1 曲 1 行、再生順。`曲名<タブ>アーティスト<タブ>アルバム`。見出しの行は無い。
- 改行は LF。最後の改行は付けない（1 曲だけを検索欄やチャットに貼っても、余計な改行が入らない）。
- 無い項目は空にし、タブは残す。曲名が読めない Spotify の曲は `(Spotify) <ID>`（一覧と同じ）。
- 値の中のタブと改行は空白にする。引用符では囲まない。
- 時刻を出さないので、基準（0:00）より前に始まった曲も除かない。

## よく掛けた曲のテキスト

Rewind のウィンドウの「よく掛けた曲」のタブにある「テキストをコピー」で作る（`src-tauri/src/ranking.rs` の `ranking_text`）。改行は LF。複数のソフトを選んだときは、ソフト間で同じ曲をまとめた順位とセット数を使う。ソフト名や曲のファイルの場所は入れない。

```text
直近 1 年によく掛けた曲 Top 3
（2025/12/20〜2026/12/20）
1. Kite & Compass - Paper Planets（6 セット）
1. Nova Parcel - Glass Garden (Extended Mix)（6 セット）
3. Aster Field - Afterglow Machine（4 セット）
```

- 1 行目は見出しと件数。年のときは `2025 年によく掛けた曲 Top 10` で、2 行目の期間は出さない。
- 件数は、件数の欄（10／20／30）と曲の数の少ないほう。同じ順位が件数の境目をまたいでも、件数で切る。
- 曲は `順位. アーティスト - 曲名（セット数 セット）`。アーティストが無ければ曲名だけ、曲名が読めない Spotify の曲は `(Spotify) <ID>`（一覧と同じ）。
- 掛けた曲が無いときは、見出しの次の行に `掛けた曲はありません`。

## その他

- **CSV / JSON**：実装済み（`src-tauri/src/export/tabular.rs`）。0:00 より前に始まった曲も除かず、`offset_sec` を負の値で出す。
  - CSV の列：`index`、`start_local`、`start_utc`、`created_at_utc`、`played_time_sec`、`offset_sec`、`title`、`artist`、`album`、`genre`、`bpm`、`key`、`song_history_id`、`content_id`、`history_id`、`spotify_track_id`。UTF-8（BOM つき）、改行は CRLF。
  - JSON：`meta`（`tool`、`tool_version`、`exported_at_utc`、`time_zone`、`played_time_sec`、`played_time_source`、`base_song_history_id`、`start_formula`、`dj_name`）と `tracks`。`tracks` の各要素は CSV と同じ項目に、`end_utc`（`start_utc` の次）、`encrypted_fields`、`track_no`、`length_seconds` を足したもの。UTF-8、最後は改行で終わる。
    - VirtualDJ では `meta.played_time_source` は `virtualdj_settings`（設定）、`virtualdj_manual`（手動）、`virtualdj_default`（初期値 45 秒を仮定）。Traktor では `traktor_settings`、`traktor_manual`、`traktor_default`（同 10 秒）。データ一式でも同じ `played_time_source` を使う。CSV の `played_time_sec` と同梱 HTML の `<meta name="mixliner:played-time">` は補正の秒数だけを記録する。
    - 既存の `meta.played_time_source`：`settings_file`（rekordbox の設定）、`manual`（手動）、`fallback`（読めないため 0 秒）、`serato_load`（Serato の履歴。時刻は曲をデッキに読み込んだ時刻で、`played_time_sec` は 0）。
    - `meta.dj_name`：書き出すたびに画面の入力欄で入れる DJ 名（初期値は前に入れた値、まだなら設定の DJ 名）。前後の空白を除いて 200 文字まで。空なら `null`。
    - `tracks[].end_utc`：履歴上の次の曲（一覧で選んでいない曲も含む）の `start_utc`。一覧の最後の曲は `null`。
    - 2026-11-26 に `meta.dj_name` と `tracks[].end_utc` を足した。既存のキー、値、順番、書式は変えていない。
  - 時刻は `start_utc`、`end_utc`、`created_at_utc` が `YYYY-MM-DDTHH:MM:SS.mmmZ`、`start_local` が表示の時刻帯の時差つき。
  - `start_utc` と `end_utc` は `created_at − playedTime` の推定で、誤差は検証していない（`docs/rekordbox-history.md` の「検証が必要な仮説」の 1）。分かったらここに書き足す。
- **相対キュー**：専用の形式はない。経過時間は、YouTube と Mixcloud CUE（どちらも 0:00 より前の曲は除く）、CSV と JSON（負の値で出す）に入る。
  - 0:00 は基準の曲の開始。セトリ編集・画像化で基準の曲の経過を 0:10 などにすると、その分だけ前が 0:00 になり、すべての形式の経過に入る。`start_utc`、`start_local`、`created_at_utc`、CUE の `REM DATE` は変わらない。
  - 録音ファイルの開始を自動で基準にする機能はない。
- **ランダムダンスの集計用形式**：上の JSON を使う（VRChat のダンス人数ログと時刻で突き合わせる別ツールが読む）。1 台の PC で複数の DJ が回すときは、DJ ごとに曲を選んで書き出し、`meta.dj_name` で分ける。
- **公開用の HTML セトリ**：実装済み（`src-tauri/src/export/html.rs`）。同梱のテンプレートは 59 種（`templates/setlist/`。一覧は `docs/usage.md`、由来と色は `docs/DESIGN.md`）。ユーザーのフォルダに置いて足したり差し替えたりできる。
