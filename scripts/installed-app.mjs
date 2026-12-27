// この PC にインストールした版（Velopack の %LOCALAPPDATA%\<packId>）を止める・起動する（scripts/dist-dev.mjs で使う）。
// プロセスは名前だけでなく、実行ファイルのパスがインストール先の中にあるかで見分ける
// （開発用のビルド（npm run dev、dev:demo）は同じ名前でも止めない）。
import { spawn, spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { join } from "node:path";

import { MAIN_EXE, PACK_ID } from "./release-info.mjs";

// 穏やかに終わるのを待つ時間。過ぎたら強制終了する
const CLOSE_TIMEOUT_SECONDS = 15;

export function installDir() {
  return join(process.env.LOCALAPPDATA ?? "", PACK_ID);
}

// インストール先の中の、動いているこのアプリを止める。止めたものがあれば true。
// まずウィンドウを閉じるよう頼み（WM_CLOSE。終了時の後始末を通る）、終わらなければ強制終了する。
export function stopInstalledApp() {
  const script = `
$ErrorActionPreference = 'Stop'
$dir = $env:MIXLINER_INSTALL_DIR.TrimEnd('\\') + '\\'
$name = [System.IO.Path]::GetFileNameWithoutExtension($env:MIXLINER_MAIN_EXE)
function Get-Installed {
  @(Get-Process -Name $name -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and $_.Path.StartsWith($dir, [System.StringComparison]::OrdinalIgnoreCase) })
}
$found = Get-Installed
if ($found.Count -eq 0) { 'none'; exit 0 }
$deadline = (Get-Date).AddSeconds([int]$env:MIXLINER_CLOSE_TIMEOUT)
while ((Get-Date) -lt $deadline) {
  $left = Get-Installed
  if ($left.Count -eq 0) { 'closed'; exit 0 }
  # セトリ編集・画像化のウィンドウが前にあると、そちらだけが閉じる。メインが閉じるまで繰り返し頼む
  # 調べた後に終わったプロセスでは例外になる。次の周で見直すので無視する
  foreach ($p in $left) { try { $p.Refresh(); [void]$p.CloseMainWindow() } catch {} }
  Start-Sleep -Milliseconds 500
}
$left = Get-Installed
foreach ($p in $left) { try { Stop-Process -Id $p.Id -Force } catch {} }
'killed'
`;
  const result = spawnSync("powershell", ["-NoProfile", "-NonInteractive", "-Command", script], {
    encoding: "utf8",
    env: {
      ...process.env,
      MIXLINER_INSTALL_DIR: installDir(),
      MIXLINER_MAIN_EXE: MAIN_EXE,
      MIXLINER_CLOSE_TIMEOUT: String(CLOSE_TIMEOUT_SECONDS),
    },
  });
  if (result.status !== 0) {
    console.error(`動いているアプリを止められませんでした。\n${result.stderr ?? ""}`);
    process.exit(1);
  }
  const outcome = result.stdout.trim().split(/\r?\n/).pop();
  if (outcome === "killed") console.log(`${CLOSE_TIMEOUT_SECONDS} 秒で終わらなかったので、強制終了しました。`);
  return outcome !== "none";
}

// インストールした版を起動する（このスクリプトの終了を待たせない）。
export function startInstalledApp() {
  const exe = join(installDir(), "current", MAIN_EXE);
  if (!existsSync(exe)) {
    console.error(`${exe} がありません。起動しませんでした。`);
    return;
  }
  const child = spawn(exe, [], { detached: true, stdio: "ignore", cwd: join(installDir(), "current") });
  child.unref();
}
