# Serato の再生履歴について分かっていること

Serato DJ Lite 5.2.0（Windows、DJ 機材なし）で曲を掛けながら、DB のコピーを読んで確かめた（2026-12-30）。Mixliner は `src-tauri/src/serato.rs` で読む（決めたことは `docs/requirements.md` の決定事項 25）。

**要点：履歴の `start_time` は、再生を始めた時刻ではなく、曲をデッキに読み込んだ時刻。** 音が出た時刻は履歴に残らない。演奏中に DB を見張れば、再生回数が増えた時刻から分かる。

## DB の場所と開き方

- `%LOCALAPPDATA%\Serato\Library\master.sqlite`。暗号化されていない SQLite で、鍵は要らない。`PRAGMA user_version` は 203。
- WAL モード。起動中は `master.sqlite-wal` と `-shm` があり、履歴は演奏中から読める。普通に終了すると、どちらも消えた。
- 終了後の `master.sqlite` のコピーは `mode=ro&immutable=1` で読めた。rekordbox と同じ開き方（`rb/db.rs` の `open_database`）で読んでいる。
- 起動中に元のファイルを直接開くことは、まだ試していない（確認はすべてコピーで行った）。
- 独自の照合順序 `serato_asset_string_comparator` を使う索引がある。登録しないと `PRAGMA quick_check` は失敗するが、下の 2 つの表を ID でつないで読むだけなら要らない。
- 同じフォルダに `root.sqlite` と `spotify.sqlite` がある。履歴は `master.sqlite` にあった。
- 従来の履歴のフォルダ `<ミュージック>\_Serato_\History` は、演奏中も終了後も作られなかった。
- `%LOCALAPPDATA%\Serato` の `Streaming\Keystore` と `Serato DJ\user_tokens.json` には認証の情報があると見られる。開かない。

## history_session（1 回のセッションが 1 行）

使う列：`id`, `start_time`, `end_time`, `name`

- 時刻は UTC の UNIX 秒。`start_time` は最初の曲の `start_time` と同じだった。
- `end_time` は、開いている間は -1。終了したときに、その時刻が入った。
- `name` は `2026/12/30` の形の日付だった。

## history_entry（デッキへの読み込み 1 回が 1 行）

| 列 | 内容 |
|---|---|
| `session_id` | `history_session.id` |
| `asset_id` | `asset.id`。曲が消えると NULL になる定義（`ON DELETE SET NULL`） |
| `start_time` | デッキに読み込んだ時刻（UTC の UNIX 秒） |
| `end_time` | 同じデッキに次の曲を読み込んだ時刻か、Serato を終了した時刻。それまでは -1 |
| `deck` | デッキの番号（文字列） |
| `played` | 全 13 行で 1。2 秒で入れ替えた曲も 1 なので、掛けたかどうかの判定には使えない |
| `device` | 機材なしでは `Offline` |
| `app_name`, `app_version` | `Serato DJ Lite`、`5.2.0.646` |

- 選曲の途中で 2〜4 秒だけ読み込んだ曲も残る。終了しても整理されない。
- 曲を止めた時刻は残らない。
- 読み込み直さずにもう一度再生しても、行は増えない。

### 曲の情報

`history_entry` に、読み込んだ時点の写しが入る。

- `name`（曲名）, `artist`, `album`, `genre`, `label`, `remixer`, `composer`, `comments`：文字列。無ければ空文字。
- `bpm`：実数。解析の前に読み込むと NULL のまま残る。`asset.bpm` には後から値が入る。
- `key`：`Ebm`、`C#m` などの Classic と、`8A` などの Alphanumeric が混ざる。`C#` と `C#m` は rekordbox の綴り（`Db`、`Dbm`）と違う。
- `length_ms`：整数のミリ秒。`length_sec` は NULL だった。
- `year`：`2021` と `2023-06-18T12:00:00Z` の形がある。
- `rating`：0〜1 の実数か NULL（表の制約による。値の入った行は見ていない）。
- `time_added`：曲を追加した時刻（UTC の UNIX 秒）と見られる。
- `portable_id`：手元の曲は、ドライブ名のない相対パス。Spotify の曲は `streaming://spotify/<22 桁の ID>`。
- Spotify の曲も、曲名とアーティストを平文で読めた。

## 音が出た時刻（asset.dj_play_count）

フェーダーを上げて再生すると、`asset.dj_play_count` が 1 増え、`asset.time_modified` がその時刻になった。

| 試したこと | 操作した時刻（手元のメモ） | `time_modified` |
|---|---|---|
| フェーダーを上げたまま再生 | 0:38:42 頃 | 0:38:43 |
| 同上 | 0:41:14〜15 | 0:41:15 |
| フェーダーを下げて再生し、後から上げた | 再生 0:42:20、フェーダー 0:42:25 | 0:42:25 |
| 同上。上げる前に CUE を何度も叩いた。2 回目の再生 | 再生 0:45:06、フェーダー 0:45:12 | 0:45:12 |

- フェーダーを下げたままの再生や CUE では増えなかった。
- 同じ曲を読み込み直して掛けると、もう一度増えた（1 → 2）。
- 0:41:15 と 0:42:25 は、1 秒ごとに DB を読み、回数と時刻が同時に変わったことも確かめた。
- 0:35:50 頃に再生した曲だけ、`time_modified` が 0:36:07 で 17 秒ずれた。フェーダーを上げた時刻のメモがなく、理由は分からない。

**過去の履歴の開始時刻には使えない。** `asset` は曲ごとに 1 行なので、次に掛けると前の時刻は消える。`time_modified` は、読み込みなど再生以外でも変わる。

## 検証が必要なこと

1. Serato DJ Pro と DJ 機材でも、同じように記録されるか。
2. クロスフェーダーやゲインで音を出したときも、回数が増えるか。
3. 読み込み直さずに、止めてからもう一度掛けたときに、回数が増えるか。
4. 読み込んだまま掛けなかった曲と、掛けた曲を、過去の履歴だけで見分けられるか。
5. 異常終了したとき、`end_time` が -1 のまま残るか。
6. 起動中に元の DB を読み取り専用で開いて、Serato の動きに影響しないか。
7. 古い Serato の履歴（`_Serato_\History` のバイナリ）と、そこから更新したときに過去の履歴が `master.sqlite` へ移るか。
8. macOS での場所。
