# Mixliner

rekordbox、Serato DJ、VirtualDJ、Traktor Pro 4 の再生履歴から、開始時刻つきのセトリを作る Windows アプリです（非公式）。
YouTube のタイムスタンプ、Mixcloud の CUE、CSV、JSON、HTML のセトリ、セトリ画像（PNG）を書き出せます。

- 各 DJ ソフトの開発元とは関係ありません。
- 各 DJ ソフトのデータベース、履歴、設定は読み取り専用で開きます。
- Serato DJ への対応は試験的です。Serato DJ Lite 5.2.0 の履歴で確かめました（[下の「Serato DJ の履歴」](#serato-dj-の履歴)）。

![履歴の一覧から曲を選び、「書き出し」で YouTube タイムスタンプや Mixcloud CUE、セトリ画像などに書き出す画面](docs/images/screenshot.png)

## 動作環境

- Windows（WebView2 ランタイム）
- rekordbox 6.x / 7.x、Serato DJ 5.2、VirtualDJ 8.5、Traktor Pro 4 のいずれか
- rekordbox を初めて読むときはインターネット接続（rekordbox のデータを開く鍵を取るため。下の「通信」）
- 画面は日本語だけです。

## 入手と起動

[GitHub の Releases](https://github.com/tokage-works/mixliner/releases/latest) から、どちらかを取ります。管理者の権限は要りません。
インストーラーは [BOOTH](https://tokageworks.booth.pm/items/9576785) でも無料で配っています（zip を展開して実行します）。

- `TokageWorks.Mixliner-win-Setup.exe`：インストーラー。`%LOCALAPPDATA%\TokageWorks.Mixliner` に入れて起動し、デスクトップとスタートメニューにショートカットを作ります。WebView2 ランタイムが無い PC では、先にそれも入れます。
- `TokageWorks.Mixliner-win-Portable.zip`：ポータブル版。好きな場所に展開し、中の `Mixliner.exe` を起動します。WebView2 ランタイムは入れないので、無い PC ではインストーラーを使います。

新しい版が出ると裏でダウンロードし、右上に「v1.x.y に更新して再起動」のボタンが出ます。押さずに終了したときは、次の起動で新しい版になります。
今の版は、メニューの「ヘルプ」→「Mixliner について…」にあります。問い合わせのときはこれを伝えてください。

コード署名をしていないため、初回に Windows SmartScreen の警告が出ることがあります。
そのときは「詳細情報」→「実行」を押します。

## 使い方

1. 左上の欄で、読みたい DJ ソフトの履歴を選びます。この PC に履歴があるものだけが出ます。
2. 年月を選び、その下の一覧から演奏を選びます。
3. 右の表で曲を選び（クリック、Shift、Ctrl、Ctrl+A）、右上の「書き出し」か右クリックで形式を選びます。表の上の帯をクリックすると、前後につながった曲をまとめて選べます。
   - 右上の「編集・画像化…」で、曲名や時刻を直し、セトリ画像（PNG）や HTML セトリにします。編集は Ctrl+Z で戻せ、Ctrl+Y でやり直せます。画像のテンプレートは「見本から選ぶ」で見比べられます。
   - Ctrl+C：曲名・アーティスト・アルバムをコピーします（タブ区切り。表計算に貼ると列に分かれます）。
   - 「コピー」「ファイルに保存」：YouTube タイムスタンプ、Mixcloud CUE、CSV、JSON。
   - 曲を選ぶと、下に推定プレイ時間を表示します。表の上の帯のうち、選んだ曲の長さの合計です。空白は含みません。
   - 経過は選んだ最初の曲が 0:00 です。右クリックの「この曲を 0:00 にする」で変えられます。0:10 などから始めたいときは、「セトリ編集・画像化…」で 0:00 の曲の経過を直します。
4. このウィンドウに戻ると履歴を読み直します。Traktor の演奏は Traktor を終了してから表示されます。F5 でも読み直せます。

左の一覧の下の「Rewind」では、DJ した回数と時間、日ごとのカレンダー、よく掛けた曲などを年ごとに振り返れます。初めは見つかったすべての DJ ソフトを集計し、**「集計対象…」で変更したら、次回もその選択を使います**。まとめ画像「夜明けまで」は 3 枚組と横長の 1 枚のどちらでも保存できます（[見方と数え方](docs/usage.md#rewind1-年のまとめ)）。

セトリと Rewind の **「SNS 投稿の準備…」** から、本文を入れた X や Bluesky の投稿画面を開けます。すでに投稿欄があれば「本文をコピー」も使えます。画像は Mixliner で 1 枚ずつコピーし、SNS の投稿欄で **Ctrl+V** を押して貼り付けます。最後に投稿するのは SNS 側です（[画像付きの手順](docs/usage.md#x-と-bluesky-に投稿する)）。

ほかに、履歴のデータ一式の書き出しと取り込みができます（DJ ソフトの無い PC でも開けます）。
セトリ画像のテンプレートは、ChatGPT などの AI を使ってカスタマイズできます（メニューの「表示」→「テンプレートの管理…」。[手順](docs/usage.md#テンプレートを足す)）。
キー操作、設定の項目、テンプレートの一覧などは [docs/usage.md](docs/usage.md) にあります。

### Serato DJ の履歴

Serato DJ の入っている PC では、左上の欄で「Serato の履歴」を選べます。セトリ画像、書き出し、Rewind は rekordbox と同じように使えます。

- **時刻は、曲をデッキに読み込んだ時刻です。** 音が出た時刻は履歴に残らないため、実際より数秒から数分早くなります。YouTube や Mixcloud に使うときは、録音と合わせて直してください。
- 読み込んでから 20 秒未満で入れ替えた曲は出しません。
- アートワークは出ません。
- 古い Serato の履歴（`_Serato_\History` フォルダ）は読めません。

### VirtualDJ と Traktor Pro 4 の履歴

Windows の VirtualDJ 8.5 と Traktor Pro 4.6.0 の履歴で確認した試験的な対応です。

- **VirtualDJ** は、曲の記録が 30 分以上空くと別の演奏に分けます。日付をまたいでも続けて掛けた曲は一緒に出ます。
- **Traktor** は、起動から終了までを 1 回として表示します。演奏中の履歴は終了後に保存されます。複数の版に履歴があれば、設定で切り替えられます。
- 開始時刻は、フェーダーを上げて音が出始めた時刻の目安です。過去の演奏にも現在の設定を使います。設定を変更したことがある場合は、[当時の秒数を手動で指定](docs/usage.md#virtualdj-と-traktor-の開始時刻)できます。
- 音楽ファイル内のアートワークは表示しません。

## 通信

Mixliner が自動で外部に接続するのは、データベースの鍵を取るときと、新しい版を確かめるときです。

- 鍵：保存済みの鍵と rekordbox の設定で開けないときだけ、設定の「鍵の取得元 URL」（既定は GitHub の公開リポジトリのファイル 2 件）に https で接続します。空にすると接続しません（そのときは鍵を手で入力します）。
- 新しい版：Setup とポータブル版で入れたときだけ、GitHub にこのツールの Releases を問い合わせます。設定や履歴は送りません。

「本文を入れて X を開く」「本文を入れて Bluesky を開く」を押すと、投稿文を URL に含めて既定のブラウザで開きます。投稿文はブラウザの履歴に残ることがあります。Mixliner は SNS のログイン情報を扱いません。

詳しくは [docs/usage.md の「通信」](docs/usage.md#通信) にあります。

## 保存するもの・アンインストール

| 場所 | 内容 |
|---|---|
| `%APPDATA%\mixliner\settings.json` | 設定 |
| `%APPDATA%\mixliner\window.json` | ウィンドウの位置と大きさ |
| `%APPDATA%\mixliner\key.dpapi` | 見つけた鍵。Windows の DPAPI で暗号化し、この PC のこのユーザーだけが読めます |
| `%APPDATA%\mixliner\logs\` | ログ（`mixliner.log`。鍵は書きません） |
| `%APPDATA%\mixliner\crash.log` | 異常終了したときの記録（日時、版、場所だけ） |
| `%APPDATA%\mixliner\templates\` | 自分で置いたテンプレート |
| `%APPDATA%\mixliner\library\` | 取り込んだデータ一式（取り込んだときのまま。画面から削除できます） |
| `%LOCALAPPDATA%\mixliner\cache\history.sqlite3` | VirtualDJ と Traktor の履歴のキャッシュ（曲名、記録時刻など。暗号化なし） |
| `%LOCALAPPDATA%\mixliner\wv2\` | 画面（WebView2）の一時フォルダ。起動と終了のたびに消します |
| `%LOCALAPPDATA%\TokageWorks.Mixliner\` | インストール先（Setup のとき）。ダウンロードした新しい版もここに置きます |

キャッシュは Mixliner を閉じてから消せます。次回、元のファイルから作り直します。履歴の保管には「データ一式」を使ってください。履歴の変更が反映されないときは、一覧か Rewind で F5 を押すと元のファイルを読み直します。

アンインストールは、Windows の「設定」→「アプリ」から行います。インストール先とショートカットは消えますが、`%APPDATA%\mixliner` と `%LOCALAPPDATA%\mixliner` は残るので、要らなければ手で消します。
ポータブル版は、展開したフォルダと、この 2 つのフォルダを消します。

## 安全のために

- `master.db` は読み取り専用で開き、書き込みません。
- rekordbox の終了後に読むときも、rekordbox のフォルダにファイルを作りません。
- rekordbox の設定（`rekordbox3.settings`）は読むだけです。読むのは `playedTime` だけです。
- アートワークは rekordbox の `share` フォルダから読むだけです。
- 鍵は画面、ログ、出力ファイルに出しません。
- Serato の `master.sqlite` も読み取り専用で開き、Serato のフォルダにファイルを作りません。認証の情報が入ったファイルは開きません。
- VirtualDJ と Traktor のフォルダにもファイルを作りません。設定からは履歴の記録までの秒数だけを取り出します。曲のファイルの場所は書き出しません。

## 既知の制限

- rekordbox の再生開始時刻は「履歴の記録時刻 − 再生時間設定（playedTime）」で求めています。この式は実機で検証していません（[docs/rekordbox-history.md](docs/rekordbox-history.md)）。
- rekordbox では、Spotify の曲の曲名を読めません。曲名の代わりに `(Spotify) <曲の ID>` と出します。
- rekordbox 7.2 では、rekordbox の設定（`options.json`）から鍵を取れません。鍵の取得元 URL か手での入力が要ります。
- 鍵の取得元 URL への接続はプロキシを使いません。プロキシ経由でしか外へ出られない環境では接続できません。

## 作った人

[tokage works](https://tokage-lab.com/)

- [このツールのページ（GitHub）](https://github.com/tokage-works/mixliner)：使い方、更新履歴、不具合の報告
- [X（@vrctokage）](https://x.com/vrctokage)
- [BOOTH](https://tokageworks.booth.pm/)

## ライセンス

MIT ライセンスです（[LICENSE](LICENSE)）。
同梱する第三者のソフトウェアのライセンスは [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) にあります。

## 開発

ビルドとテストの手順は [docs/development.md](docs/development.md) にあります。
