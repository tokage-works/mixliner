# rekordbox の再生履歴について分かっていること

rekordbox 7.2 の実 DB のコピーで確認した（2026-11-01〜02、姉妹プロジェクト Now Playing の作業中）。確認していないものは「検証が必要な仮説」に分けている。

## DB の場所と開き方

- Windows：`%APPDATA%\Pioneer\rekordbox\master.db`（WAL モード。rekordbox の起動中は `master.db-wal` がある）
- SQLCipher 4 で暗号化されている。`PRAGMA key='<64 桁の 16 進>'` だけで開ける（cipher や legacy の PRAGMA は不要。Python の `sqlcipher3-wheels` で確認した）。
- このツールで開くのは `src-tauri/src/rb/db.rs` の `open_database` だけ。読み取り専用の URI（`file:...?mode=ro`）で開き、ロックを 5 秒まで待ち、`PRAGMA key` を送る。渡すのは、鍵とファイルの先頭 16 バイト（塩）から PBKDF2-HMAC-SHA512 を 256,000 回まわして導いた 32 バイトの raw key（`x'<64 桁の 16 進>'`）。SQLCipher が開くたびに行う計算と同じもので、2 回目からは計算を省ける（`rb/kdf.rs`）。開けた後、`PRAGMA cache_size` で、この接続が持つキャッシュを 8 MB にする（メモリだけの設定）。
- 不正な UTF-8 を含む行がある。文字列は不正な部分を置き換えて読む（`src-tauri/src/rb/normalize.rs`）。
- `-wal` があれば、読み取り専用で開閉しても `master.db` と `-wal` は変わらない。WAL にしかない最新行も読める。
- `-wal` がないときに `mode=ro` だけで開くと `-wal` と `-shm` が作られて残る。
- `-wal` がないときは `mode=ro&immutable=1` で開けば、ファイルを作らずに読める（2026-11-07、架空の暗号化 DB で確認。実 DB では未確認）。鍵が違うときは同じく `SQLITE_NOTADB` になる。
  - rekordbox は終了時に WAL を本体へ書き戻して `-wal` を消すと見られる（SQLite の通常の動き。実 DB では未確認）。そのため `-wal` がなければ本体だけで最新の内容になる。
- 鍵が違うと `sqlite_errorname` が `SQLITE_NOTADB` になる。
- 開く処理は約 100 ms。変更検知のたびに開いて、読んで、閉じる。

## 鍵

自動で取得できる（ユーザーに入力を求めない方針）。順に試し、実 DB で開けた鍵だけを使う。

1. 保存済みの鍵（DPAPI で暗号化）
2. `rekordboxAgent/storage/options.json` の `dp` を Blowfish で復号（rekordbox 7.2 では失敗する）
3. 公開 URL から 64 桁の 16 進を抜き出して検証（このリポジトリの `resources/default-key-sources.json`。commit 固定の URL を使う）
4. 1〜3 で開けないときだけ、設定の画面で手で入力する

## djmdSongHistory（1 回の再生が 1 行）

列：`ID`, `HistoryID`, `ContentID`, `TrackNo`, `UUID`, `rb_data_status`, `rb_local_data_status`, `rb_local_deleted`, `rb_local_synced`, `usn`, `rb_local_usn`, `created_at`, `updated_at`

- `created_at` と `updated_at` は `2026-11-01 03:27:19.630 +00:00` 形式。全行が UTC で、ミリ秒まである。
- `ID` は UUID 形式の文字列。
- `HistoryID` で `djmdHistory` につながる（大半が対応する。対応しない行もある）。
- `TrackNo` は履歴プレイリスト内の順番と見られる（ない行もある）。
- `rb_local_deleted = 1` の行は、履歴から削除されたもの。無視する。
- rowid には欠番があり、物理削除が起きている。
- **rowid の順と `created_at` の順が逆転する行が数十件ある。** 並べ替えは `created_at` で行う。
- `updated_at` が `created_at` と異なる行が数千件ある。何が更新されたのかは不明。
- 同じ `HistoryID` 内の記録の間隔は、60〜600 秒がほとんどで、60 秒未満と 600 秒超も少数ある。60 秒未満は、曲をすぐ切り替えたか、デッキへの読み込み直しの可能性がある（未確認）。

## djmdHistory（履歴プレイリスト。千件以上）

列：`ID`, `Seq`, `Name`, `Attribute`, `ParentID`, `DateCreated`, `UUID`, `rb_data_status`, `rb_local_data_status`, `rb_local_deleted`, `rb_local_synced`, `usn`, `rb_local_usn`, `created_at`, `updated_at`

