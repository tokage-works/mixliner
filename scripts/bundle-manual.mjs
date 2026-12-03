// テストユーザー向けの使い方（docs/manual/ の日本語版と韓国語版）を、画像を埋め込んだ 1 つの HTML にする。
// 出力は dist/manual.html（日本語）と dist/manual-ko.html（韓国語）。exe と一緒にそのまま渡せる。
// 使い方（プロジェクトのルートで）: npm run manual
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const base = join("docs", "manual");
const pages = [
  { source: "index.html", output: "manual.html" },
  { source: "ko.html", output: "manual-ko.html" },
];

let missing = 0;
const bundled = pages.map(({ source, output }) => {
  const html = readFileSync(join(base, source), "utf8").replace(/src="(images\/[\w.-]+\.png)"/g, (match, path) => {
    try {
      const data = readFileSync(join(base, path)).toString("base64");
      return `src="data:image/png;base64,${data}"`;
    } catch {
      console.error(`画像がありません: ${path}（${source}）`);
      missing += 1;
      return match;
    }
  });
  return { output: join("dist", output), html };
});
if (missing > 0) process.exit(1);
mkdirSync("dist", { recursive: true });
for (const { output, html } of bundled) {
  writeFileSync(output, html, "utf8");
  console.log(`作りました: ${output}`);
}
