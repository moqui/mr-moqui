"""Regenerate the Moqui web, desktop and Android icons with cargo-tauri and Pillow."""

import io
import struct
import subprocess
import tempfile
from pathlib import Path

from PIL import Image, ImageOps


ROOT = Path(__file__).resolve().parents[1]
WEB = ROOT / "runtime/components/base/webroot/screen/webroot"
IMAGES = WEB / "images"
DESKTOP = ROOT / "crates/moqui-desktop"
ANDROID = ROOT / "crates/moqui-mobile/gen/android/app/src/main/res"
NAVY = "#212c43"  # The classic wordmark color, behind icons that launchers crop.


def fit(mark, width, height, inner_width, background=None):
    """Center the uncropped mark on its canvas, preserving the interior openings."""
    artwork = ImageOps.contain(mark, (inner_width, height), Image.Resampling.LANCZOS)
    canvas = Image.new("RGBA", (width, height), background)
    canvas.alpha_composite(artwork, ((width - artwork.width) // 2, (height - artwork.height) // 2))
    return canvas.convert("RGB") if background else canvas


def write_icns(master, path):
    # PNG representations at each logical size and scale, including the 16 pt Finder icon.
    sizes = {"icp4": 16, "ic11": 32, "icp5": 32, "ic12": 64, "ic07": 128,
             "ic13": 256, "ic08": 256, "ic14": 512, "ic09": 512, "ic10": 1024}
    chunks = []
    for kind, size in sizes.items():
        png = io.BytesIO()
        master.resize((size, size), Image.Resampling.LANCZOS).save(png, "PNG")
        data = png.getvalue()
        chunks.append(struct.pack(">4sI", kind.encode("ascii"), 8 + len(data)) + data)
    payload = b"".join(chunks)
    path.write_bytes(struct.pack(">4sI", b"icns", 8 + len(payload)) + payload)


def main():
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.run(["cargo", "tauri", "icon", str(IMAGES / "pwa-icon.svg"),
                        "-p", "2048", "-o", tmp], check=True)
        with Image.open(Path(tmp) / "2048x2048.png") as image:
            master = image.convert("RGBA")
    mark = master.crop(master.getbbox())

    for name, size in (("32x32", 32), ("64x64", 64), ("128x128", 128),
                       ("128x128@2x", 256), ("icon", 512)):
        master.resize((size, size), Image.Resampling.LANCZOS).save(DESKTOP / "icons" / (name + ".png"))
    ico_sizes = [(size, size) for size in (16, 24, 32, 48, 64, 256)]
    master.save(DESKTOP / "icons/icon.ico", sizes=ico_sizes)
    write_icns(master, DESKTOP / "icons/icon.icns")

    master.save(WEB / "favicon.ico", sizes=[(16, 16), (32, 32), (48, 48)])
    fit(mark, 114, 114, 114).save(WEB / "MoquiLogo100.png")
    fit(mark, 120, 96, 120).save(IMAGES / "MoquiLogoSmall.png")
    for size in (192, 512):
        master.resize((size, size), Image.Resampling.LANCZOS).save(IMAGES / f"pwa-icon-{size}.png")
    (DESKTOP / "splash/icon.png").write_bytes((IMAGES / "pwa-icon-192.png").read_bytes())
    # The entire mark fits inside the maskable icon's central 80%-diameter circle.
    fit(mark, 512, 512, 312, NAVY).save(IMAGES / "pwa-icon-maskable-512.png")
    fit(mark, 180, 180, 136, NAVY).save(IMAGES / "apple-touch-icon.png")

    for density, scale in (("mdpi", 1), ("hdpi", 1.5), ("xhdpi", 2),
                           ("xxhdpi", 3), ("xxxhdpi", 4)):
        folder = ANDROID / f"mipmap-{density}"
        size = int(48 * scale)
        master.resize((size, size), Image.Resampling.LANCZOS).save(folder / "ic_launcher.png")
        fit(mark, size, size, int(36 * scale)).save(folder / "ic_launcher_round.png")
        # Leave room for the launcher's mask and motion on the 108 dp foreground layer.
        layer = int(108 * scale)
        fit(mark, layer, layer, int(50 * scale)).save(folder / "ic_launcher_foreground.png")


if __name__ == "__main__":
    main()
