# AGENTS.md

## 概要

**Mixliner**（ミックス＋ライナーノーツ）。rekordbox（6.x / 7.x）、Serato DJ、VirtualDJ、Traktor Pro 4 の再生履歴から、**開始時刻つきの演奏履歴**を作り、後から範囲を指定して自由な形式で出力するツール。

- 履歴の一覧から曲を選び、右クリックで形式を選んで書き出すことを、簡単に軽く行える。
- 書き出す前に、セトリ編集・画像化の画面で文字と経過を直せる（DB には書き戻さない）。
- セトリ、キューシート、Mixcloud のキュー、YouTube のタイムスタンプなどを、rekordbox 側の手作業なしで作る。
- OBS の録音ファイルと突き合わせ、録音内の各曲の位置を自動で出す。

姉妹プロジェクト `rekordbox-nowplaying-viewer`（以下 Now Playing。Python）とは別のツール。DB の読み方と鍵の取得は Now Playing で実 DB のコピーを使って確認済みのものを流用し、Rust に移した。

2026-12-27 に「rekordbox Setlist Recorder」（`rekordbox-setlist-recorder`、略して `rsr`）から改名した（公開前）。前の名前を残しているのは次だけで、新しく書くものには使わない：

- `secure_store.rs` の `ENTROPY`（変えると保存済みの鍵を読めない）
- 前の名前のデータの読み取り：設定フォルダ（`migrate.rs`）、データ一式の `format`（`OLD_BUNDLE_FORMAT`）、テンプレートの `rsr:`（`export/html.rs` の `meta_regex`）
- CHANGELOG の 0.4.0 以前、削除した Python 版のモジュール名（`src/rsr`）、開発フォルダの名前

要件の詳細は `docs/requirements.md`、確認済みの事実は `docs/rekordbox-history.md`、`docs/serato-history.md`、`docs/virtualdj-history.md`、`docs/traktor-history.md`。

## 使うスキル

- Rust と Tauri の設定は `tauri-app`、WebView の中は `webview2-app` スキルに従う。使える環境では、作業を始める前に両方を読み込む（作者の手元のスキルで、このリポジトリには無い。無ければこのファイルと `docs/` の決まりに従う）

## 状態

v1.0.0（2026-12-31）。Tauri 2 の 1 つの exe で、履歴の一覧から曲を選び、右クリックで書き出す。v0.1.0 は Python + PyWebView だった（2026-11-20 に Rust へ移植。動作、設定ファイル、保存済みの鍵、テンプレートの書式は変えなかった）。

