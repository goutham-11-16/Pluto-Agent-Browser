#!/usr/bin/env python3
"""Generate crisp Pluto icon assets for Windows, macOS, Linux, Android, and Android TV."""
from pathlib import Path
import sys
from PIL import Image, ImageDraw, ImageFont

REPO_ROOT = Path(__file__).resolve().parents[2]
ASSETS_DIR = REPO_ROOT / "pluto" / "assets"
ANDROID_DIR = ASSETS_DIR / "android"
LEGACY_ASSETS = REPO_ROOT / "pluto-browser" / "renderer" / "assets"
DOCS_ASSETS = REPO_ROOT / "docs" / "assets"


def crop_squircle_icon(src_path: Path, size: int = 512) -> Image.Image:
    """Crop the centered glass squircle icon from the generated artwork with smooth transparency."""
    img = Image.open(src_path).convert("RGBA")
    w, h = img.size
    # Sample outer border to detect the squircle bounds.
    pixels = img.load()
    bg = pixels[4, 4][:3]
    min_x, min_y, max_x, max_y = w, h, 0, 0
    for y in range(h):
        for x in range(w):
            r, g, b, _ = pixels[x, y]
            if abs(r - bg[0]) + abs(g - bg[1]) + abs(b - bg[2]) > 22:
                if x < min_x:
                    min_x = x
                if y < min_y:
                    min_y = y
                if x > max_x:
                    max_x = x
                if y > max_y:
                    max_y = y
    pad = max(4, int((max_x - min_x) * 0.015))
    min_x = max(0, min_x - pad)
    min_y = max(0, min_y - pad)
    max_x = min(w, max_x + pad)
    max_y = min(h, max_y + pad)
    side = max(max_x - min_x, max_y - min_y)
    cx = (min_x + max_x) // 2
    cy = (min_y + max_y) // 2
    box = (
        max(0, cx - side // 2),
        max(0, cy - side // 2),
        min(w, cx + side // 2),
        min(h, cy + side // 2),
    )
    cropped = img.crop(box).resize((size, size), Image.Resampling.LANCZOS)

    # Apply anti-aliased super-sampled rounded-square alpha mask matching macOS/Win11 icon geometry.
    ss = 4
    mask_hi = Image.new("L", (size * ss, size * ss), 0)
    md = ImageDraw.Draw(mask_hi)
    inset = int(size * ss * 0.03)
    radius = int(size * ss * 0.225)
    md.rounded_rectangle(
        [inset, inset, size * ss - inset - 1, size * ss - inset - 1],
        radius=radius,
        fill=255,
    )
    mask = mask_hi.resize((size, size), Image.Resampling.LANCZOS)
    out = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    out.paste(cropped, (0, 0), mask)
    return out


def make_tv_banner(icon: Image.Image) -> Image.Image:
    """Create a 320x180 Android TV Leanback banner with glass backdrop."""
    w, h = 320, 180
    banner = Image.new("RGBA", (w, h), (16, 18, 24, 255))
    draw = ImageDraw.Draw(banner)
    # Subtle radial cyan-to-indigo diagonal wash matching Rustyfiles dark glass aesthetic.
    for y in range(h):
        t = y / (h - 1)
        r = int(18 + 10 * t)
        g = int(22 + 12 * (1 - t))
        b = int(34 + 20 * (1 - abs(0.5 - t)))
        draw.line([(0, y), (w, y)], fill=(r, g, b, 255))
    # Inner frosted card rim composited cleanly over the dark glass gradient.
    overlay = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    od = ImageDraw.Draw(overlay)
    od.rounded_rectangle([8, 8, w - 9, h - 9], radius=16, fill=(255, 255, 255, 18), outline=(96, 205, 255, 110), width=2)
    banner.alpha_composite(overlay)
    draw = ImageDraw.Draw(banner)
    mark = icon.resize((104, 104), Image.Resampling.LANCZOS)
    banner.alpha_composite(mark, (30, 38))
    try:
        font_title = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", 40)
        font_sub = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 12)
    except OSError:
        font_title = ImageFont.load_default()
        font_sub = ImageFont.load_default()
    draw.text((146, 56), "Pluto", font=font_title, fill=(245, 250, 255, 255))
    draw.text((148, 107), "Fast • Private • Light", font=font_sub, fill=(96, 205, 255, 235))
    return banner


def main() -> None:
    if len(sys.argv) < 2:
        raise SystemExit("Usage: generate_icons.py <source_image>")
    src = Path(sys.argv[1])
    ASSETS_DIR.mkdir(parents=True, exist_ok=True)
    ANDROID_DIR.mkdir(parents=True, exist_ok=True)

    icon_512 = crop_squircle_icon(src, 512)
    icon_512.save(ASSETS_DIR / "icon.png", optimize=True)
    for sz in (256, 128, 64, 32, 16):
        icon_512.resize((sz, sz), Image.Resampling.LANCZOS).save(
            ASSETS_DIR / f"icon-{sz}.png", optimize=True
        )
    # Windows multi-size .ico
    icon_512.save(
        ASSETS_DIR / "icon.ico",
        format="ICO",
        sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )
    # Android adaptive icon foreground & background
    fg = Image.new("RGBA", (432, 432), (0, 0, 0, 0))
    scaled = icon_512.resize((276, 276), Image.Resampling.LANCZOS)
    fg.alpha_composite(scaled, (78, 78))
    fg.save(ANDROID_DIR / "ic_launcher_foreground.png", optimize=True)

    bg = Image.new("RGBA", (432, 432), (16, 18, 24, 255))
    bd = ImageDraw.Draw(bg)
    for y in range(432):
        t = y / 431.0
        bd.line([(0, y), (431, y)], fill=(int(24 - 11 * t), int(28 - 12 * t), int(38 - 16 * t), 255))
    bg.save(ANDROID_DIR / "ic_launcher_background.png", optimize=True)

    banner = make_tv_banner(icon_512)
    banner.save(ANDROID_DIR / "tv_banner.png", optimize=True)

    # Replace bloated legacy 5.4MB assets in pluto-browser and docs so the whole repo stays featherweight
    if LEGACY_ASSETS.exists():
        svg_bytes = (ASSETS_DIR / "pluto-logo.svg").read_bytes()
        (LEGACY_ASSETS / "Pluto.svg").write_bytes(svg_bytes)
        (LEGACY_ASSETS / "pluto-logo.svg").write_bytes(svg_bytes)
        icon_512.resize((256, 256), Image.Resampling.LANCZOS).save(LEGACY_ASSETS / "icon.png", optimize=True)
        (LEGACY_ASSETS / "icon.ico").write_bytes((ASSETS_DIR / "icon.ico").read_bytes())
    if DOCS_ASSETS.exists():
        svg_bytes = (ASSETS_DIR / "pluto-logo.svg").read_bytes()
        (DOCS_ASSETS / "Pluto.svg").write_bytes(svg_bytes)

    print("Generated all Pluto icons cleanly:")
    for p in sorted(ASSETS_DIR.rglob("*")):
        if p.is_file():
            print(f"  {p.relative_to(REPO_ROOT)}: {p.stat().st_size:,} bytes")


if __name__ == "__main__":
    main()
