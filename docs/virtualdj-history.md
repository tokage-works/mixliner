# VirtualDJ の再生履歴について分かっていること

VirtualDJ 8.5（Windows、DDJ-800 を ASIO で接続）で曲を手でつなぎながら、履歴のファイルを 0.5 秒ごとに読んで確かめた（2026-12-30）。Mixliner はこの形式の履歴を読み込む。

**要点：履歴の `lastplaytime` から `historyDelay`（45 秒）を引くと、音が出始めた時刻になる。** 再生ボタンを押した時刻ではない。

## ファイルの場所

| ファイル | 内容 |
|---|---|
| `%LOCALAPPDATA%\VirtualDJ\History\<YYYY-MM-DD>.m3u` | 履歴。1 曲ごとに追記される |
| `%LOCALAPPDATA%\VirtualDJ\History\tracklist.txt` | 人が読むための一覧。時刻は分まで |
| `%LOCALAPPDATA%\VirtualDJ\settings.xml` | 設定。`historyDelay` がある |
| `D:\VirtualDJ\database.xml` | 曲の情報（32,975 曲で約 18 MB） |

- どれも暗号化されていない。
- `%LOCALAPPDATA%\VirtualDJ` の場所は、レジストリの `HKCU\Software\VirtualDJ` の `HomeFolder` にも入っていた。
- `database.xml` は `%LOCALAPPDATA%\VirtualDJ` には無く、曲のある D ドライブの直下にあった。ドライブごとに作られると見られる。
- 起動中でも、共有をすべて許して（`FileShare` の `ReadWrite` と `Delete`）開けば、履歴も `database.xml` も読めた。
- 同じフォルダの `license.dat` はライセンスの情報と見られる。開かない。

## 履歴（.m3u）

1 曲が 2 行で、`#EXTVDJ:` の行の次にファイルの場所が続く。

```
#EXTVDJ:<time>18:17</time><lastplaytime>1798622265</lastplaytime><filesize>8369730</filesize><artist>アーティスト</artist><title>曲名(だれか Remix)</title><remix>だれか Remix</remix><songlength>234.832</songlength>
D:\Music\曲名.m4a
```

| 項目 | 内容 |
|---|---|
| `time` | 記録した時刻。PC の時刻帯で、分まで |
| `lastplaytime` | 記録した時刻（UTC の UNIX 秒）。ファイルの更新時刻と秒まで同じ |
| `filesize` | 曲のファイルの大きさ（バイト） |
| `artist`, `title` | アーティストと曲名 |
| `remix` | 9 曲のうち 3 曲にだけあった。同じ文字が `title` にも入っているので、つなげると重複する |
| `songlength` | 曲長（秒。小数 3 桁） |

- UTF-8、BOM なし、改行は CRLF。`tracklist.txt` は BOM 付き。
- XML ではない。`&` は `&amp;` にならず、そのまま入る。
- 記録は再生中に書かれる。VirtualDJ を終了しても、ファイルは変わらなかった。
- アルバム、キー、BPM、デッキの番号、止めた時刻、セッションの区切りは入らない。

## 音が出始めた時刻

`settings.xml` の `<historyDelay>` は、入れたばかりの状態で 45 だった。音が出始めてからこの秒数が過ぎると、履歴に書かれる。

| 試したこと | 再生ボタン（手元のメモ） | 音が出た | `lastplaytime` | 音が出てから |
|---|---|---|---|---|
| フェーダーを上げたまま再生 | 18:17:00 | 再生と同時 | 18:17:45 | 45 秒 |
| フェーダーを下げて再生し、30 秒後に上げた | 18:19:35 | 18:20:05.6 | 18:20:50 | 約 45 秒 |
| フェーダーを上げたまま再生し、途中で止めた | なし | 18:21:17.8〜18:21:43.9 | 記録なし | 26 秒で停止 |

- 2 行目と 3 行目の「音が出た」は、DDJ の出力を受けるオーディオインターフェースのレベルで測った（−50 dB を超えた時刻）。1 行目は測っていない。
- どちらの条件も 1 回ずつしか試していない。

