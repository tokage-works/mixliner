"""アプリのアイコン（resources/app.ico）を作る。

案 C「波形と区切り」：1 本のミックスの波形を、琥珀のキューの印で曲ごとに区切る。
決定事項は docs/DESIGN.md の「アイコン」。

    uv run --with pillow python tools/make_icon.py [--preview <png>]

Pillow はこのスクリプトでだけ使うので、プロジェクトの依存には入れない。
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass, replace
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "resources" / "app.ico"

# 色は docs/DESIGN.md のトークン（暗い地、ダークの accent、ダークの warn）と、地の縁の線
PLATE = (0x16, 0x17, 0x1A, 255)
PLATE_EDGE = (0x3A, 0x3E, 0x45, 255)
WAVE = (0x7E, 0xA6, 0xF5, 255)
CUE = (0xE8, 0xA8, 0x4A, 255)

# 大きいサイズ用の図。64×64 の座標（x, y, 幅, 高さ）
WAVE_BARS = [
    (8, 24, 3, 16),
    (12, 18, 3, 28),
    (16, 22, 3, 20),
    (25, 20, 3, 24),
    (29, 13, 3, 38),
    (33, 17, 3, 30),
    (37, 23, 3, 18),
    (46, 19, 3, 26),
    (50, 15, 3, 34),
    (54, 25, 3, 14),
]
CUE_LINES = [(20.5, 12, 3, 42), (41.5, 12, 3, 42)]
# キューの印の三角（上の辺の左端の x）
CUE_FLAGS = [17, 38]


@dataclass(frozen=True)
class PixelArt:
    """小さいサイズ用のドット絵。縮小すると波形がにじむので、1px 単位で別に描く。"""

    plate: int  # 地の大きさ（px）
    radius: int
    offset: int  # 絵を地の中でずらす量（20px は 16px の絵を 2px 内側に置く）
    bars: tuple[tuple[int, int, int], ...]  # 波形の縦線 (x, 上端の y, 高さ)。幅 1px
    cues: tuple[int, ...]  # キューの縦線の左端の x
    cue_width: int
    cue_top: int  # キューの印（線より 1px ずつ左右に広い横線）の y。縦線はその下から
    cue_bottom: int


PIXEL_16 = PixelArt(
    plate=16,
    radius=3,
    offset=0,
    bars=((2, 6, 4), (4, 4, 8), (8, 3, 10), (12, 5, 6)),
    cues=(6, 10),
    cue_width=1,
    cue_top=2,
    cue_bottom=13,
)
PIXEL_20 = replace(PIXEL_16, plate=20, radius=4, offset=2)
PIXEL_24 = PixelArt(
    plate=24,
    radius=4,
    offset=0,
    bars=((3, 8, 8), (5, 5, 14), (10, 4, 16), (12, 7, 10), (17, 6, 12), (19, 9, 6)),
    cues=(7, 14),
    cue_width=2,
    cue_top=3,
    cue_bottom=20,
)
PIXEL_SIZES = {16: PIXEL_16, 20: PIXEL_20, 24: PIXEL_24}
LARGE_SIZES = [32, 40, 48, 64, 128, 256]
SUPERSAMPLE = 8


def draw_large(size: int) -> Image.Image:
    """64×64 の図を size に縮めて描く（拡大して描いてから縮小し、縁を滑らかにする）。"""
    canvas = size * SUPERSAMPLE
    k = canvas / 64
    image = Image.new("RGBA", (canvas, canvas), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)

    def box(x: float, y: float, w: float, h: float) -> tuple[float, float, float, float]:
        return (x * k, y * k, (x + w) * k - 1, (y + h) * k - 1)

    # 地。暗いタスクバーでも形が分かるように、縁に細い線を引く
    draw.rounded_rectangle(
        box(3, 3, 58, 58), radius=10 * k, fill=PLATE, outline=PLATE_EDGE, width=round(1.5 * k)
    )
    for x, y, w, h in WAVE_BARS:
        draw.rounded_rectangle(box(x, y, w, h), radius=1 * k, fill=WAVE)
    for x, y, w, h in CUE_LINES:
        draw.rounded_rectangle(box(x, y, w, h), radius=1 * k, fill=CUE)
    for left in CUE_FLAGS:
        draw.polygon(
            [(left * k, 8 * k), ((left + 10) * k, 8 * k), ((left + 5) * k, 14 * k)], fill=CUE
        )
    return image.resize((size, size), Image.Resampling.LANCZOS)


def draw_pixel(art: PixelArt) -> Image.Image:
    """ドット絵を描く（縮小しない）。"""
    image = Image.new("RGBA", (art.plate, art.plate), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)
    last = art.plate - 1
    draw.rounded_rectangle((0, 0, last, last), radius=art.radius, fill=PLATE)
    o = art.offset
    for x, y, h in art.bars:
        draw.rectangle((o + x, o + y, o + x, o + y + h - 1), fill=WAVE)
    for x in art.cues:
        right = x + art.cue_width - 1
        draw.rectangle((o + x - 1, o + art.cue_top, o + right + 1, o + art.cue_top), fill=CUE)
        draw.rectangle((o + x, o + art.cue_top + 1, o + right, o + art.cue_bottom), fill=CUE)
    return image


def build() -> dict[int, Image.Image]:
    images = {size: draw_pixel(art) for size, art in PIXEL_SIZES.items()}
    images.update({size: draw_large(size) for size in LARGE_SIZES})
    return images


def save_preview(images: dict[int, Image.Image], path: Path) -> None:
    """各サイズを明るい地と暗い地に並べた確認用の画像を書く（拡大はしない）。"""
    sizes = sorted(images)
    gap = 12
    width = sum(sizes) + gap * (len(sizes) + 1)
    row = max(sizes) + gap * 2
    sheet = Image.new("RGBA", (width, row * 2), (0, 0, 0, 255))
    for index, background in enumerate([(0xF3, 0xF3, 0xF3, 255), (0x20, 0x20, 0x20, 255)]):
        top = row * index
        sheet.paste(background, (0, top, width, top + row))
        x = gap
        for size in sizes:
            y = top + row - gap - size
            sheet.alpha_composite(images[size], (x, y))
            x += size + gap
    sheet.save(path)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--preview", type=Path, help="確認用の PNG の書き出し先")
    args = parser.parse_args()
    images = build()
    largest = images[max(images)]
    others = [images[size] for size in sorted(images) if size != max(images)]
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    largest.save(OUTPUT, format="ICO", sizes=[(s, s) for s in sorted(images)], append_images=others)
    print(f"wrote {OUTPUT.relative_to(ROOT)} ({', '.join(str(s) for s in sorted(images))})")
    if args.preview:
        save_preview(images, args.preview)
        print(f"wrote {args.preview}")


if __name__ == "__main__":
    main()
