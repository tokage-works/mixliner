# rekordbox Setlist Recorder

rekordbox の再生履歴から、再生開始時刻つきのセトリを作る Windows のツールです。
YouTube のタイムスタンプ、Mixcloud の CUE、CSV、JSON、HTML のセトリ、セトリ画像（PNG）を書き出せます。

- 非公式のツールです。AlphaTheta（Pioneer DJ）とは関係ありません。
- rekordbox のデータベース（`master.db`）は読むだけで、書き換えません。

![履歴の一覧から曲を選び、「書き出し」で YouTube タイムスタンプや Mixcloud CUE、セトリ画像などに書き出す画面](docs/images/screenshot.png)

## 動作環境

- Windows（WebView2 ランタイム）
- rekordbox 6.x / 7.x
- 画面は日本語だけです。

## 入手と起動

GitHub の Releases から、どちらかを取ります。管理者の権限は要りません。

- `RekordboxSetlistRecorder-win-Setup.exe`：インストーラー。`%LOCALAPPDATA%\RekordboxSetlistRecorder` に入れて起動し、デスクトップとスタートメニューにショートカットを作ります。WebView2 ランタイムが無い PC では、先にそれも入れます。
- `RekordboxSetlistRecorder-win-Portable.zip`：ポータブル版。好きな場所に展開し、中の `rekordbox Setlist Recorder.exe` を起動します。WebView2 ランタイムは入れないので、無い PC ではインストーラーを使います。

新しい版が出ると裏でダウンロードし、右上に「v0.x.y に更新して再起動」のボタンが出ます。押さずに終了したときは、次の起動で新しい版になります。
今の版は、メニューの「ヘルプ」→「rekordbox Setlist Recorder について…」にあります。問い合わせのときはこれを伝えてください。

コード署名をしていないため、初回に Windows SmartScreen の警告が出ることがあります。
そのときは「詳細情報」→「実行」を押します。

## 使い方

1. 起動します。rekordbox は起動中でも終了後でも読めます。
2. 左上で年月を選び、その下の一覧から履歴（日ごとのプレイリスト）を選びます。
3. 右の表で曲を選び（クリック、Shift、Ctrl、Ctrl+A）、右上の「書き出し」か右クリックで形式を選びます。表の上の帯で、セットの流れと選んだ範囲が分かります。
   - 「セトリ編集・画像化…」：別のウィンドウで曲名や時刻を直し、セトリ画像（PNG）や HTML セトリにします。
   - Ctrl+C：曲名・アーティスト・アルバムをコピーします（タブ区切り。表計算に貼ると列に分かれます）。
   - 「コピー」「ファイルに保存」：YouTube タイムスタンプ、Mixcloud CUE、CSV、JSON。
   - 経過は選んだ最初の曲が 0:00 です。右クリックの「この曲を 0:00 にする」で変えられます。
4. 一覧は自動では読み直しません。F5 で読み直します。

ほかに、履歴のデータ一式の書き出しと取り込み（rekordbox の無い PC で開く）、よく掛けた曲の順位、テンプレートの追加ができます。
キー操作、設定の項目、テンプレートの一覧などは [docs/usage.md](docs/usage.md) にあります。

## 通信

外部に接続するのは、データベースの鍵を取るときと、新しい版を確かめるときだけです。

- 鍵：保存済みの鍵と rekordbox の設定で開けないときだけ、設定の「鍵の取得元 URL」（既定は GitHub の公開リポジトリのファイル 2 件）に https で接続します。空にすると接続しません（そのときは鍵を手で入力します）。
- 新しい版：Setup とポータブル版で入れたときだけ、GitHub にこのツールの Releases を問い合わせます。設定や履歴は送りません。

詳しくは [docs/usage.md の「通信」](docs/usage.md#通信) にあります。

## 保存するもの・アンインストール

| 場所 | 内容 |
|---|---|
| `%APPDATA%\rekordbox-setlist-recorder\settings.json` | 設定 |
| `%APPDATA%\rekordbox-setlist-recorder\window.json` | ウィンドウの位置と大きさ |
| `%APPDATA%\rekordbox-setlist-recorder\key.dpapi` | 見つけた鍵。Windows の DPAPI で暗号化し、この PC のこのユーザーだけが読めます |
| `%APPDATA%\rekordbox-setlist-recorder\logs\` | ログ（`rsr.log`。鍵は書きません） |
| `%APPDATA%\rekordbox-setlist-recorder\crash.log` | 異常終了したときの記録（日時、版、場所だけ） |
| `%APPDATA%\rekordbox-setlist-recorder\templates\` | 自分で置いたテンプレート |
| `%APPDATA%\rekordbox-setlist-recorder\library\` | 取り込んだデータ一式（取り込んだときのまま。画面から削除できます） |
| `%LOCALAPPDATA%\rekordbox-setlist-recorder\wv2\` | 画面（WebView2）の一時フォルダ。起動と終了のたびに消します |
| `%LOCALAPPDATA%\RekordboxSetlistRecorder\` | インストール先（Setup のとき）。ダウンロードした新しい版もここに置きます |

アンインストールは、Windows の「設定」→「アプリ」から行います。インストール先とショートカットは消えますが、`%APPDATA%\rekordbox-setlist-recorder` と `%LOCALAPPDATA%\rekordbox-setlist-recorder` は残るので、要らなければ手で消します。
ポータブル版は、展開したフォルダと、この 2 つのフォルダを消します。

## 安全のために

- `master.db` は読み取り専用で開き、書き込みません。
- rekordbox の終了後に読むときも、rekordbox のフォルダにファイルを作りません。
- rekordbox の設定（`rekordbox3.settings`）は読むだけです。読むのは `playedTime` だけです。
- アートワークは rekordbox の `share` フォルダから読むだけです。
- 鍵は画面、ログ、出力ファイルに出しません。

## 既知の制限

- 再生開始時刻は「履歴の記録時刻 − 再生時間設定（playedTime）」で求めています。この式は実機で検証していません（[docs/rekordbox-history.md](docs/rekordbox-history.md)）。
- Spotify の曲は曲名を読めません。曲名の代わりに `(Spotify) <曲の ID>` と出します。
- rekordbox 7.2 では、rekordbox の設定（`options.json`）から鍵を取れません。鍵の取得元 URL か手での入力が要ります。
- 鍵の取得元 URL への接続はプロキシを使いません。プロキシ経由でしか外へ出られない環境では接続できません。

## 作った人

[tokage works](https://tokage-lab.com/)

- [このツールのページ（GitHub）](https://github.com/tokage-works/rekordbox-setlist-recorder)：使い方、更新履歴、不具合の報告
- [X（@vrctokage）](https://x.com/vrctokage)
- [BOOTH](https://tokageworks.booth.pm/)

## ライセンス

MIT ライセンスです（[LICENSE](LICENSE)）。
同梱する第三者のソフトウェアのライセンスは [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) にあります。

## 開発

ビルドとテストの手順は [docs/development.md](docs/development.md) にあります。