- 配布：Velopack の Setup とポータブル版の zip（v0.3.0 から）。パッケージ ID は `TokageWorks.Mixliner`（インストール先 `%LOCALAPPDATA%\TokageWorks.Mixliner`）。アプリの名前と同じにしない（`%LOCALAPPDATA%\mixliner` は WebView2 の一時フォルダと開発用のビルド先で、アンインストールでフォルダごと消されるため）。
  - 起動直後と、その後 6 時間ごとに、別スレッドで更新を確かめ、ダウンロードまで済ませる（`update.rs`。取得元は `Cargo.toml` の `repository` の GitHub の Releases）。ダウンロードの後も確かめ続け、さらに新しい版が出たら、そのダウンロードが済んだところで差し替える（入れるのはダウンロードの済んだ版）。準備ができたら `get_status` の `update` に出し、画面のボタンで `apply_update` を呼ぶ（画面は 30 秒ごとに `get_status` を読み、ボタンを出す）。押さずに終了したら、次の起動で、単一起動の判定を通った 1 つ目のプロセスだけが、ウィンドウを作る前に入れる（`apply_pending_on_startup`）。入れ替えに失敗すると、Velopack は新しい版を残したまま前の版を起動し直すので、その起動（`handle_startup` の返り値が true）では続けて試さず、今の版で開く（試すと、起動と失敗を繰り返して画面が出ない）。Velopack の起動時の自動適用は止めている（2 つ目の起動で適用が始まると、1 つ目が止められるため）。`VelopackApp::run` はフックのために main の最初で呼ぶ。
  - Velopack でインストールしていない（debug、exe だけを置いた）ときは何もしない。更新の失敗は画面に出さず、ログに種類だけを残す（同じ種類は続けて書かない）。
  - Setup は WebView2 ランタイムが無い PC ではそれも入れる（`vpk pack --framework webview2`。`scripts/vpk-pack.mjs`）。
  - リリースは `v*` のタグの push で `.github/workflows/release.yml` が作る。手順は `docs/development.md`。
  - 開発用の更新元（dev-feed）：cargo の feature `dev-feed` を付けたビルドだけ、`FileSource` で `<Dropbox>\.mixliner\releases` から更新を探す（起動の 20 秒後と 10 分ごと。チャネルは `dev`）。`npm run dist:dev` が作って置く。版は `<Cargo.toml の patch+1>-dev.<UTC 日時>` で、`APP_PACK_VERSION` で exe に入れる（`lib.rs` の `VERSION`。画面とログの版もこれ）。公開版（CI のリリース）には `dev-feed` を付けない。Dropbox のフォルダ名は `update.rs` の `DEV_FEED_DIR` と `scripts/dist-dev.mjs` の `FEED_DIR_NAME` でそろえる。
  - `npm run dist:dev` は、この PC のインストール版（パスが `%LOCALAPPDATA%\TokageWorks.Mixliner\` の中のもの）だけを止めて入れ直し、動いていたなら起動し直す（`scripts/installed-app.mjs`）。開発用のビルドは止めない。
  - 版とビルドの表記：メインメニューの「ヘルプ」→「Mixliner について…」に、版、ビルドの記号、コミット 7 桁、未コミットの変更の有無を 1 行で出す（`get_status` の `build`。「v1.0.0 · ビルド 0AX2Z · 7ca7ba0」）。ビルドの記号は、起点（2026-01-01 UTC）からの分を 36 進の大文字 5 桁にしたもの（`app.js` の `buildCode`。作業の時刻をそのまま見せないため。`builtAt` はそのまま埋め込み、画面に出すときだけ記号にする）。`build-release.mjs` が JSON を環境変数 `MIXLINER_BUILD_INFO` で渡し、`build.rs` が `cargo:rustc-env` で exe に入れる（`app/mod.rs` の `BUILD_INFO`、`build_info_json` で形を確かめる）。無ければ `build` は `null` で、画面は「開発中のビルド」と出す。パスは入れない。
  - panic は `userData\crash.log` に日時、版、スレッド名、発生場所（file:line）だけを書く（`logs::install_panic_hook`）。panic の中身とバックトレースは書かない（パスや鍵が混ざりうるため）。

- 技術スタック：Rust（`src-tauri/`）＋ Tauri 2（WebView2）。画面は素の HTML、CSS、JS で、ビルドはしない（`ui/`）。
- 記録の持ち方（2026-12-30 更新。`docs/requirements.md` の決定事項 3、28）：
  - rekordbox の履歴は毎回 `master.db` から読み、写しを持たない（正は DB）。補正に使った `playedTime` は CSV、JSON、HTML の出力に入れる。
  - Serato の履歴も毎回 `master.sqlite` から読み、写しを持たない。
  - VirtualDJ と Traktor は元のファイルを正とし、メモリと `%LOCALAPPDATA%\mixliner\cache\history.sqlite3` に解析結果をキャッシュする。アプリを閉じて消せる。開けなければ元ファイルから読む。曲名・記録時刻は平文。曲の場所はハッシュにし、設定からは補正の秒数だけ残す。補正・集計結果を固定しない。
  - `cache_db.rs` だけが専用 DB を開く。DJ ソフト用の `rb/db.rs` と接続・SQL を共有しない。書き込みは固定パスの専用 DB に限り、ほかの DB には触れない。読み取りや保存の仕様を変えたら `REVISION` を更新する。
  - アプリが自分で作るデータは `userData` に持ってよい。今あるのは、取り込んだデータ一式（`userData/library/`）と、ウィンドウの位置（`userData/window.json`）。手での修正の保存は未実装。
  - 前の名前の設定フォルダ（`%APPDATA%\rekordbox-setlist-recorder`）は、`%APPDATA%\mixliner` が無い最初の起動で 1 回だけ写す（`migrate.rs`。設定、鍵、ウィンドウの位置、テンプレート、取り込んだデータ。ログは写さない）。`.mixliner-importing` に写し終えてから名前を変える。前のフォルダは変えず、消さない。
  - 取り込んだデータ一式は、取り込んだときのまま変えない（`data.json` はバイト単位で同じ）。修正を持つときは別のファイルにする。
- 出力形式：YouTube のタイムスタンプ、Mixcloud CUE、CSV、JSON、HTML セトリ（`templates/setlist/*.html`。`userData/templates/` に置いたもので足したり差し替えたりできる）。メイン画面の Ctrl+C は `tracklist`（曲名・アーティスト・アルバムのタブ区切り。コピーだけ。決定 2026-12-26）。
  - 同梱のテンプレートは exe に埋め込む（`build.rs` が `templates/setlist/*.html` から一覧を作る。置けば同梱される）。
  - ユーザーのフォルダの `*.html` は、名前の規則（`settings::is_template_name`。一覧と設定の保存で共通）と `export::html::template_problem` を通るもの（1 MiB 以下、UTF-8）をすべて一覧に出す。通らないものは理由つきでセトリ編集・画像化の画面に出す（`rejectedTemplates`）。結果は更新時刻と大きさが変わるまで覚える（`app/templates.rs`）。
  - テンプレートは読むときに改行を LF にそろえる（`templates::normalize_newlines`）。そろえないと、git の設定で CRLF になった環境で出力が変わる。
  - テンプレートの管理の「フォルダを開く」（`open_templates_folder`）で `userData/templates/` を作って開く。セトリ編集・画像化は、ウィンドウに戻ったときに `templates_changed` で確かめ、一覧が変わっていれば読み直す。
- メインメニュー（2026-12-14）：ウィンドウの一番上に、画面の部品（HTML）でメニューのバーを作る（ファイル、編集、表示、書き出し、ヘルプ）。Windows 標準のメニューにしないのは、ダークテーマで白いままになり、押したときの処理が Rust 側から始まるため。
  - `ui/menubar.js` は描くだけ（中身と押せるかは `app.js` の `menuModel`、開閉は `menubar` の状態）。開閉とキーの判断は `app.js` の「メインメニュー」の節だけで行う。
  - キー：Alt を押して離すか F10 でバーへ、Alt+文字でそのメニューを開く。← → でメニュー、↑ ↓ と Home、End で項目、Enter で実行、Esc と Tab で閉じる。使っている間のキーは一覧へ渡さない（`window` の capture で受ける）。ダイアログを開いている間と IME の変換中は受けない。Alt の押下そのものは止めない（Alt+F4 を通すため）。
  - 右クリックのメニュー（曲の書き出し、左の一覧のデータ一式）は残す。メニューの行の右端は「更新して再起動」のボタン、状態の表示（再生時間設定、時刻帯、読み込み、取り込みの進み具合）は下の 1 行。
  - 曲の見出しの右の「書き出し」ボタン（2026-12-25）は、右クリックのメニューの書き出しの部分を出す（`openExportMenu`）。左隣の「編集・画像化…」（2026-12-29）は `runExport` でセトリ編集・画像化を開く。
- 曲の表の上の帯（タイムライン。`ui/timeline.js`）：開始時刻から曲長（`lengthSec`）か次の曲の開始までの短い方を横 1 行で描き、選んだ曲と 0:00 の位置を見せる（canvas 1 枚）。`app.js` でクリックした区間を `selectRange` で選ぶ。再生時間設定（`list_tracks` の `playedTime.seconds`）までの空きはつなぐ。修飾キーとドラッグは曲単位。表の線は別に、直前の曲の終了予定から 30 秒以上空いたときに引く（`trackBreak`）。選択中だけ、`selectedPlaySeconds` が選んだ曲の帯を合計し、下の行に推定プレイ時間を表示する。並びは `renderTracks` と幅の変化のときだけ作り直し、選択の変化では描き直すだけにする。決まりは `docs/DESIGN.md` の「帯の決まり」。
  - 「ファイル」→「終了」は `quit`。メインのウィンドウを `close()` し、閉じるボタンと同じ道を通す。
- ウィンドウの位置と大きさ（2026-12-15。`window_state.rs`）：4 つのウィンドウ（メイン、セトリ編集・画像化、Rewind、テンプレートの管理）のそれぞれを `userData/window.json` に物理ピクセルで持つ。隠したまま戻し、最大化は見せるときに行う。タイトルバーがどの作業領域にも見えない位置なら、いちばん重なる作業領域に収める（`fit`）。保存は、閉じるときと、ほかのウィンドウへ移ったとき。壊れたファイルは無かったことにする。
  - 覚えた位置が無い（初めて開く）ときは、作業領域に収まるまで縮めて真ん中に置く（`window_state::initial`、`host.rs` の `first_rect`）。子ウィンドウはメインのいるモニターで、メインの真ん中。既定の大きさは 1080p を 150% で使う画面（作業領域 約 1280×672）に入らないため（決定 2026-12-21。対象の画面は `docs/DESIGN.md` の「画面の大きさ」）。
- 直した内容を消す前の確認（2026-12-15）：`has_unsaved_edits`（セトリ編集・画像化が開いていて、編集か、まだ反映していない入力がある）のときだけ、`Host::confirm_discard` で尋ねる。対象は、両方のウィンドウの `CloseRequested`、`open_preview`、`apply_update`。文は `app/mod.rs` の `Discard`。やめたら `cancelled` を返し、画面は何も出さない。
  - 反映していない入力は、画面が `set_preview_typing` で知らせる（`preview.js` の `syncTyping`）。
  - ダイアログは `shell::confirm`（`MessageBoxW`。既定は「キャンセル」）。答えるまで戻らないので UI スレッドから呼ばない。尋ねている間に重ねて起きた操作は、やめたものとして扱う。
- 履歴の自動の読み直し（2026-12-27。`app.js` の `autoReload`）：メインのウィンドウに戻ったとき（`focus`）に `list_sessions` と `list_tracks` を読み、中身が前と違うときだけ描き直す。見ている月、開いている履歴、選択、スクロールは変えず、読めなくても今の一覧を残す。rekordbox と Serato はファイルの更新時刻では判断しない（rekordbox が開いている間の `-wal` の時刻と大きさは当てにならないため）。戻るクリックの途中で一覧を作り直すとそのクリックが効かないので、マウスのボタンが離れるまで待つ（`pointerReleased`）。取り込んだデータを出している間は読まない。Rewind は F5 だけ。
- 制作者の表記（2026-12-15。tokage works の名義で公開する）：About（「Mixliner について」）に、制作の tokage works とほかのリンクを 1 行ずつ出す。画面は種類だけを `open_link` に渡し、URL は `app/links.rs` の `LINKS` に固定する（ツールのページは `Cargo.toml` の `repository`）。README の「作った人」と同じにする（`tests/guards.rs` が確かめる）。確認のための起動では押さない（人のブラウザが開く）。
- メイン画面の左上は年月のバー（< 年月 >、年月を押すと月のカレンダー）。一覧はその月のセッションだけを出し、先頭の「この月のすべて」は `list_tracks({kind:"month"})`（開始時刻がその月の曲。セッションの日付と同じ基準）。`kind:"range"` は画面からは呼ばない。
- データ一式の書き出し：左の一覧の項目（月のすべて、1 つの履歴）の右クリックから、全曲の全項目とアートワークを 1 つのフォルダに書き出す（`export_bundle`、`app/bundle.rs`。形は `docs/output-formats.md` の「データ一式」）。フォルダは `Host::ask_folder` で選んだ中に新しく作り、上書きしない。一覧に出している曲（`State.tracks`）は変えない。
- Serato DJ の履歴（2026-12-30。段階 1。`docs/requirements.md` の決定事項 25）：左の上の選ぶ欄か、メニューの「表示」で切り替える（`open_history`）。選択は設定の `historySource` に覚える。初期選択は `app/mod.rs` の `home`。
  - 読むのは `serato.rs`。`Origin::Serato` のとき、`Application.serato`（鍵なしの `DbSource`）から読み、rekordbox と同じ `PlayedTrack`、`Session`、`Play` にする。ID は `serato:` で始める。
  - 時刻はデッキに読み込んだ時刻。再生時間設定は 0 秒、出どころは `PlayedTimeSource::SeratoLoad`（`serato_load`）。画面（`#time-note`）と YouTube・CUE の警告（`load_time_warning`）は、これを見て注意を出す。取り込んだデータでも同じ。
  - 読み込みから 20 秒未満で入れ替えた行は除く（`played_clause`。一覧、曲数、Rewind で共通）。
  - 曲の `content_id` は `portable_id`（曲の場所）のハッシュ。`asset` の行は曲を消すと無くなるため。場所そのものは書き出さない。
  - 失敗の理由は rekordbox と分ける（`read_serato`。`serato_missing`。鍵の案内を出さないため）。
- 履歴の選択（決定事項 26）：`get_status.histories` は履歴のある `rekordbox`、`serato`、`virtualdj`、`traktor` の順。前回がなければ先頭。`open_history(null)` は取り込みから戻る。Rewind は決定事項 27 で合算もできる。
  - `virtualdj.rs` は日別 M3U を時刻順に並べ、30 分以上の空きで分ける。`#EXTVDJ:` は XML として読まない。曲のあるローカルドライブ直下の `VirtualDJ/database.xml` とホームの `database.xml` から補う。未知の曲が増えたとき、F5、読み損ねた後の次の読み取りで再解析する（壊れたままなら、ファイルが変わるまで待つ）。
  - `traktor.rs` は Windows のドキュメント配下の `Native Instruments/Traktor 4.x.y` のうち、履歴のある最新版か選んだ版（`traktorVersion`）を使う。履歴と設定は同じ版。終了時の NML 1 個が 1 回。`PROTOCOL` の行を同一ファイルの `COLLECTION` と照合。`PLAYEDPUBLIC` や `DURATION` で除かない。
  - `file_history.rs` は更新時刻とサイズでファイル単位に再利用する。メインと Rewind の F5 は設定・履歴・曲情報のキャッシュを使わずに読み直す。曲の場所はハッシュで照合し、出力・ログに含めない。`State.tracks_played` に一覧の補正値を保持し、選択曲の出力・プレビューに渡す。
- データ一式の取り込み：メニューの「ファイル」→「データを取り込む…」（`import_bundle`、`app/library.rs`）。選んだフォルダを確かめてから、`data.json` をそのままと、曲が使うアートワーク（`artwork/<名前>.jpg|png` の形のものだけ）を `userData/library/<フォルダ名>/` に写す（`data.json` は最後に書く。同じ名前があれば `_2`…）。同じ `data.json`（SHA-256）を取り込み済みなら写さずにそれを開く。
  - 写す間は `library/.importing-<名前>/` に書き、`data.json` まで書けてから名前を変える（`.` で始まるので一覧に出ない）。途中で終了して残ったものは、次の取り込みの前に消す。アートワークは 16 本のスレッドで並べて読む（Dropbox のオンラインのみのファイルは 1 枚ごとにダウンロードを待ち、1 枚ずつでは 136 枚で 1 分を超えた）。進み具合は `get_status` の `importing`（`{done, total}`）で、画面は取り込みの間だけ 0.5 秒ごとに読んで下の 1 行に出す。
  - 左の上の選ぶ欄（`list_library`、`open_library`、`open_history`）で、履歴と取り込んだデータを切り替える。開くと `State.view` を `Origin::Bundle` にして、`list_sessions`、`list_tracks`、`export_bundle` が DB の代わりにそれを読む（`app/imported.rs`）。`open_history(null)` で元の履歴に戻す。
  - 削除（`delete_library`）は確かめてから `userData/library/<id>` を消す。出していたら元の履歴に戻す。ID は `library` の中の 1 階層のフォルダ名だけを受け、一覧にあるものだけを開く・消す。
  - 一覧は `data.json` の更新時刻と大きさが変わるまで要約を覚える（`Application.library_cache`）。取り込みと削除は `library_write` で 1 つずつ行う（取る順は `library_write` → 状態）。
  - 開始時刻は書き出したときの `played_time_sec` で求める（今の設定は使わない）。アートワークはそのフォルダの中から、DB のときと同じ確認（フォルダの中、jpg と png、2 MiB 以下）で読む。DJ 名は書き出したときの名前を既定にする。
  - 一覧の曲の出どころは `State.tracks_origin`、セトリ編集・画像化は `PreviewState.played` と `artwork` に持つ。`view` を変えても、一覧を読み直すまで（プレビューは開き直すまで）は前の出どころのまま書き出す。
  - 履歴は曲から作り直す（曲数は取り込んだ曲だけ）。ID か時刻の読めない曲、重なる ID は除いて知らせる。`format_version` が新しいものは読まない。
- HTML セトリの保存はセトリ編集・画像化の画面だけ（メインの右クリックには無い）。設定の `htmlTemplate` は読み書きだけ残している。
- セトリ編集・画像化：右上の「編集・画像化…」か右クリックの「セトリ編集・画像化…」で別ウィンドウ（`ui/preview.html`）を開く。「編集」と「画像」のタブ。
  - 「元に戻す」（Ctrl+Z）と「やり直す」（Ctrl+Y）は `edit_preview` に `{undo: true}`、`{redo: true}` を送る。`PreviewState` に `PreviewEdits` の履歴を最大 100 回分持つ。編集をすべて戻す操作も 1 回。取り消し後に別の変更が確定したら、やり直しの履歴を消す。
  - 「見本から選ぶ」はテンプレートの選択欄と同じ一覧を使い、名前と分類で絞る。テンプレートの管理と共通の `show_template` で架空の 12 曲を描く。画面の近くの見本だけを読み込み、同時に頼むのは 3 件まで。
  - 編集（`app/edits.rs`、`edit_preview`）：文字の上書き（曲名、アーティスト、アルバム、ジャンル、レーベル、コメント、BPM、キー）と、経過の変更（その曲から後ろをすべて同じだけずらす。基準の曲より前の曲は不可、前の曲より前は不可）。基準の曲の経過（`lead`。1 曲目を 0:10 にするなど）は、曲の時刻を変えずに 0:00 の位置だけを前にずらす（`ExportRequest.lead`。開始時刻は変わらない）。最初の曲が 0:00 より後なら、YouTube は `0:00 Intro` の行、CUE は `INDEX 00 00:00:00` を足して、完了の通知で知らせる（経過を直すときには尋ねない。決定 2026-12-28）。`PreviewState` の中だけで持ち、DB にも設定にも書かない。開き直すと消える。
  - 書き出しはすべて編集を当てた曲で行う：画像、HTML（`save_preview_html`）、YouTube、Mixcloud CUE、CSV、JSON（`copy_preview_export`、`save_preview_export`）。DJ 名はこの画面の入力欄の値（初期値は設定の DJ 名）。
  - 画面の JS は、編集を 1 つずつ順に送り（`state.editQueue`）、画像のタブなら送り終えてから画像を作り直す。編集のタブにいる間は作り直さず、画像のタブへ移るときと、画像か HTML を書き出すときに `ensureFrame` で作り直す（`editRev` と `shownRev` が違えば古い）。画像のタブを隠すときも、枠は画面の外で描き続ける（大きさを測るため）。
  - `get_preview` は 1 つずつ動かす（`load` の `loadQueue`。並べると設定に保存する順が入れ替わりうる）。待っている分は、同じ項目を変えるものどうしだけまとめる。
  - アートワークは、開いている間に 1 枚 1 回だけ画面へ渡す（2026-12-28）。`get_preview` に `artworkKnown`（受け取り済みの数）を付けると、HTML には目印（`ArtworkLoader::mark`）が入り、まだ渡していない分だけが `artwork` に来る。画面は `blob:` の URL にして目印と置き換える（`fillArtwork`）。毎回 data URI で埋めると、300 曲で 100 MB を超えて 2 秒ほどかかった。保存する HTML は、これまでどおり data URI で埋める。
  - 直した値が受け付けられなかったら（`state.rejected`）、次の書き出しを 1 回止めて知らせる。
  - 書き出しは、送っている編集、タイトルと DJ 名、始めてある読み直し（テンプレート、列）が済むのを待ってから行う（`run`）。
  - テンプレートは 59 種。`default`、`rekordbox`、`emo-dark`、`emo-light` と、2026-12-14 に足した `playlist`、`flyer`、`harmonic`、`receipt`、`liner`、`cassette`、2026-12-20 に足した Electro Swing 向けの `swing-deco`、`swing-marquee`、`swing-shellac`、`swing-speakeasy`、`swing-playbill`、`swing-dancecard`、Kawaii Future 向けの `kawaii-magical`、`kawaii-sticker`、`kawaii-profile`、2026-12-27 に足した音楽ジャンル別の 40 種（`house-`、`techno-`、`dnb-`、`hiphop-`、`citypop-`、`hard-`、`anison-`）。由来は `docs/DESIGN.md` の「足したテンプレート」「Electro Swing 向けのテンプレート」「Kawaii Future 向けのテンプレート」「音楽ジャンル別のテンプレート」。emo の 2 種はアートワークをカードの背景に薄く敷く（ぼかしと膜で文字を読めるようにする）。
    - 出力の期待値（`tests/snapshots/expected/`）があるのは最初の 4 種だけ。同梱のテンプレートを変えたら、期待値の同じ行も直す。後から足した 55 種は `tests/export_snapshots.rs` の決まりごとの検査だけ。
    - テンプレートは外部の資源を読めないので、書体は Windows に入っているものだけを使う。
  - 上のバーは 2 段：書き出し（右上）と、名前とテンプレート。項目の選択と列の幅を戻すは「表示する項目」の面（`toggleColumns`）、倍率はその右の選ぶ欄、HTML とテキストの形式は「ほかの形式」のメニューに入れる（決定 2026-12-25。`docs/DESIGN.md`）。
  - 列の幅は、表のテンプレートの `th[data-col]` の境界を、親のページに重ねたつまみでドラッグして変える。広げた分だけ本文と画像の幅も広げる。
  - テンプレート、隠した列、列幅は `settings.json` の `previewTemplate` と `previewLayouts`（テンプレートごと）に保存する。前の版が `previewLayouts` に書いた `keyNotation` は読まずに捨てる。
  - キー表記は設定の `keyNotation`（`alphanumeric` = 8A が既定、`classic` = Am）で、メイン画面の一覧とセトリに効かせる。CSV、JSON、CUE は元の値。BPM の整数化はセトリだけ。
  - 撮影は `capture.rs`。WebView2 の `CallDevToolsProtocolMethod("Page.captureScreenshot")` で iframe の範囲を撮る。結果の大きさには表示の拡大率が掛かるので、画面が渡す `pixelRatio`（`devicePixelRatio`）で割って頼み、1 回で済ませる。幅が違ったときだけ補正して撮り直す。
  - 撮影は WebView2 の表示を一時的に撮る範囲へ切り替えるので、ウィンドウの中身が一瞬変わって見える。表示の幅も広がるので、その間はページの幅を今の幅にとどめる（上のバーの折り返しが変わると、枠がずれて画像の下に帯が出る。2026-12-28）。画面の JS は撮る前に `freeze_preview(true)` で今の見た目の静止画をウィンドウに重ね（`freeze.rs`。クリックは素通し、UI スレッドで作って消す）、元の見た目に戻してから `freeze_preview(false)` で外す。保存ではダイアログを閉じるまで重ねたまま。読み直しとウィンドウを閉じたときにも外す。
  - テンプレートの `<meta name="mixliner:width|mixliner:columns|mixliner:hidden">` と `data-col` で、幅と切り替えられる列を決める。
  - どのテンプレートも、日付の横にセットの開始時刻（`{{set_start}}`。`render_html` の `common` で、日付と同じ最初の曲から作る）を `<span class="st" data-col="set_start">` で出す。`mixliner:columns` の先頭の列 `set_start`（「セットの開始時刻（日付の横）」）で切り替え、既定で出す（決定 2026-12-20）。同梱のテンプレートを足すときも入れる。
  - 曲ごとの時刻は、どのテンプレートも経過（`offset`）だけを最初から出し、開始時刻（`start`）は `mixliner:hidden` に入れる（決定 2026-12-27。開始は日付の横にあるため）。`tests/export_snapshots.rs` が確かめる。前の版で項目を選んだテンプレートは、`previewLayouts` に残っている選択が優先される。
  - テンプレートを選ぶ欄は、見出しで区切る（`<optgroup>`。サブメニューにはしない。決定 2026-12-20）。見出しはテンプレートの `<meta name="mixliner:group">`（`export::template_group`）で、`get_preview` の `templateGroups` に `[{label, names}]` で出す（`app/templates.rs` の `grouped_names`）。順は、ユーザーのフォルダのもの（「自分のテンプレート」。同梱と同じ見出しを書いていてもここ。決定 2026-12-27）、ユーザーが書いた独自の見出しを名前の順、`GROUP_ORDER`（基本、印刷物、エモ、Electro Swing、Kawaii Future、音楽ジャンルの 7 つ）。同梱のテンプレートを足すときは、必ず `mixliner:group` を書く。出力には関わらない（meta の行がそのまま出るだけ）。
- セトリと Rewind の「SNS 投稿の準備…」（決定事項 29）。`ui/share.js` で画像の見本、本文、ハッシュタグを出す。`open_share_composer` は `app/share.rs` の `ShareLink` で X か Bluesky の固定 URL に本文だけを付け、`Host::open_composer` で開く。`copy_share_text` は本文だけをコピーする。画像は個別のボタンで `copy_preview_image` または `copy_ranking_image`（1〜3 枚目、横長の 0）を呼ぶ。ダイアログを閉じず、撮影中は `body.capturing` で背景の幕ごと透明にする。URL や本文をログや設定に出さない。実画面の確認は、架空のデータと `MIXLINER_DEV_CLIPBOARD` を指定した debug 版で行い、`clipboard.txt`、`clipboard.png`、`share-url.txt` を見る。外部の投稿画面は開かない。
- Rewind（1 年のまとめ。2026-12-28。`docs/requirements.md` の決定事項 23）：左の一覧の下の「Rewind」の行か、メニューの「表示」→「Rewind（1 年のまとめ）…」で別ウィンドウ（`ui/ranking.html`、ラベル `ranking`）を開き、「まとめ画像」「データ」「よく掛けた曲」の順に 3 つのタブを出す。最初は画像全体をウィンドウに収める。画面の倍率（全体、1 枚の幅 720 px、原寸）にかかわらず、書き出しは原寸に固定する。コードの中の名前（`ranking`、設定のキー）は、覚えたウィンドウの位置と選んだ件数を引き継ぐため、前のまま。
  - 複数ソフトでの集計（決定事項 27）。初回は `get_ranking` に `sources: "saved"` を渡す。設定の `rewindSources` がなければすべて、`"main"` はメインに追従、配列は選んだソフト。手動変更では `rememberSources: true` を付け、集計できた場合だけ保存する。全選択に戻したら設定のキーを省く。期間変更と F5 は応答の `selectedSources` を使い、メインに合わせるときは `sources` を省く。取り込んだデータは単独で、設定に影響しない。Traktor は設定で決まる 1 版だけ。`breakdown` にソフトごとの件数と時刻補正を出す。
  - `app/combined.rs` は履歴 ID をソフトごとに分け、期間中の曲だけを開始時刻にそろえ、曲名・アーティストが一致したものをソフト間で結ぶ。ミックス名を落とさず、1 ソフト内の別 ID を結ばない。全期間の `Play` は記録時刻を保ち、`rewind_with_delays` が個別の補正を使う。合算はメモリ上のみ。メインの曲や出力に使う ID は変えない。
  - 最初の期間（2026-12-29）：画面は `get_ranking` に `period: "auto"` を渡す。12 月はその年、1 月は前の年（`ranking::season_year`。表示の時刻帯）、ほかの月と、その年の履歴が無いときは直近 1 年。応答の `period` に決まった期間が入る。
  - 左の一覧の下の行（`app.js` の `renderRewindLink`）：`get_status` の `rewind`（`{year, seen}`。`year` はほかの月なら null）で、「Rewind 2026」のように年が出る間は印と名前を少し大きくし（`has-year`）、開くまでは名前にも色を付ける（`is-new`）。その年に開いたことは `open_ranking` が `settings.json` の `rewindSeenYear` に書く。年を付けるのは、Rewind を開いたときに集計する履歴（保存した `rewindSources`）にその年の曲があるときだけ（`get_rewind_year`。表示中の履歴とは限らない。ほかのソフトの履歴も読むので `list_sessions` に混ぜない）。無ければふだんの名前のまま、表示中の履歴が 1 つも無ければ行を出さない。お知らせ、バッジ、動きは足さない（決定）。
  - まとめの集計は `rewind.rs`（純粋関数）。DJ した回数は HistoryID でなく、30 分以上の空きで区切ったまとまりのうち 20 分以上のもの（`BREAK_SECONDS`、`MIN_DJ_SECONDS`）。`get_ranking` の `rewind` で返す。活動歴と前の期間のために、`history::list_plays` で全期間の時刻と ID だけを読む（年の一覧もここから作る）。
  - カレンダーは `ui/calendar.js`（描くのと、キーで移る先を返すだけ）。日を押すと `open_ranking_day` → `Host::show_session` で、メインを前に出して `opensession` のイベントを送り、`app.js` の `showSession` がその履歴を開く。受けるのは、最後の集計のカレンダーにある履歴だけ。メインに追従中に別のデータに切り替えたら `source_changed`。対象を指定したときは、集計中のキーを元のソフトと履歴のキーに戻し、`opensession` の `{key, source}` で知らせる。取り込んだデータを開いた後、または対象の Traktor の版が違えば開かない。
  - このウィンドウだけは所有者（メイン）を付けない（`open_child`）。付けると常にメインより手前に出て、開いた履歴を隠すため。メインを閉じれば一緒に閉じる。
  - よく掛けた曲の集計は `ranking.rs`（純粋関数）。曲は `content_id` でまとめ、掛けたセットの数で数える（1 つの HistoryID の中の重複は 1 回。HistoryID の無い記録は開始日ごとに 1 セット）。同じセット数は同じ順位。期間は開始時刻（記録時刻 − 再生時間設定）と表示の時刻帯で区切る（月の一覧と同じ）。
  - 画面からの処理は `app/ranking.rs`。指定した履歴か、今の `view` から読み、最後の結果を `State.ranking` に持つ。テキストのコピー（`ranking_text`）と画像（撮影はセトリ編集・画像化と同じ `Host::capture`、`Host::freeze` にウィンドウの種類を渡す）。直した内容は持たないので、閉じる前に確かめない。
  - 登録日は `djmdContent.StockDate`（rekordbox の「追加日」。2026-12-20 に実 DB のコピーで確かめた。`docs/rekordbox-history.md`）。`PlayedTrack.date_added` に持ち、データ一式にも `date_added` で書く。期間の中で追加した曲に NEW の印は付けない（古い曲を後から買ったことが分かるため。決定 2026-12-21）。
  - ジャンルは出さない（rekordbox の欄は当てにならないため）。よく掛けた曲の画像（`templates/ranking/` の 4 種）は 2026-12-29 に外した。
  - まとめ画像は「夜明けまで」の 3 枚組（DJ 時間とヒートマップ、BPM × KEY、曲名で描く年）。1 枚が 1080 × 1620 px、3 枚を横につないで 3240 × 1620 px。集計は export/rewind_image/、描画は ui/rewind-art.js。docs/rewind-sets.html の見本にも同じスクリプトを埋め込む。図案の決まりは docs/DESIGN.md の「1 年のまとめのテンプレート」。
    - settings.json に rewindBackground（night、noon、dusk）、rewindHeatmap（day、week）、rewindDjs（DJ 回数を入れるか。既定は false）を保存する。旧版の rankingTemplate は読まず、週ごとの選択と DJ 回数の設定は引き継ぐ。1 枚目の回数は「データ」と同じ rewind.djs を使い、0 回のときは省く。
    - DJ 名が空なら、画像の保存・コピーの前に 3 枚共通の名前を尋ねる。ui/ranking.js の djChoice は未回答なら null、名前なしを選んだら空文字、一時的な名前ならその文字列。履歴の出どころが変わったときは引き継がない。自分の履歴で「設定にも保存」を選んだときだけ update_ranking_layout に djName を渡し、設定済みの別の名前は上書きしない。
    - save_ranking_image は part が "set" なら 3 枚を選んだ場所の新しいフォルダにまとめて保存する。保存・コピーとも、0 なら 3 枚を横につないだ 1 枚、1〜3 ならその 1 枚。撮影時は表示倍率とスクロールを取り除く。
  - テキストのコピーの件数（10／20／30）は `rankingCount`。
- テンプレートの管理（2026-12-27。`docs/requirements.md` の決定事項 21）：メニューの「表示」→「テンプレートの管理…」（`open_template_manager`）か、セトリ編集・画像化の「カスタマイズ…」（`manage_template`。今のテンプレートを選んで開く）で別ウィンドウ（`ui/templates.html`、ラベル `templates`）を開く。テンプレートを AI に作り変えてもらう依頼文を作り、返ってきた答えを取り込む。アプリから AI には接続しない。
  - 依頼文の決まった部分は `resources/template-prompt.txt`。使える名前の表は `export/html.rs` の `COMMON_FIELDS`、`ROW_FIELDS` から作る。差し込む名前を足したら、そこにも意味を書く（`render_html` と一致しないと単体テストが落ちる）。依頼文に曲や履歴の情報を入れない。
  - HTML を自分で編集（2026-12-30。`edit_template_html`）：同梱のものは `userData/templates/` にコピーを作って `previewTemplate` にし、自分のものはそのまま、`Host::reveal_file` でフォルダに示す。隣に「書き方.txt」（`template_ai::writing_guide`。依頼文の決まった部分から作る。見出しの名前で切り出すので、`template-prompt.txt` の見出しを変えたら合わせる）を置く。
  - ほかのアプリにいる間だけ、自分のテンプレートを選んでいれば 1 秒ごとに `template_files_stamp`（更新時刻と大きさだけ。中身は読まない）を見て、変わったら読み直す（`templates.js` の `watch`）。使えなくなっても選択を変えない（`state.broken`）。
  - 答えの読み取りと確認は `export/template_ai.rs`（純粋関数）。`problem` は使えない理由、`warnings` は使えるが気になる点。同梱のテンプレートはすべて指摘なしで通ること（単体テスト）。
  - 見本は `app/sample.rs` の架空の 12 曲で描く。DB は読まない。
  - 保存、名前の変更、削除は `app/template_manager.rs`。画面から受けるのは名前だけで、書くのと消すのは `userData/templates/` の直下の `.html` だけ。同梱と同じ名前と、Windows の予約名では保存しない。保存したら `previewTemplate` をそれにし、名前の変更と削除でも `previewTemplate` と `previewLayouts` を合わせて直す。
  - 開いているときに開き直すと、読み直さずに前に出すだけ（書きかけの文を消さない）。閉じるときは確かめない。
- 未実装：OBS の録音との突き合わせ、Spotify の曲名の補完。
- 見た目の決定事項は `docs/DESIGN.md`。

### 構成

| 場所 | 内容 |
|---|---|
| `src-tauri/src/rb/` | DB を開く（`db.rs` が唯一の場所）、スキーマ、値の整形、パス、鍵の取得 |
| `src-tauri/src/source.rs` | DB の場所、鍵の解決、読むたびに開いて閉じる。読み取り中に `-wal` ができたら読み直す |
| `src-tauri/src/history.rs` | セッション（HistoryID ごと）と曲の一覧 |
| `src-tauri/src/cache_db.rs`、`src-tauri/sql/cache/*.sql` | Mixliner 専用の再作成可能な SQLite キャッシュ |
| `src-tauri/src/file_history.rs`、`virtualdj.rs`、`traktor.rs` | ファイル履歴の共通処理と各ソフトの解析 |
| `src-tauri/src/serato.rs` | Serato DJ の履歴（セッションと曲の一覧） |
| `src-tauri/src/timing.rs` | 時刻の補正、時刻帯、相対時間の書式 |
| `src-tauri/src/ranking.rs` | よく掛けた曲の集計、期間、年の一覧、テキスト（純粋関数） |
| `src-tauri/src/rewind.rs` | 1 年のまとめの集計：DJ した回数と時間、日ごと、記録、活動歴（純粋関数） |
| `src-tauri/src/export/` | 出力形式（純粋関数）。`rewind_image/` は Rewind の画像用の集計 |
| `src-tauri/src/artwork.rs` | アートワークを data URI にする |
| `src-tauri/src/keys.rs` | キーの表記（Alphanumeric ⇔ Classic）。DB の `ScaleName` は 2 つの表記が混ざっている |
| `src-tauri/src/capture.rs`、`freeze.rs`、`clipboard.rs` | セトリ画像の撮影、撮影の間にウィンドウへ重ねる静止画、文字列と画像のクリップボードへのコピー |
| `src-tauri/src/app/` | 画面から呼ぶ処理（Tauri に依存しない。ウィンドウや OS の操作は `Host` トレイトで受ける） |
| `src-tauri/src/main.rs` | Velopack の起動時の処理と `host::run` を呼ぶだけ |
| `src-tauri/src/host.rs`、`shell.rs` | 起動、単一起動、ウィンドウの組み立て、WebView の設定、`Host` の実装、画面からの呼び出しの受け口（`commands!`） |
| `src-tauri/src/window_state.rs` | ウィンドウの位置と大きさを覚えて戻す |
| `src-tauri/src/migrate.rs` | 前の名前の設定フォルダを、今の名前のフォルダに写す |
| `src-tauri/src/update.rs` | Velopack（起動時の処理、更新の確認、ダウンロード、適用）。`app/` からは `Host` を通して呼ぶ |
| `src-tauri/capabilities/` | ウィンドウごとに呼べる関数（メイン 21 個、セトリ編集・画像化 15 個、Rewind 9 個、テンプレートの管理 12 個。`show_template` はセトリ編集・画像化とテンプレートの管理で共通。`open_share_composer` と `copy_share_text` はセトリ編集・画像化と Rewind で共通） |
| `src-tauri/tests/` | 統合テスト。`common/mod.rs` が架空の DB を作る。`snapshots/` は出力の期待値（Python 版で作った） |
| `ui/` | 画面（`index.html` がメイン、`preview.html` がセトリ編集・画像化、`ranking.html` が Rewind、`templates.html` がテンプレートの管理、`common.js` がどれでも使う関数） |
| `scripts/` | `with-target.mjs`（cargo をリポジトリの外のビルド先で動かす）、`dev-demo.mjs`（デモの DB を作って debug 版を起動する。DB は `src-tauri/examples/demo_db.rs` が作る）、`build-release.mjs`（配布用の exe を作る。後ろの引数は `tauri build` に渡す）、`release-local.mjs`（Velopack の配布物を `dist/velopack/` に作る）、`dist-dev.mjs`（開発版を Dropbox の更新元に置く）、`installed-app.mjs`（この PC のインストール版を止める・起動する）、`hidden-desktop.mjs` と `cdp.mjs`（確認のための起動を別のデスクトップで行い、CDP で操作する。`webview2-app` スキルの写しなのでコメントは英語のまま）、`vpk-pack.mjs`（`vpk pack` の呼び出し。2 つで共通）、`release-info.mjs`（版、リポジトリ、CHANGELOG の節を読む） |
| `tools/` | `make_icon.py`（アイコンを作る）、`golden_fixture.py`（架空の DB を作る）。開発時だけ使う Python のスクリプト |

v0.1.0（Python 版）と、出力（テストの期待値 `tests/snapshots/expected/` は Python 版で作った）をバイト単位で同じに保つ。コメントの「Python と同じ」はこのため。`py_*`、`nt_*` の関数は Python の標準の関数と同じ結果を返すためのもの。

- settings.json は、2026-11-26 から Python 版と同じ形に保つことをやめた。前の版（Python 版を含む）が書いたファイルは読める（知らないキーは無視し、無いキーは既定値）が、ここで書いたファイルを前の版が読めることは求めない。
- key.dpapi は、Python 版が保存したものをそのまま読める形のまま（変える理由が無いため）。

- 例外：2026-12-27 の改名で、出力の中のツール名（`mixliner`）と、HTML の `mixliner:`、`data-mixliner-` を変えた。期待値は、前の期待値の同じ語だけを置き換えた。
- 例外：2026-12-28 に、`emo-dark` と `emo-light` の CSS のコメントから制作のメモを消した（書き出した HTML に残るため）。期待値も同じ所だけを置き換えた。
- 例外：2026-12-28 に、YouTube と CUE の警告の文「基準より前に始まった N 曲を…」を「0:00 より前に始まった N 曲を…」に変えた。期待値も同じ語だけを置き換えた。
- 例外：JSON は 2026-11-26 にキー（`meta.dj_name`、`tracks[].end_utc`）を足した（ランダムダンスの集計に使う。`docs/output-formats.md`）。既存のキーと値は同じ。期待値は行を足して直した。

### 画面との境界

- 画面は `window.__TAURI__.core.invoke(名前, { args: [...] })` で呼ぶ。引数は位置の配列のまま渡し、`app/mod.rs` の `dispatch` が名前ごとに受け取る。
- 呼べる関数は次の 4 か所で一致させる（`tests/guards.rs` が検査する）：`build.rs` の `commands`、`host.rs` の `commands!`（関数の定義と `generate_handler!` を 1 つの一覧から作る）、`app/mod.rs` の `MAIN_COMMANDS` / `PREVIEW_COMMANDS` / `RANKING_COMMANDS` / `TEMPLATES_COMMANDS`、`capabilities/*.json`。capabilities のファイルを足したら、`tauri.conf.json` の `app.security.capabilities` にも名前を足す（無いと、そのウィンドウからは何も呼べない。これも `tests/guards.rs` が検査する）。
- 画面には自作の関数だけを許す。Tauri やプラグインの権限（`core:` や `dialog:`）は渡さない。保存ダイアログは Rust 側から開く。
- 想定内の失敗は `{ok: false, reason: ...}` で返す。想定外の失敗（panic）は固定のエラーに変え、中身を画面へ渡さない。
- コマンドは UI スレッドの外で動かす（`#[tauri::command(async)]`）。DB の読み取りや保存ダイアログで画面を止めないため。撮影だけは `with_webview` で UI スレッドへ渡す。
- `app/` は、ロックを持ったまま `Host` の関数や DB の読み取りを呼ばない。
- 選ぶたびに DB を読むもの（曲の一覧、Rewind の期間）は、画面の側で `newestOnly`（`common.js`）を通し、1 つずつ、待っている分は最後の 1 つだけを読む。

### WebView の設定（`host.rs`）

- InPrivate。保存先は `%LOCALAPPDATA%\mixliner\wv2` で、起動時と終了時に消す。
- 同梱の画面（`http://tauri.localhost`）と `about:blank`、`about:srcdoc`（セトリの iframe）以外へは移動させない（`navigation_allowed`。単体テストあり）。新しいウィンドウとダウンロードは拒否する。
- 既定の右クリックメニュー、ブラウザのショートカットキー、ステータスバーは無効。メインの F5 と右クリックは画面の側で受ける。入力欄の右クリックメニュー（コピー・貼り付け）も出ない（Ctrl+C/V で足りるので戻さない。決定 2026-12-04）。
- WebView2 を使えないときは、`shell::WEBVIEW_ERROR` を出して終わる。ランタイムが無いことは組み立ての前に確かめ、メインのウィンドウを作れなかったことは `setup` の中で受ける（`setup` がエラーを返すと、Tauri は panic で終え、`build()` の Err には来ない）。
- 描画プロセスが落ちたら読み直す（`recover_from_crash`。10 秒のうちに続けて落ちたら読み直さない）。セトリの編集はアプリの側にあるので戻る。
- 最小化の間の描画は止めていない。動き続ける表示が無く、使うのは 30 秒ごとの `get_status` だけのため。動き続ける表示を足すなら、`windows-app-perf` スキル（作者の手元のもの）の方法で止める。
- 画像の枠（`#frame`）は見るだけで、マウスもフォーカスも受けない（`pointer-events: none`、`tabindex="-1"`）。受けると、F5 などが画面に届かず、テンプレートのリンクも動く。
- 拡大（Ctrl+ホイール、ピンチ）は止める（`zoom_hotkeys_enabled(false)`。セトリ画像の撮影の幅がずれないように）。`tests/guards.rs` が確かめる。
- 画面の側でも、マウスの戻る・進むボタン、中ボタン、Ctrl+ホイール、入力欄以外のドラッグ、入力欄への文字以外のドロップを止める（`common.js` の `guardBrowserBehavior`。すべてのウィンドウで呼ぶ）。右クリックのメニューとブラウザのキー（F5、F7、Ctrl+P など）もここで重ねて止める。`harden` の設定は最初の移動より前に入れたものだけが効き、子ウィンドウでは間に合う保証が無いため。
- 文字を選べるのは、入力欄、トースト、版の行（`.about-build`）だけ。Chromium は開いた `<dialog>` の文字を既定で選べるようにし、`body` の `user-select: none` が効かないので、`dialog` にも指定している（2026-12-27 に実画面で確かめた）。入力欄以外の Ctrl+A も止める。`tests/ui.rs` が確かめる。
- テンプレートの管理を閉じたら、開いた元のウィンドウへフォーカスを戻す（`templates_from_preview`）。テンプレートの管理の所有者はメインなので、何もしないとメインが前に出る。
- 子ウィンドウを「あるか調べて、無ければ作る」のは `opening` のロックの中で行う（ダブルクリックで 2 つできないように）。作る間は UI スレッドを待つので、UI スレッドからは取らない。
- Enter や Esc を見るキーの処理は、IME の変換中（`isImeKey`）には何もしない。
- 操作（キー、フォーカス、スクロール、Esc）の決まりは `docs/DESIGN.md` の「操作」。一覧や欄を作り直す処理を足すときは、フォーカスとスクロールの位置を残す。項目をマウスで光らせるときは `isRealMove` を見る（描き直すと、止まっているマウスにも動きのイベントが来る）。
- ウィンドウは最初の読み込みが終わるまで隠す。ウィンドウと WebView の地の色は、作るときに設定の `theme` に合わせて、`ui/styles.css` の `--bg`（ライト `#e9ecf1`、ダーク `#101318`）から選ぶ（`shell::window_background`）。`system` なら OS のアプリのテーマ（レジストリの `AppsUseLightTheme`）を読み、値が無ければライト、読めなければダーク。色を変えたら `shell.rs` と CSS をそろえる（`tests/ui.rs` が確かめる）。
- 画面のテーマ（設定の `theme`。`system`、`light`、`dark`。2026-12-28）：選ぶのはメニューの「表示」（`chooseTheme`。`set_settings` に `theme` だけを渡す。今の値は `get_status` の `theme`）。`Host::set_theme` が `AppHandle::set_theme` を呼び、タイトルバーが変わる。明るさが変わったウィンドウに来る `ThemeChanged` で、地の色と、ページの `<html data-theme>` を変える（`theme_script`）。最初の値は `initialization_script` で渡し、`ui/theme.js` が最初の描画より前に付ける。CSS と JS は `data-theme` だけを見て、`prefers-color-scheme` は使わない（InPrivate の WebView2 は、アプリが指定した明るさをそこに反映しない。2026-12-28 に実機で確かめた。`tests/ui.rs` が検査する）。ウィンドウごとの `theme` は指定しない（指定すると、アプリ全体の変更が効かなくなる）。
- CSP を付ける（`tauri.conf.json`）。テンプレートの `<style>` のため、`style-src` だけ `'unsafe-inline'` を許す。`img-src` は `data:` と、画面が作る `blob:`（セトリ編集・画像化のアートワーク）まで。
- ページの中身は CPU で描く（`BROWSER_ARGS` の `--disable-gpu-rasterization`。2026-12-28）。GPU では、初めて出すテンプレートのたびに画面全体が 0.1〜0.3 秒止まり、起動のたびに繰り返す（GPU プロセスの描画の確定が初回だけ長い。シェーダーのコンパイルと、その結果を残さない InPrivate のためと考えられる）。外すときは、初めて出すテンプレートを続けて切り替え、フレームの間隔を測ってから決める。`tests/guards.rs` が確かめる。
- セトリの iframe は `sandbox="allow-same-origin"` で、テンプレートのスクリプトは動かない（コンソールに「Blocked script execution in 'about:srcdoc'」と出るのは、Tauri が差し込むスクリプトが止められているためで、正常）。

### 鍵の取得

1. 保存済みの鍵（DPAPI。`userData/key.dpapi`）
2. `options.json` の `dp` を Blowfish で復号
3. 設定の鍵の取得元 URL（https のみ。既定は `resources/default-key-sources.json`）
4. 1〜3 がすべて失敗したときだけ、設定の「データベースの鍵」から手で入力する

- 起動時に別スレッドで解決を始める。
- 実 DB を開けた鍵だけを保存する。
- `SQLITE_NOTADB` が 3 回続いたら、2 からやり直す。
- `PRAGMA key` には、パスフレーズから導いた鍵（raw key の形）を渡す（`rb/kdf.rs`）。DB は読むたびに開き直すので、SQLCipher に任せると毎回 PBKDF2 を 256,000 回まわす。導いた鍵は最後の 1 つだけをメモリに持ち、塩（ファイルの先頭 16 バイト）かパスフレーズが変われば導き直す。鍵と同じく、ファイルとログに出さない。
- DPAPI の entropy はこのツール専用で、Now Playing の `key.dpapi` とは共有しない。Python 版が保存した `key.dpapi` はそのまま読める。
- Blowfish は自前の実装（`rb/key/blowfish.rs`）。鍵の長さの扱いが一般のクレートと合わないため。

### コマンド

手順（必要なもの、ビルド先、開発用の環境変数、架空の DB、アイコン、画面と exe の確かめ方）は `docs/development.md`。README は使う人向けで、開発の手順は書かずに `docs/development.md` へリンクする。ここには AI が守る決まりだけを書く。

- `cargo` は直接呼ばない。必ず `npm run` を使う（`npm run dev`、`dev:demo`（rekordbox のない環境でデモの DB を読んで起動する。ルートの `dev-demo.bat` からも呼べる）、`test:rust`、`clippy`、`fmt:check`、`build`、`release:local`、`dist:dev`、`notices`、`cargo -- <引数>`）。`scripts/with-target.mjs` が、ビルド先をクラウド同期フォルダの外の `%LOCALAPPDATA%\mixliner\target` に向け、exe に入るパスからユーザー名を取り除く。
- 確かめるためにアプリを起動するときは、別のデスクトップで開き（`scripts/hidden-desktop.mjs`）、CDP で操作する。最小化で起動しない（前面に出て、人の入力を奪う）。終わったら閉じる。
- `tauri dev` は使わない（「同梱の画面以外へ移動させない」制限に止められて何も出ない）。`ui/` を変えたら起動し直す。
- `npm run build` は `%ProgramData%\mixliner\target` でビルドする（OpenSSL がビルド先のパスを exe に埋め込むため）。できた exe にユーザー名を含むパスがあれば失敗する。
- ターミナルの現在のフォルダのドライブ文字の大文字小文字（`d:` と `D:`）を変えない。変わると全体のビルドのやり直しになる。
- 実行した PC の rekordbox の設定を読む確認（`--test real_env -- --ignored`）は、ふだんは走らせない。
- 開発用の環境変数 `MIXLINER_DEV_*` を読むのは `runtime.rs` の `dev_env` だけ。release ビルドでは無視する。

## 絶対に守ること

Now Playing と同じ。

- `master.db` は読み取り専用（`file:...?mode=ro`）で開く。書き込み系 SQL や PRAGMA（rekey・journal_mode・checkpoint）は使わない。
- rekordbox のフォルダにファイルを作らない。`-wal` のない DB を `mode=ro` だけで開くと、`-wal` と `-shm` が作られて残る。
  - そのため、`-wal` がないとき（rekordbox の終了後）は `mode=ro&immutable=1` で開く。WAL もロックも使わず、本体だけを読む。
  - 読んでいる間に `-wal` ができたら（rekordbox が起動した）、その結果は捨てて読み直す（`source.rs`）。
- 鍵をコード・ログ・画面・出力ファイルに出さない。
- 実 DB での確認はコピーを使う。
- `Pioneer/rekordbox6/rekordbox3.settings` は読むだけ。読むのは `playedTime` だけ。
- Serato の `master.sqlite` も同じ決まりで開く（`open_database` だけ。読み取り専用、`-wal` が無ければ `immutable=1`）。Serato のフォルダにもファイルを作らない。`%LOCALAPPDATA%\Serato` のほかのファイルは開かない（`Streaming\Keystore` と `Serato DJ\user_tokens.json` には認証の情報があると見られる）。
- VirtualDJ と Traktor のフォルダにファイルを作らない。必要な履歴、VirtualDJ の曲情報、設定だけを `shell::open_history_file` で読み取り専用・読み書きと削除を共有して開く。`license.dat`、`tracklist.txt`、`collection.nml`、音楽ファイルを開かない。設定から取り出すのは `historyDelay` と `Transport.PlayedStateDelay` だけ。設定本文・パーサーのエラーを画面やログに出さない。実データはコピーで試し、テスト・デモは架空のデータを使う。
- `master.db` の隣の `share` のアートワークは読むだけ。`artwork.rs` で share の中にあること（実パス）、拡張子（jpg、png）、2 MiB 以下を確かめる。
- HTTP サーバーを持つ場合は、既定で `127.0.0.1` のみに bind する。

## 時刻の扱い（このツールの中心）

- `djmdSongHistory.created_at` は UTC（`2026-11-01 03:27:19.630 +00:00` 形式、ミリ秒まで）。表示時に変換する。既定の表示は PC の時刻帯（取れなければ Asia/Tokyo）。
- rekordbox は「再生時間設定」（例：15 秒）だけ再生してから履歴に行を追加する。Serato は「Serato DJ の履歴」のとおり別。再生開始時刻は `created_at - playedTime` で求める。**この式は未検証**（`docs/rekordbox-history.md` の「検証が必要な仮説」）。
- VirtualDJ は `lastplaytime`（UTC）、Traktor は `STARTDATE` と `STARTTIME`（PC の時刻帯。表示設定と別）を UTC にしてから補正する。手動（`virtualdjDelay`、`traktorDelay`）、設定ファイル、初期値（45 秒、10 秒）の順。初期値を仮定したら知らせる。Serato の 20 秒未満の除外を使わない。
- 並べ替えは `created_at` で行う。rowid の順と `created_at` の順が逆転する行がある。
- 補正に使った `playedTime` の値は、出力した履歴と一緒に保存する。設定は後から変わるため。

## 規約

- コメントは日本語、識別子は英語。
- 依存を追加する場合は理由をコミットメッセージに書く。
- 文字コードは常に明示する（日本語版 Windows の既定は cp932）。
- ルートに置くファイルは、その場所でないと動かないものだけにする。設定ファイル（ツールの設定）は `config/` に置く。
- `node_modules` や `.venv` を作ったら、中身を入れる前に、同期の対象から外す（Dropbox なら `com.dropbox.ignored` に `1` を設定する）。`src-tauri/target` はクラウド同期フォルダの中に作らない。
- 画面から呼べる関数を足すときは、「画面との境界」の 4 か所をそろえる。
- キャッシュ用の書き込み SQL は `src-tauri/sql/cache/` にだけ置き、`cache_db.rs` だけで使う。`src-tauri/src` に書き込み系の SQL、`println!`、鍵らしい値、鍵の取得元のホスト名を書かない（`tests/guards.rs` が検査する）。
- `tests/guards.rs` は、`unsafe`、環境変数の読み取り（`ENV_READERS`）、`option_env!`（`lib.rs` の `APP_PACK_VERSION` だけ）、ファイルに書く API（`WRITE_FILES`）を使うファイルを決めた一覧と比べる。増やすときは、rekordbox のフォルダに書かないことなどを確かめてから一覧に足す。
- ファイルを一時ファイルに書いてから置き換えるのは `json_file::write_file_atomic` だけで行う（置き換えが一瞬掴まれたら試し直す）。
- `app/` は settings.json を書くとき、状態のロックの中で写しを取り、離してから書く。書く順番は `settings_write` のロックで守る（取る順は `settings_write` → 状態）。
