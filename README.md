# rekordbox Setlist Recorder

rekordbox の再生履歴から、再生開始時刻つきのセトリを作る Windows のツールです。
YouTube のタイムスタンプ、Mixcloud の CUE、CSV、JSON、HTML のセトリ、セトリ画像（PNG）を書き出せます。

- 非公式のツールです。AlphaTheta（Pioneer DJ）とは関係ありません。
- rekordbox のデータベース（`master.db`）は読むだけで、書き換えません。

![履歴の一覧から曲を選び、右クリックで YouTube タイムスタンプや Mixcloud CUE、セトリ画像などに書き出す画面](docs/images/screenshot.png)

## 動作環境

- Windows（WebView2 ランタイム）
- rekordbox 6.x / 7.x
- 画面は日本語だけです。

## 入手と起動

GitHub の Releases から、どちらかを取ります。管理者の権限は要りません。

- `RekordboxSetlistRecorder-win-Setup.exe`：インストーラー。`%LOCALAPPDATA%\RekordboxSetlistRecorder` に入れて起動し、デスクトップとスタートメニューにショートカットを作ります。WebView2 ランタイムが無い PC では、先にそれも入れます。
- `RekordboxSetlistRecorder-win-Portable.zip`：ポータブル版。好きな場所に展開し、中の `rekordbox Setlist Recorder.exe` を起動します。WebView2 ランタイムは入れないので、無い PC ではインストーラーを使います。

起動のたびと、開いている間は 6 時間ごとに新しい版を確かめ（下の「通信」）、あれば裏でダウンロードします。済むと右上に「v0.x.y に更新して再起動」のボタンが出ます（メニューの「ヘルプ」からも押せます）。押さずに終了したときは、次の起動で新しい版になります。

今の版は、メニューの「ヘルプ」→「rekordbox Setlist Recorder について…」に、版、ビルド日時、コミットの形で出ます。問い合わせのときはこれを伝えてください（選んでコピーできます）。

コード署名をしていないため、初回に Windows SmartScreen の警告が出ることがあります。
そのときは「詳細情報」→「実行」を押します。

## 使い方

1. 起動します。rekordbox は起動中でも終了後でも読めます。
   - 操作はウィンドウの一番上のメニュー（ファイル、編集、表示、書き出し、ヘルプ）から選べます。Alt か F10 でメニューに移り、← → ↑ ↓ と Enter で選べます。Alt+F のように文字を押すと、そのメニューを開きます。
2. 左上で年月を選び、その下の一覧から履歴（日ごとのプレイリスト）を選びます。
   - ◀ ▶ で前の月と次の月に、年月を押すと月のカレンダーで昔の月に移れます。
   - 一覧の先頭の「この月のすべて」で、その月の曲をまとめて出せます（日をまたいだセットなど）。
   - 一覧の項目を選んだあとは、↑ ↓ キーで前後の履歴に、PageUp と PageDown で 1 画面分、Home と End で先頭と末尾に移れます。
3. 右の表で曲を選び（クリック、Shift、Ctrl、Ctrl+A）、右クリックかメニューの「書き出し」で形式を選びます。
   - キーでも選べます。↑ ↓、PageUp、PageDown、Home、End で移り、Shift を押しながらなら範囲を選びます。Ctrl を押しながら移って Ctrl+Space を押すと、離れた曲を足したり外したりできます。Esc か、表の下の空いている所のクリックで選択を外します。
   - 「編集・画像」→「セトリ編集・画像化…」（メニューの一番上）：別のウィンドウで直してから書き出します（下の「セトリ編集・画像化」）
   - 「コピー」「保存…」：YouTube タイムスタンプ、Mixcloud CUE、CSV、JSON
   - JSON のときは DJ 名の入力欄が出ます。入れた名前が JSON の `meta.dj_name` に入ります（空なら `null`）。各曲の終わり（`end_utc`）は、一覧で次にある曲の開始時刻です
