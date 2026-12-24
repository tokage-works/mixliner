# 開発の手順

ビルド、テスト、配布物の作り方とリリースの手順。使い方は [README](../README.md)、構成と決まりは [AGENTS.md](../AGENTS.md)。

## 必要なもの

- Windows と WebView2 ランタイム
- [Rust](https://rustup.rs/)（MSVC。版は `rust-toolchain.toml` で固定していて、rustup が自動で使う）と Microsoft C++ Build Tools
- Node.js（Tauri の CLI とビルド用のスクリプトに使う）
- [Strawberry Perl](https://strawberryperl.com/)（`C:\Strawberry` に入れる）
  - DB の暗号（SQLCipher）に使う OpenSSL を、同梱のソースからビルドするために要る。
  - 場所は `.cargo/config.toml` の `OPENSSL_SRC_PERL` で指定している。Git Bash に付いてくる perl では失敗する。
- 依存を変えて `THIRD-PARTY-NOTICES.md` を作り直す（`npm run notices`）ときだけ：[cargo-about](https://github.com/EmbarkStudios/cargo-about)（`cargo install cargo-about --locked`。0.9.3 で確かめた）。crate が手元に無いと言われたら、先に `npm run cargo -- fetch --manifest-path src-tauri/Cargo.toml` を実行する
- 架空の DB やアイコンを作り直すときだけ：[uv](https://docs.astral.sh/uv/)（Python）
- 配布物を手元で作るときだけ：.NET SDK 8 以降と、Velopack の CLI（`dotnet tool restore` で、`.config/dotnet-tools.json` に固定した版の `vpk` が入る。スクリプトは `dotnet vpk` で呼ぶ）

## 準備

```
npm install
```

Tauri の CLI が `node_modules` に入る。クラウド同期のフォルダ（Dropbox など）で作業するなら、`node_modules` を同期の対象から外してから実行する。

## コマンド

`cargo` は直接呼ばず、`npm run` を使う。

```
npm run dev                # debug 版をビルドして起動する
npm run dev:demo           # rekordbox のない環境で、デモの DB を読む debug 版を起動する（下の「デモの DB で起動する」）
npm run test:rust          # テスト
npm run clippy             # lint（警告はエラー）
npm run fmt:check          # 整形の確認（直すときは cargo fmt --manifest-path src-tauri/Cargo.toml）
npm run build              # 配布用の exe を dist/ に作る
npm run release:local      # npm run build の後、Velopack の配布物を dist/velopack/ に作る（アップロードしない）
npm run dist:dev           # 開発版を作って Dropbox の更新元に置き、この PC に入れる（下の「開発版を自分の PC に配る」）
npm run notices            # 第三者のライセンスの一覧（THIRD-PARTY-NOTICES.md）を作り直す
npm run manual             # テストユーザー向けの使い方を、画像を埋め込んだ HTML（dist/manual.html と韓国語版の dist/manual-ko.html）にする
npm run cargo -- <引数>    # 任意の cargo のコマンド
```

- `npm run dev` は `cargo run` で起動する。`tauri dev` は使わない。画面を開発用のサーバーから配信するので、「同梱の画面以外へ移動させない」制限に止められて何も出ない。
- 画面のファイル（`ui/`）は exe に埋め込まれる。`ui/` を変えたら起動し直す。
- 依存を変えたら `npm run notices` を走らせる。
- 一部のテストだけ：`npm run test:rust -- --test guards`（禁止事項の静的な検査）、`npm run test:rust -- --test ui`（画面の静的な検査）。
- 実行した PC の rekordbox の設定を読む確認は、ふだんは走らせない：`npm run test:rust -- --test real_env -- --ignored --nocapture`。
- 初回のビルドは OpenSSL を含むので 10 分ほどかかる。
- GitHub Actions（`.github/workflows/ci.yml`）は、`main` への push と pull request で、Windows で `fmt:check`、`clippy`、`test:rust` を動かす。
- ワークフローのアクションはコミットの SHA で固定し、行末にタグをコメントで書く。SHA は `gh api repos/<所有者>/<アクション>/commits/<タグ> --jq .sha` で取る。

## ビルド先

ビルドの出力はリポジトリの外に置く。どちらも、exe にユーザー名を含むパスを入れないための決まり。

| コマンド | ビルド先 |
|---|---|
| `npm run build` 以外 | `%LOCALAPPDATA%\rekordbox-setlist-recorder\target`（`scripts/with-target.mjs`） |
| `npm run build` | `%ProgramData%\rekordbox-setlist-recorder\target`（`scripts/build-release.mjs`。`RSR_RELEASE_TARGET_DIR` で変えられる） |

- `scripts/with-target.mjs` は、Rust が exe に埋め込むパスのうち、ホームフォルダを `~`、プロジェクトのフォルダを `.` に置き換える。
- OpenSSL は自分のビルド先のパスを exe に埋め込み、これは置き換えられない。そのため `npm run build` は、ユーザー名を含まない `%ProgramData%` でビルドする。
- `npm run build` は、できた exe にユーザー名を含むパスがあれば失敗する。問題なければ `dist\rekordbox-setlist-recorder.exe` にコピーする。配布物は、この exe を Velopack で包んだもの（下の「リリース」）。
- `npm run build` は、ビルド日時、コミット、未コミットの変更の有無を JSON にして環境変数 `RSR_BUILD_INFO` で渡す（`src-tauri/build.rs` が exe に入れる）。メインメニューの「ヘルプ」→「rekordbox Setlist Recorder について…」に「v0.5.0 · ビルド 0AX2Z · 7ca7ba0」の形で出る。ビルドの記号は、2026-01-01 UTC からの分を 36 進の大文字 5 桁にしたもの（時刻に戻すときは、2026-01-01 UTC に `parseInt("0AX2Z", 36)` 分を足す）。未コミットの変更を含めば「未コミットの変更あり」が付く。`npm run dev` などでは「開発中のビルド」と出る。パスは入れない。
- ターミナルの現在のフォルダのドライブ文字の大文字小文字（`d:` と `D:`）が変わると、全体のビルドのやり直しになる（パスの置き換えの指定が変わるため）。いつも同じ書き方で `cd` する。

## リリース

配布物は Velopack で作る：Setup（`RekordboxSetlistRecorder-win-Setup.exe`）、ポータブル版（`RekordboxSetlistRecorder-win-Portable.zip`）、更新用の `RekordboxSetlistRecorder-<版>-full.nupkg`（2 つ目の版からは差分の `-delta.nupkg` も）、`releases.win.json` など。

1. 版を上げる：`package.json`、`package-lock.json`（2 か所）、`src-tauri/Cargo.toml`。`src-tauri/Cargo.lock` は次のビルドで変わる。`tauri.conf.json` には版を書かない（Cargo.toml の版を使う）。package.json と Cargo.toml の版が違うと `scripts/release-info.mjs` が止める。
2. `CHANGELOG.md` の `## 未リリース` を `## <版> - <日付>` にする。この節の中身が Release の説明になる。
3. 手元で確かめる：`npm run release:local`。`dist/velopack/` に同じ版があれば止まるので、作り直すときは `dist/velopack/` を消す。
4. コミットして main を push し、CI が通ってから `v<版>` のタグを push する。`.github/workflows/release.yml` が、版の確認、同じコミットの main の CI が成功したことの確認（動いていれば待つ。無い・失敗なら止める）、`npm run build`、前の版の取得、`vpk pack`、`vpk upload github` をして Release を公開する。整形・lint・テストは CI に任せ、リリースでは繰り返さない。
5. BOOTH の商品のファイルを、Release の `RekordboxSetlistRecorder-win-Setup.exe` に差し替える。BOOTH から入れた PC も、その後の更新は GitHub の Releases から届く。差し替えが遅れても、古い Setup で入れた PC は起動後に新しい版へ更新される。

- パッケージ ID は `RekordboxSetlistRecorder`。アプリの名前と同じにすると、アンインストールで `%LOCALAPPDATA%\rekordbox-setlist-recorder`（WebView2 の一時フォルダと開発用のビルド先）ごと消されるため。
- 版は `src-tauri/Cargo.toml` の `version`、更新の取得元は同じファイルの `repository`。アプリは `env!("CARGO_PKG_REPOSITORY")`、スクリプトとワークフローは `scripts/release-info.mjs` で読む。
- タグの版と `Cargo.toml` の版が違うとき、`repository` がワークフローのリポジトリと違うとき、`CHANGELOG.md` の節が無い・空のときは、ワークフローが止まる。
- `vpk` の版（`.config/dotnet-tools.json`。ワークフローも `dotnet tool restore` でこれを入れる）は、`src-tauri/Cargo.toml` の `velopack` の版にそろえる。グローバルに入れた `vpk` は使わない（ほかのアプリ用に別の版のことがある）。
- 更新を確かめるのは Velopack で入れたもの（Setup とポータブル版）だけ。debug 版や、exe だけを置いて起動したときは確かめない。
- `vpk pack` は `--framework webview2` を付ける（`scripts/vpk-pack.mjs`）。WebView2 ランタイムの無い PC では、Setup が先にランタイムを入れる。ポータブル版は入れない。
- Release の公開の途中（アップロード）で失敗したら、残った下書きの Release だけを消し（タグは残す）、ワークフローの失敗したジョブを再実行する。下書きが残っていると、同じ版の Release があるとして何度でも止まる。
- `v*` のタグは消したり付け替えたりしない。間違えたら版を上げて出し直す（インストール済みの PC は、同じ版の中身が変わっても取り直さない）。

## 開発版を自分の PC に配る

GitHub に Release を出さずに、自分の PC（Dropbox で同期している PC）のインストール版を、今の作業ツリーの版にする。

```
npm run dist:dev                  # 作って置き、この PC にも入れる
npm run dist:dev -- --no-install  # 作って置くだけ
```

1. 版を `Cargo.toml` の版の patch を 1 つ上げ、`-dev.<UTC の年から秒まで>` を付けたものにする（例：`0.3.1-dev.20261204081450`）。日時が新しいほど上の版になり、次に出す `0.3.1` よりは下になる。
2. cargo の feature `dev-feed` を付け、環境変数 `APP_PACK_VERSION` に版を渡して `npm run build` と同じビルドをする。画面とログに出る版もこの版になる。
3. `vpk pack --channel dev` で `dist/velopack-dev/` に作る。
4. `<Dropbox>\.rekordbox-setlist-recorder\releases\` の中身を入れ替える。`releases.dev.json` は最後に置く。Dropbox の場所は Dropbox アプリの `info.json` から求める（アプリの `src-tauri/src/update.rs` と同じ決まり）。
5. `--no-install` が無ければ、この PC のインストール版（`%LOCALAPPDATA%\RekordboxSetlistRecorder` の中の exe）が動いていれば閉じるよう頼み（15 秒で終わらなければ強制終了）、`RekordboxSetlistRecorder-dev-Setup.exe --silent` で入れる。止めたなら起動し直す（`scripts/installed-app.mjs`）。開発用のビルド（`npm run dev`、`dev:demo`）は、同じ名前でもパスが違うので止めない。止めるのはビルドと配置が済んでから。

- `dev-feed` 付きの版は、GitHub ではなく Dropbox のフォルダから更新を探す（起動の 20 秒後と、その後 10 分ごと）。見つかったら裏でダウンロードし、更新のボタンを出す。押さずに閉じたら、次の起動で入る。
- ほかの PC では、何もしなくても、アプリを開いていれば 10 分以内に更新のボタンが出る（Dropbox の同期が済んでいれば）。
- ほかの PC では、最初に 1 回だけ `<Dropbox>\.rekordbox-setlist-recorder\releases\RekordboxSetlistRecorder-dev-Setup.exe` を実行する。GitHub の Releases から入れた版（`win` のチャネル）は `releases.win.json` を探し続けるので、入れ直しが要る。
- `dev-feed` は公開版に入れない。CI のリリースには付けない。Dropbox のフォルダのファイルを人に配らない。
- `dist:dev` は、使い終わった dev-feed 付きの exe を `dist/` から消す（`release:local -- --no-build` で誤って配らないように）。

## 開発用の環境変数

debug 版だけが読む。`npm run build` で作った exe では無視する（読むのは `src-tauri/src/runtime.rs` の `dev_env` だけ）。

| 名前 | 内容 |
|---|---|
| `RSR_DEV_DB_PATH` | 読む DB のパス（架空の DB など） |
| `RSR_DEV_PLAIN_DB` | `1` なら、暗号化していない DB として開く |
| `RSR_DEV_USER_DATA` | 設定などの保存先。WebView2 の保存先は、この値に `-wv2` を付けたフォルダになる |
| `RSR_DEV_CLIPBOARD` | コピーの書き先のフォルダ。指定すると、クリップボードの代わりに `clipboard.txt`（文字）と `clipboard.png`（画像）へ書く（使い勝手のテストで使う） |

## デモの DB で起動する

rekordbox の入っていない PC で画面やセトリ画像を確かめるとき：

```
npm run dev:demo           # デモの DB を作り直して起動する。設定は前回のものを使う
npm run dev:demo -- --reset  # 設定も消してから起動する
```

ルートの `dev-demo.bat` をダブルクリックしても同じ（引数はそのまま渡す。ドライブ文字は大文字にそろえてから動かす）。

- `%LOCALAPPDATA%\rekordbox-setlist-recorder\demo\db` に平文のデモの DB（`master.db` と `share`）を毎回作り直し、`RSR_DEV_DB_PATH`、`RSR_DEV_PLAIN_DB=1`、`RSR_DEV_USER_DATA`（`demo\userdata`）を付けて debug 版を起動する（`scripts/dev-demo.mjs`）。
- 実際の rekordbox のフォルダ、設定（`%APPDATA%\rekordbox-setlist-recorder`）、鍵には触れない。
- 中身は、テストと同じ架空の DB（2026/10/31、2026/11/01 の回。長い曲名、アートワークの無い曲、暗号化された曲名などの端の場合）に、アートワークつきのデモの回を 2 つ足したもの。作るのは `src-tauri/examples/demo_db.rs`（中身は `src-tauri/tests/common/mod.rs` の `build_demo`）。
  - 2026/11/26 の 10 曲と、前の月の 2026/10/12 の 6 曲（月の切り替えの確かめ用）。
  - 曲の長さは 4〜8 分のまま、実際にかけた長さ（次の曲までの間隔）は 1〜2 分半にしている。
- rekordbox の「再生時間設定」は読めないので、補正は 0 秒になる。変えるときは設定の画面で指定する。

## テストユーザー向けの使い方

`docs/manual/index.html`（日本語）と `docs/manual/ko.html`（韓国語。アプリの画面は日本語なので、画面の文字は日本語のまま書いて意味を添える）。画像は `docs/manual/images/` で、2 つで共通。中身を変えたら両方をそろえる。exe と一緒に配るときは `npm run manual` で `dist/manual.html` と `dist/manual-ko.html` を作って渡す。

- 画面の写真は、デモの DB（`npm run dev:demo`）で撮る。設定の画面の下の方（`master.db` の場所）は、撮った PC のユーザー名を含むパスが写るので入れない。
- 画面を変えたら、写真と説明が今の画面と合っているか確かめる。

## 架空の DB

```
uv run --no-project --with sqlcipher3-wheels python tools/golden_fixture.py <作業フォルダ> [--key-file <path>]
```

テストは `src-tauri/tests/common/mod.rs` が同じ内容の DB を作るので、テストを走らせるだけなら Python は要らない。

## アイコン

```
uv run --no-project --with pillow python tools/make_icon.py
```

`resources/app.ico` を作り直す。図柄の決定は [DESIGN.md](DESIGN.md) の「アイコン」。

## 画面を確かめる

- 環境変数 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<port>` を付けて起動すると、WebView2 のデバッグ用ポートが開く。外から画面の状態を読める（CDP）。
- debug 版（コンソールアプリ）を `startHidden` で起動すると、アプリが終わるまで `startHidden` が戻らない（起動用の PowerShell の出力をアプリが握るため）。debug 版で確かめるときは、`startHidden` を別の node のプロセス（`spawn(process.execPath, ["--input-type=module", "-e", ...], { detached: true })`）で呼び、pid は exe のパスから探す。その別のプロセスの標準エラーは `"ignore"` にせず、ファイルへ向ける（`"ignore"` では起動しないことがあった。2026-12-21）。`worker_threads` の別スレッドで呼ぶと、起動まで数分かかったり起動しなかったりした（2026-12-20）。インストール版と `npm run build` の exe では起きない。
- 確かめるために起動するときは、Windows の別のデスクトップで開く（`scripts/hidden-desktop.mjs`）。最小化で起動しても、ウィンドウが前面になり、作業中の入力が途切れる。別のデスクトップのウィンドウは見えないので、操作と画面写真は CDP（`scripts/cdp.mjs`）で行い、終わったら `closeWindow` で閉じる。2 つは `webview2-app` スキルのものの写し。

  ```js
  import { startHidden, closeWindow } from "./scripts/hidden-desktop.mjs";
  import { connectPage } from "./scripts/cdp.mjs";

  const pid = startHidden(exe, { env: { WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=9333" } });
  const page = await connectPage(9333);
  await page.run("document.getElementById('build-info').textContent");
  await page.shot("out/main.png");
  closeWindow(pid);
  ```

  - 閉じ忘れると、単一起動のため、後からふつうに起動しても見えないウィンドウが前に出るだけになる。
- 配布用の exe を確かめるとき：exe は開発用の環境変数を無視する。`APPDATA`、`LOCALAPPDATA`、`TEMP` を一時フォルダへ向けて起動する。
  - `APPDATA\Pioneer\rekordbox\master.db` に暗号化した架空の DB を置く。
  - 試験用の鍵を `APPDATA\rekordbox-setlist-recorder\key.dpapi` に保存する。
  - これで実データに触れずに動かせる。操作は上のデバッグ用ポートで行う。
- 使い勝手のテスト（`first-use-usability-test` スキル）は `scripts/ux-probe.config.mjs` を設定ファイルにする。デモの DB を読む debug 版を別のデスクトップで起動し、設定とコピーの結果は使い捨てのフォルダ（`%LOCALAPPDATA%\rekordbox-setlist-recorder\ux-test`）に置く。先に `npm run cargo -- build --manifest-path src-tauri/Cargo.toml --example demo_db --bin rekordbox-setlist-recorder` で作っておく。子ウィンドウはページの中から閉じられないので、課題ごとに `admin stop` と `admin start` で起動し直す。
- 実 DB で確かめるときは、必ずコピーを使う。
