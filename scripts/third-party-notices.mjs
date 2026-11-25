// 配布物（exe）に入る依存のライセンス一覧 THIRD-PARTY-NOTICES.md を作る。
// 1. cargo-about で crate の一覧とライセンスの全文を作る（設定は config/about.toml、雛形は config/about.hbs）。
// 2. exe に静的にリンクされる C / C++ のコード（OpenSSL、SQLCipher、SQLite、WebView2Loader）の
//    ライセンスの全文を末尾に足す。crate のライセンス欄（Cargo.toml の license）とは別物のため。
//
// cargo-about は cargo metadata を読むだけでビルドはしないので、scripts/with-target.mjs は通さずに直接呼ぶ。
// 結果を毎回同じにするため --offline で動かす（ClearlyDefined などへ問い合わせない）。
// crate が手元にないと失敗するので、そのときは先に npm run cargo -- fetch を実行する。
// 生成物にこの PC のホームのパス（ユーザー名を含む）を入れない。入っていたら失敗にする。
// 使い方（プロジェクトのルートで）: node scripts/third-party-notices.mjs
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const manifest = join(root, "src-tauri", "Cargo.toml");
const output = join(root, "THIRD-PARTY-NOTICES.md");

// 改行を LF にそろえる（crate のライセンスのファイルに CRLF のものがあるため）。
function lf(text) {
  return text.replace(/\r\n?/g, "\n");
}

function run(command, args) {
  const result = spawnSync(command, args, {
    cwd: root,
    encoding: "utf8",
    maxBuffer: 1 << 28,
    stdio: ["ignore", "pipe", "inherit"],
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    console.error(`${command} が失敗しました（終了コード ${result.status}）`);
    process.exit(result.status ?? 1);
  }
  return result.stdout;
}

// crate のソースのフォルダを、cargo metadata の manifest_path から求める。
function crateDirs(names) {
  const metadata = JSON.parse(
    run("cargo", ["metadata", "--format-version", "1", "--offline", "--locked", "--manifest-path", manifest]),
  );
  const dirs = {};
  for (const name of names) {
    const found = metadata.packages.filter((p) => p.name === name);
    if (found.length !== 1) {
      console.error(`${name} が依存に 1 つだけあるはずが、${found.length} 個あります`);
      process.exit(1);
    }
    dirs[name] = { dir: dirname(found[0].manifest_path), version: found[0].version };
  }
  return dirs;
}

function readText(path) {
  return lf(readFileSync(path, "utf8")).trim();
}

// SQLite のソースの先頭にある、著作権を放棄する旨の文（blessing）を取り出す。
function sqliteBlessing(sourcePath) {
  const source = lf(readFileSync(sourcePath, "utf8"));
  const start = source.indexOf("The author disclaims copyright");
  const endMark = "never taking more than you give.";
  const end = source.indexOf(endMark, start);
  if (start < 0 || end < 0) {
    console.error("SQLite のソースに blessing の文が見つかりません");
    process.exit(1);
  }
  return source
    .slice(start, end + endMark.length)
    .split("\n")
    .map((line) => line.replace(/^\*\*\s?/, ""))
    .join("\n")
    .trim();
}

// WebView2LoaderStatic.lib のライセンス。webview2-com-sys の crate にはライセンスの文が入っていないので、
// Microsoft.Web.WebView2（WebView2 SDK）の NuGet パッケージの LICENSE.txt の文を写した
// （1.0.3719.77 と 1.0.4314.35 で同じ文）。
const WEBVIEW2_LICENSE = `Copyright (C) Microsoft Corporation. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * The name of Microsoft Corporation, or the names of its contributors
may not be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.`;

function block(text) {
  return ["````text", text, "````"].join("\n");
}

// crate の版の「+」の後ろ（同梱しているソースの版）を取り出す。
function bundled(version) {
  const plus = version.indexOf("+");
  return plus < 0 ? version : version.slice(plus + 1);
}

function nativeSection() {
  const crates = crateDirs(["openssl-src", "sqlcipher-src", "webview2-com-sys"]);
  const openssl = crates["openssl-src"];
  const sqlcipher = crates["sqlcipher-src"];
  const webview2 = crates["webview2-com-sys"];
  const sqlcipherVersions = bundled(sqlcipher.version);
  return [
    "## 静的にリンクされる C / C++ のコード",
    "",
    "次のコードは crate のビルドで exe に静的にリンクされます。上の crate のライセンスとは別に、それぞれのライセンスに従います。",
    "",
    `### OpenSSL（openssl-src ${openssl.version}、OpenSSL ${bundled(openssl.version)}）`,
    "",
    "SQLCipher の暗号化に使います。ライセンスは Apache License 2.0 です。",
    "",
    block(readText(join(openssl.dir, "openssl", "LICENSE.txt"))),
    "",
    `### SQLCipher（sqlcipher-src ${sqlcipher.version}）`,
    "",
    `同梱の版：${sqlcipherVersions}。ライセンスは BSD 形式です。`,
    "",
    block(readText(join(sqlcipher.dir, "sqlcipher", "LICENSE-sqlcipher"))),
    "",
    "### SQLite（sqlcipher-src に含まれる）",
    "",
    "SQLite は public domain です。ソースの冒頭には、ライセンスの代わりに次の文があります。",
    "",
    block(sqliteBlessing(join(sqlcipher.dir, "sqlcipher", "sqlcipher.c"))),
    "",
    `### WebView2Loader（webview2-com-sys ${webview2.version}）`,
    "",
    "webview2-com-sys に入っている Microsoft の WebView2LoaderStatic.lib が、x86_64-pc-windows-msvc では静的にリンクされます。",
    "",
    block(WEBVIEW2_LICENSE),
    "",
  ].join("\n");
}

const about = run("cargo", [
  "about",
  "generate",
  "--offline",
  "--locked",
  "--config",
  join(root, "config", "about.toml"),
  "--manifest-path",
  manifest,
  join(root, "config", "about.hbs"),
]);

let text = `${lf(about).trimEnd()}\n\n${nativeSection()}`;

// ホームのパスを「~」に置き換え、それでもユーザーのフォルダのパスが残っていたら失敗にする。
const home = homedir();
for (const prefix of [home, home.replace(/\\/g, "/")]) {
  text = text.split(prefix).join("~");
}
const leaked = text.match(/[A-Za-z]:[\\/]+Users[\\/]/i);
if (leaked) {
  console.error("生成物にユーザーのフォルダのパスが残っています");
  process.exit(1);
}

writeFileSync(output, text.endsWith("\n") ? text : `${text}\n`, { encoding: "utf8" });
console.log("THIRD-PARTY-NOTICES.md を作りました");