4. 左の一覧（「この月のすべて」か日付別の履歴）を右クリックして「すべてのデータをフォルダに書き出す…」を選ぶと、その全曲のデータ一式を書き出せます。
   - 選んだフォルダの中に `rsr-data_2026-12`（日付別は `rsr-data_2026-12-05_2120`）のようなフォルダを作ります。同じ名前があれば番号を付け、上書きしません。
   - 中身は `data.json`（曲の全項目）と `artwork`（アートワークの画像）です。別の PC へ持っていき、下の「ファイル」→「データを取り込む…」で開けます。メニューの「ファイル」→「表示中の一覧のデータ一式を書き出す…」でも書き出せます。
5. メニューの「ファイル」→「データを取り込む…」で、書き出したフォルダ（`rsr-data_…` そのもの）を選ぶと、そのデータをこのアプリの中（`%APPDATA%\rekordbox-setlist-recorder\library\`）に写して、rekordbox の履歴の代わりに一覧へ出します。rekordbox の無い PC でも使えます。
   - 取り込んだデータは残るので、次からは左の上の欄か、メニューの「表示」で選ぶだけで開けます。元のフォルダを消しても開けます。同じデータをもう一度取り込んでも、写し直さずに前のものを開きます。
   - 取り込みの間は、上のバーに写した画像の数が出ます。Dropbox などの「オンラインのみ」のフォルダは、画像をダウンロードしながら写すため時間がかかります。途中で閉じた分は残らないので、もう一度取り込み直してください。
   - 書き出し、セトリ編集・画像化は rekordbox の履歴と同じように使えます。
   - 開始時刻は、書き出したときの再生時間設定で出します（この PC の設定は使いません）。DJ 名も、書き出したときの名前から始めます。
   - 左の上の欄で「rekordbox の履歴」を選ぶか、上の帯の「rekordbox の履歴に戻る」で戻ります。帯の「この取り込んだデータを削除…」で、写したものを消せます（元のフォルダは消しません）。
   - rekordbox の DB には書き込みません。
6. 一覧は自動では読み直しません。メニューの「表示」→「再読み込み」か F5 で読み直します。
7. 閉じるボタンか、メニューの「ファイル」→「終了」（Alt+F4）で終わります。ウィンドウの位置と大きさは、次に開いたときも同じです。

![選んだ 10 曲から作ったセトリ画像（emo-dark テンプレート）の画面](docs/images/screenshot-preview.png)

| 列 | 内容 |
|---|---|
| 開始 | 再生開始時刻（履歴の記録時刻 − 再生時間設定の秒数） |
| 経過 | 0:00 の曲（既定は選んだ最初の曲）からの時間。右クリックの「この曲を 0:00 にする」で変えられます |
| 間隔 | 前の曲との間隔。60 秒未満は色を変え、10 分以上空いた曲は上の線を太くします |

CSV、JSON、HTML には、補正に使った再生時間設定の秒数も入ります。
YouTube のチャプターの条件（先頭が 0:00、3 曲以上、10 秒以上の間隔）に合わないときは、警告を出します。

### セトリ編集・画像化

選んだ曲を、別のウィンドウで直してから書き出します。

- 「編集」のタブ：曲名、アーティスト、アルバム、ジャンル、レーベル、コメント、BPM、キーと、経過を直せます。
  - Enter か ↓ で下の行、Shift+Enter か ↑ で上の行の同じ列へ移ります。Esc で入力を取り消します。
  - 経過を変えると、後ろの曲もすべて同じだけずれます（DAW で mix を直したときなど）。「+0:30」「-15」のように、ずらす量でも入れられます。
  - 編集は rekordbox には書き戻しません。ウィンドウを閉じるか、別の曲で開き直すと消えます。直した内容が残っているときは、消える前に確かめます。
- 「画像」のタブ：テンプレート、表示する列、タイトル、DJ 名を選び、PNG の保存かコピーをします。表のテンプレートは、列の境界をドラッグして幅を変えられます。
- 「HTML を保存…」で HTML セトリを、「書き出し」で YouTube タイムスタンプ、Mixcloud CUE、CSV、JSON をコピーか保存します。どれも直した内容で書き出します。

### よく掛けた曲

メニューの「表示」→「よく掛けた曲…」で、別のウィンドウに、期間の中でよく掛けた曲の順位を出します。

- 期間は「直近 1 年」（1 年前の同じ日から今日まで）か、履歴のある年（1 月 1 日から 12 月 31 日）から選びます。
- 掛けたセットの数で数えます。1 つの履歴（1 日のプレイリスト）の中で同じ曲が何度記録されていても 1 回です。記録された回数は、横に小さく出します。
- 「追加日」は rekordbox のコレクションの「追加日」です。
- 「テキストをコピー」で、上位の曲を「1. アーティスト - 曲名（12 セット）」の形でコピーします。「画像を保存…」「画像をコピー」で画像にします。どちらも件数の欄（上位 10、20、30 曲）の数だけ出します。
- 画像のテンプレートは 4 種です（`chart`：セット数を棒で見せる表、`podium`：上位 3 曲を表彰台に乗せる、`swing`：Electro Swing 向けのアール・デコ風、`kawaii`：Kawaii Future 向けのシール帳風）。選んだテンプレートと件数は次も使います。
- 取り込んだデータを開いているときは、そのデータで数えます。F5 で読み直します。

### 設定

メニューの「編集」→「設定…」で変えます。

| 項目 | 内容 |
|---|---|
| 再生時間設定 | 「rekordbox の設定を使う」（`rekordbox3.settings` の `playedTime`）か「手動で指定」（秒） |
| 表示の時刻帯 | 既定は PC の時刻帯（取れなければ `Asia/Tokyo`） |
| DJ 名 | Mixcloud CUE の `PERFORMER` と、セトリの見出しに入ります。JSON の入力欄の初期値にもなります |
| キーの表記 | 「数字」（8A）か「アルファベット」（Am）。一覧とセトリに使います。CSV と JSON は rekordbox の値のままです |
| master.db の場所 | 空なら `%APPDATA%\Pioneer\rekordbox\master.db` |
| 鍵の取得元 URL | 1 行に 1 つ、https のみ（下の「通信」） |
| データベースの鍵 | 鍵を自動で取れなかったときだけ、手で入力する欄が出ます |

### テンプレートを足す

セトリ編集・画像化のウィンドウの「フォルダを開く」で `%APPDATA%\rekordbox-setlist-recorder\templates\` を開き、`.html` を置きます。
同梱のテンプレートは 19 種です。

| 名前 | 見た目 | 幅 |
|---|---|---|
| `default` | 明るい地のシンプルな表 | 1080px |
| `rekordbox` | rekordbox のトラック一覧に寄せた、黒い地の詰まった表 | 1280px |
| `emo-dark`、`emo-light` | アートワークを背景に敷いたカード。グラデーションと発光 | 1080px |
| `playlist` | 配信アプリの再生リスト風。ジャケットを並べる、暗い地 | 720px |
| `flyer` | イベントのフライヤーのタイムテーブル風。黒い地に黄の開始時刻 | 1080px |
| `harmonic` | 暗い地の表。キーを色分けし、つなぎやすいキーが近い色になる | 1080px |
| `receipt` | レシート風。縦に長く、スマートフォンで読みやすい | 480px |
| `liner` | レコードのライナーノーツ風。生成りの地に明朝 | 1080px |
| `cassette` | カセットのインデックスカード風。罫線に手書きの書体 | 760px |
| `swing-deco` | Electro Swing 向け。アール・デコの劇場のプログラム風。青黒い地に金の線 | 1080px |
| `swing-marquee` | Electro Swing 向け。劇場の電飾看板風。電球で縁取った看板と白い板 | 1080px |
| `swing-shellac` | Electro Swing 向け。SP 盤と紙の袋風。クラフト紙の地にえんじのレーベル | 760px |
| `swing-speakeasy` | Electro Swing 向け。もぐり酒場のメニュー風。深い緑に、曲名から時刻まで点線 | 760px |
| `swing-playbill` | Electro Swing 向け。劇場のプレイビル（ポスター）風。生成りの紙に黒と赤 | 720px |
| `swing-dancecard` | Electro Swing 向け。舞踏会のダンスカード風。縦に長く、スマートフォンで読みやすい | 560px |
| `kawaii-magical` | Kawaii Future 向け。魔法少女アニメのタイトルカード風。パステルの空に、白いふちどりの題字 | 1080px |
| `kawaii-sticker` | Kawaii Future 向け。シール帳風。水玉の台紙に、丸いシールとジャケットを並べる | 760px |
| `kawaii-profile` | Kawaii Future 向け。プロフ帳風。ギンガムチェックの台紙と点線の記入欄 | 720px |

表のテンプレート（`default`、`rekordbox`、`flyer`、`harmonic`、`liner`、`swing-deco`、`swing-marquee`、`kawaii-magical`）は、列の幅を変えられます。

どのテンプレートも、日付の横にセットの開始時刻（書き出す最初の曲の開始時刻）を出します。出したくないときは、「表示する列」の「DJ の開始時刻」を外します（テンプレートごとに覚えます）。

名前はファイル名（拡張子なし）です。同梱のものと同じ名前なら、置いたほうを使います。
テンプレートを選ぶ欄は、見出し（基本、印刷物、エモ、Electro Swing、Kawaii Future）で区切って並べます。置いたテンプレートは「自分で置いたもの」に入ります。`<head>` に `<meta name="rsr:group" content="見出しの名前">` と書くと、その見出しの下に入ります（40 文字まで。同梱の見出しと同じ名前も、新しい名前も使えます）。
形式に合わないもの（`<!--tracks-->…<!--/tracks-->` が 1 つでない、UTF-8 でない、1 MiB を超える、名前に使えない文字がある）は一覧に出ず、セトリ編集・画像化の画面に理由が出ます。
書き方は `templates/setlist/` を見てください。

## 通信

外部に接続するのは、データベースの鍵を取るときと、新しい版を確かめるときだけです。

- 鍵は、保存済みの鍵、rekordbox の設定（`options.json`）、鍵の取得元 URL の順に探します。URL に接続するのは、前の 2 つで開けないときだけです。
- 既定の接続先は 2 件です（`resources/default-key-sources.json`）。GitHub の公開リポジトリ mganss/CueGen と dvcrn/go-rekordbox の、コミットを固定したファイルです。中から鍵を取り出し、実際に `master.db` を開けた鍵だけを使います。
- 1 件ごとの期限は 5 秒、本文は 1 MiB までです。https 以外（リダイレクト先も含む）には接続しません。
- 鍵が見つからなかったときは、次に接続するのは 10 分後以降です。
- 接続させないときは、設定の「鍵の取得元 URL」を空にします。そのときは鍵を手で入力します。

新しい版の確認は、Setup とポータブル版で入れたときだけ、起動のたびと、開いている間は 6 時間ごとに行います。見つけてダウンロードを済ませた後は確かめません。

- GitHub（`api.github.com`）にこのツールの Releases の一覧を問い合わせ、新しい版があれば、そのファイルを GitHub から取ります。送るのはファイルを取る要求だけで、設定や履歴は送りません。
- 止めるときは、通信を遮るか、ポータブル版の `current\rekordbox-setlist-recorder.exe` だけを別のフォルダにコピーして使います（設定の項目はありません）。

「rekordbox Setlist Recorder について」のリンクは、押したときだけ既定のブラウザで開きます。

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

設定ファイルが壊れていたら、`settings.<日時>.bad.json` に名前を変えて退避し、既定の設定で起動します。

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