- `ParentID` に `root` があり、親子の階層になっている。`Name` は数字だけ（1、2、4 桁）なので、年 → 月 → 日の階層と見られる（未確認）。
- `Attribute` はフォルダとプレイリストの区別と見られる（未確認）。
- `DateCreated` は `2026-11-01 12:34:56` 形式で、タイムゾーンがない。UTC かローカル時刻かは未確認。
- 1 つのプレイリストあたりの曲数は 1 曲のものから数百曲のものまである。

## 曲の情報（djmdContent ほか）

- `djmdContent`：`Title`, `ArtistID`, `AlbumID`, `GenreID`, `LabelID`, `KeyID`, `BPM`（×100 の整数）, `Length`, `ImagePath`, `FolderPath`
- `djmdArtist` / `djmdAlbum` / `djmdGenre` / `djmdLabel`：`Name`。`djmdKey`：`ScaleName`
- `djmdContent` に対応しない履歴行がある。行ごとに引き、なければ `null` にする。
- `Title` などが `$A7:v1:…` 形式の曲は Spotify の曲。`FolderPath` が `spotify:track:<22 桁の ID>`。この値を曲名として出さない。`$A7:` は復号しない（鍵がなく、復号できない）。Now Playing は Spotify の oEmbed と Web API で補っている。
- 不正な UTF-8 を含む曲名がありうる（不正な部分を置き換えて読む）。

### 2026-11-08 に実 DB のコピーで確かめたこと（数万曲のライブラリ）

- `djmdKey.ScaleName` は、Alphanumeric（`1A`〜`12B`）と Classic が**混ざっている**（Classic は少数）。
  - Classic の綴り：`Abm`, `Ebm`, `Bbm`, `Fm`, `Cm`, `Gm`, `Dm`, `Am`, `Em`, `Bm`, `F#m`, `Dbm`, `B`, `F#`, `Db`, `Ab`, `Eb`, `Bb`, `F`, `C`, `G`, `D`, `A`, `E`
  - そのため、表示する側で両方を読み、どちらの表記にも変換する（`src-tauri/src/keys.rs`）。
- `Rating`：0〜5 の整数（0 が最多）。NULL もある。
- `ReleaseYear`：整数。0 は値なし。
- `DJPlayCount`：整数。
- `Commnt`：文字列（空でない曲が多数ある）。
- `RemixerID` / `ComposerID` / `OrgArtistID`：`djmdArtist.ID` につながる。
- マイタグ：
  - `djmdMyTag`（`ID`, `Seq`, `Name`, `Attribute`, `ParentID`）は 2 段の階層。`ParentID='root'` かつ `Attribute=1` がグループ（Genre、Components、Situation など）で、その子がタグ。
  - `djmdSongMyTag`（`MyTagID`, `ContentID`）で曲とつながる。
  - **`rb_local_deleted=1` の行が多い**（数万行）。除かないと、同じタグが何度も出る。`djmdMyTag` にも削除済みの行がある。
  - rekordbox の一覧の「Peak / Chill / …」は、グループの `Seq`、タグの `Seq` の順に並べたものと一致する。

### 2026-12-20 に実 DB のコピーで確かめたこと（登録日）

- rekordbox のコレクションの「追加日」は `djmdContent.StockDate`。`YYYY-MM-DD` の文字列で、NULL の曲もある（5 万曲のうち約 2 千曲）。
- 似た列の `DateCreated`（`YYYY-MM-DD`。空の曲もある）は、ほとんどの曲で `StockDate` と同じだが、1 日ずれる曲がある。画面の「追加日」と合ったのは `StockDate` だった（ずれる 2 曲で確かめた）。
- `djmdContent.created_at`（UTC）は行を作った時刻。日付は `StockDate` と合わないことがあるので使わない。

## 再生時間設定（playedTime）

- `%APPDATA%\Pioneer\rekordbox6\rekordbox3.settings` の `<VALUE name="playedTime" val="15"/>`。
- rekordbox の「設定 > 詳細 > ブラウズ > 再生時間設定」の値と一致した（15 秒）。
- 値を変えて書き換わることは確かめていない。

## 検証が必要な仮説

1. **再生開始時刻 = `created_at` − `playedTime`。** rekordbox が、何を起点に何秒数えて行を追加するかは未確認。
   - 確認すること：
     - 再生開始からの秒数か、デッキに読み込んでからの秒数か
     - 一時停止やキューへの戻りでリセットされるか
     - 同じ曲を 2 台のデッキで鳴らすとどうなるか
   - 確認方法：録音しながら曲を再生し、波形上の開始位置と `created_at` を比べる。`playedTime` を 2 種類以上で試す。
2. `djmdHistory` の階層（年 → 月 → 日）と `Attribute` の意味。
3. `DateCreated` のタイムゾーン。
4. `updated_at` が変わる操作。
5. 60 秒未満で記録される行の正体（読み込み直し、すぐ切り替えた曲）。
6. ~~`djmdContent.Rating` の値の範囲~~：0〜5 の整数だった（2026-11-08）。