**`historyDelay` の値は履歴に残らない。** 後から設定を変えると、変える前の履歴の開始時刻がずれる。rekordbox の再生時間設定と同じく、補正に使った値を出力と一緒に残す必要がある。

設定にはほかに `writeHistory`（履歴を書くか。`yes`）と `sendHistory`（`yes`。履歴を VirtualDJ 側へ送る設定と見られる）があった。

## 曲の情報（database.xml）

アルバム、キー、BPM は、`Song` の `FilePath` を履歴のファイルの場所で引いて補える。履歴の 9 曲はすべて見つかった。

- `Tags`：`Author`（アーティスト）、`Title`、`Album`、`Genre`、`Label`、`Year`、`Key`、`Remix` など。曲によって無い項目がある。
- `Scan`：解析の結果。解析の済んだ曲にだけある（32,975 曲のうち 264 曲）。
- `Bpm` は 1 拍の長さ（秒）と見られる。`0.50` なら 60 ÷ 0.50 = 120 BPM。
- `Key` は `F#m` などの Classic。`Tags` と `Scan` で違う曲があった。
- `FilePath` は XML なので、`&amp;` や `&apos;` を戻してから比べる。

`Infos` の `FirstPlay`、`LastPlay`（UTC の UNIX 秒）、`PlayCount` は、履歴に書かれたときに付いた。`LastPlay` は `lastplaytime` と同じ値だった。

**`database.xml` は履歴の代わりにならない。** 曲ごとに最初と最後の時刻しか無く、その間に掛けた分は残らないため。`LastModified` は、26 秒で止めて履歴に残らなかった曲でも変わったので、再生の時刻には使えない。

DJ 中は 1 秒おきに書き直されることがあった。

## Mixliner での扱い

- `HKCU\Software\VirtualDJ` の `HomeFolder` が使えなければ `%LOCALAPPDATA%\VirtualDJ` を使う。`History` の日付形式の M3U のみを読み、時刻を取得できない行は数えて知らせる。追記途中の末尾は次回に回す。`tracklist.txt` と `license.dat` は開かない。
- ファイルをまたいで記録時刻順に並べ、30 分以上の間隔で回を分ける。重複した曲も残す。`historyDelay` が読めないときは 45 秒を仮定する。手動の指定があれば優先する。
- 曲があるローカルドライブの `VirtualDJ\database.xml`、ホームの `database.xml` の順で補う。曲名・アーティストは履歴を優先し、キーは `Scan`、次に `Tags`。BPM は正の有限な `Scan.Bpm` に対して `60 ÷ Bpm` と推定する。XML を読めなくても履歴は表示する。
- 起動中は `database.xml` の更新だけでは再解析しない。新しい曲が現れたときと、メイン画面か Rewind の F5 で再確認する。読み損ねたとき（保存の途中など）は、次に一覧を読むときに読み直す。最後まで解析できなかったファイルは、変わるまで読み直さない。履歴や設定は書き換えない。
- 日別の解析結果と、履歴に含まれる曲の補完情報、`historyDelay` を Mixliner のキャッシュで再利用する。補完情報はファイルの更新時刻・サイズと曲 ID の集合が同じ場合に使う。曲の場所はハッシュにする（[決定事項 28](requirements.md)）。

## 検証が必要なこと

1. 日付をまたいだとき、ファイルがいつ分かれるか。
2. 45 秒になる前にフェーダーを下げて上げ直したとき、最初から数えるか、続きから数えるか。
3. クロスフェーダー、EQ、ゲインで音を消しているときも、数えないか。
4. 同じ曲を 2 回掛けたとき、2 回とも記録されるか。
5. ストリーミングの曲で、ファイルの場所に何が入るか。
6. `historyDelay` を変えたとき、すぐに効くか。
7. 自動ミックスで掛けたときも、同じように記録されるか。
8. 曲が複数のドライブにあるとき、`database.xml` がドライブごとに分かれるか。
9. 前のバージョンの履歴に `lastplaytime` があるか。
10. macOS での場所。
