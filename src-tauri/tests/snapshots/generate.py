"""出力形式の期待値（スナップショット）を Python 版から作る。

注意：Python 版（src/rsr）は削除済み。この期待値は、v0.1.0（Python 版の最後）の src/rsr で作った。
作り直すには、その版を取り出して（git worktree などで）元のリポジトリの Python 環境で実行する。
2026-12-27 に Mixliner へ改名したとき、期待値の中のツール名と `rsr:`、`data-rsr-` を `mixliner` に置き換えた。
作り直したら、同じ置き換えが要る。

`cases.json` の入力（曲と、出力の条件）を Python 版の `rsr.export` に渡し、結果を
`expected/` に書く。Rust 側のテスト（`src-tauri/tests/export_snapshots.rs`）は同じ
`cases.json` から同じ入力を作り、出力がファイルとバイト単位で一致することを確かめる。

実行（元のリポジトリの Python 環境で。出力先は、このファイルがある作業ツリー）:

    cd <元のリポジトリ>
    PYTHONUTF8=1 uv run python <作業ツリー>/src-tauri/tests/snapshots/generate.py

出力ごとに 2 つのファイルを作る。
- `expected/<id>.out`   ファイルに書くバイト列（`text.encode(encoding)`。utf-8-sig なら BOM つき）
- `expected/<id>.json`  `file_name`、`warnings`、`encoding`（失敗したときは `error` に ValueError の文言）

改行が変換されないよう、すべてバイナリで書く。実行のたびに `expected/` を作り直す。
テンプレートは作業ツリーの `templates/setlist/*.html` を `read_text` で読む（改行は LF になる）。
"""

from __future__ import annotations

import json
import shutil
import sys
from pathlib import Path

from rsr.export import FORMATS, ExportRequest, render
from rsr.export.common import Layout
from rsr.model import PlayedTime, PlayedTrack
from rsr.timing import parse_created_at

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
EXPECTED = HERE / "expected"
TEMPLATES = ROOT / "templates" / "setlist"


def build_track(raw: dict) -> PlayedTrack:
    created = parse_created_at(raw["created_at"])
    assert created is not None, raw["created_at"]

    def number(key: str) -> float | None:
        value = raw.get(key)
        return None if value is None else float(value)

    return PlayedTrack(
        song_history_id=raw["id"],
        rowid=raw.get("rowid", 0),
        history_id=raw.get("history_id"),
        track_no=raw.get("track_no"),
        content_id=raw.get("content_id"),
        created_at_utc=created,
        title=raw.get("title"),
        artist=raw.get("artist"),
        album=raw.get("album"),
        genre=raw.get("genre"),
        label=raw.get("label"),
        key=raw.get("key"),
        bpm=number("bpm"),
        length_seconds=number("length_seconds"),
        spotify_track_id=raw.get("spotify_track_id"),
        encrypted_fields=tuple(raw.get("encrypted_fields", [])),
        image_path=raw.get("image_path"),
        rating=raw.get("rating"),
        comment=raw.get("comment"),
        release_year=raw.get("release_year"),
        play_count=raw.get("play_count"),
        remixer=raw.get("remixer"),
        composer=raw.get("composer"),
        original_artist=raw.get("original_artist"),
        my_tags=tuple(raw.get("my_tags", [])),
    )


def artwork(path: str | None) -> str | None:
    """Rust 側のテストと同じ規則の、アートワークの代わり。"/none" で始まる場合は画像なし。"""
    if path is None or path.startswith("/none"):
        return None
    return "data:image/png;base64," + path


def build_layout(raw: dict | None) -> Layout | None:
    if raw is None:
        return None
    return Layout(dict(raw["widths"]), raw["table_width"], raw["body_width"])


def main() -> None:
    cases = json.loads((HERE / "cases.json").read_bytes().decode("utf-8"))
    tracksets = {name: [build_track(t) for t in items] for name, items in cases["tracksets"].items()}
    exported_at = parse_created_at(cases["exported_at_utc"])
    assert exported_at is not None

    if EXPECTED.exists():
        shutil.rmtree(EXPECTED)
    EXPECTED.mkdir()
    # リポジトリの改行の設定に左右されないよう、期待値のフォルダだけ変換しない
    (EXPECTED / ".gitattributes").write_bytes(b"* -text\n")

    written = 0
    for case in cases["outputs"]:
        pt = case["played_time"]
        hidden = case["hidden_columns"]
        request = ExportRequest(
            tracks=tracksets[case["trackset"]],
            played_time=PlayedTime(pt["seconds"], pt["source"]),
            zone_name=case["zone"],
            exported_at_utc=exported_at,
            tool_version=cases["tool_version"],
            base_index=case["base_index"],
            title=case["title"],
            dj_name=case["dj_name"],
            hidden_columns=None if hidden is None else frozenset(hidden),
            artwork=artwork if case["artwork"] else None,
            key_notation=case["key_notation"],
            layout=build_layout(case["layout"]),
        )
        template_text = case["template_text"]
        if case["template"] is not None:
            template_text = (TEMPLATES / f"{case['template']}.html").read_text(encoding="utf-8")
        try:
            result = render(case["format"], request, template_text=template_text)
        except ValueError as exc:
            meta: dict[str, object] = {"error": str(exc)}
        else:
            meta = {
                "file_name": result.file_name,
                "warnings": list(result.warnings),
                "encoding": result.encoding,
            }
            (EXPECTED / f"{case['id']}.out").write_bytes(result.text.encode(result.encoding))
        meta_text = json.dumps(meta, ensure_ascii=False, indent=2) + "\n"
        (EXPECTED / f"{case['id']}.json").write_bytes(meta_text.encode("utf-8"))
        written += 1
    assert [f.id for f in FORMATS.values()] == ["youtube", "mixcloud_cue", "csv", "json", "html"]
    sys.stdout.write(f"{written} outputs -> {EXPECTED}\n")


if __name__ == "__main__":
    main()
