#!/usr/bin/env python3
"""Capture the preview clip and still of every built-in overlay style.

Renders each style mid-dictation (live text on, a speech-like mic level) on
the one shared backdrop in backdrop.css, at the same size and position, and
writes for each style id:

    src/assets/overlays/{id}.webm   a seamlessly looping clip (VP9, 16:9)
    src/assets/overlays/{id}.webp   the middle frame of that clip

These are what Settings → Visual & Feedback and the setup wizard show. Always
recapture every style together, so the whole grid matches.

Usage (from the repo root, after `npm ci`):

    pip install playwright pillow
    python3 -m playwright install chromium   # or use an installed Chrome with --chrome
    python3 scripts/overlay-capture/capture.py              # every style
    python3 scripts/overlay-capture/capture.py dark_pill    # just these
    python3 scripts/overlay-capture/capture.py --sheet /tmp/sheet.png   # also a contact sheet

Needs ffmpeg on PATH (with libvpx-vp9).
"""

from __future__ import annotations

import argparse
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

from PIL import Image
from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
OUT = REPO / "src" / "assets" / "overlays"
PORT = 5199

# The stage, in CSS pixels. 16:9 like the thumbnails and the wizard preview,
# which draw these with object-fit: cover, so nothing is cropped. Wide enough
# for the widest built-in (Future, 560px) with a margin either side.
STAGE_W, STAGE_H = 720, 405
# Rendered at 2x and scaled down, so text stays crisp at thumbnail size.
SCALE = 2
# What is written: sharp on a HiDPI display at the ~176px thumbnail and the
# ~210px wizard preview, and small enough to bundle.
OUT_W, OUT_H = 640, 360
FPS = 30
WEBP_QUALITY = 88
VP9_CRF = 34


def style_ids() -> list[str]:
    text = (HERE / "styles.ts").read_text()
    return re.findall(r"^\s+(\w+): \w+,$", text, flags=re.M)


def wait_for_server(proc: subprocess.Popen) -> None:
    for _ in range(120):
        if proc.poll() is not None:
            sys.exit("vite exited before serving the harness")
        try:
            urllib.request.urlopen(f"http://localhost:{PORT}/", timeout=1)
            return
        except OSError:
            time.sleep(0.25)
    sys.exit("vite did not start")


def capture(page, style: str, tmp: Path) -> tuple[Path, Path]:
    page.goto(f"http://localhost:{PORT}/?style={style}")
    page.wait_for_function("window.__overlayReady === true", timeout=20000)
    loop_ms = page.evaluate("window.__loopMs")

    # One full period of the harness's animation, frame by frame. Screenshots
    # are taken against the page's own clock, so a slow machine drops frames
    # rather than stretching time.
    frames_dir = tmp / style
    frames_dir.mkdir()
    n = round(loop_ms / 1000 * FPS)
    t0 = page.evaluate("performance.now()")
    for i in range(n):
        target = t0 + i * 1000 / FPS
        page.wait_for_function(f"performance.now() >= {target}", polling="raf")
        page.screenshot(path=str(frames_dir / f"{i:04d}.png"))

    webm = OUT / f"{style}.webm"
    subprocess.run(
        [
            "ffmpeg", "-loglevel", "error", "-y",
            "-framerate", str(FPS), "-i", str(frames_dir / "%04d.png"),
            "-vf", f"scale={OUT_W}:{OUT_H}:flags=lanczos,format=yuv420p",
            "-c:v", "libvpx-vp9", "-crf", str(VP9_CRF), "-b:v", "0",
            "-row-mt", "1", "-an", str(webm),
        ],
        check=True,
    )
    still = OUT / f"{style}.webp"
    Image.open(frames_dir / f"{n // 2:04d}.png").convert("RGB").resize(
        (OUT_W, OUT_H), Image.LANCZOS
    ).save(still, "WEBP", quality=WEBP_QUALITY, method=6)
    return webm, still


def contact_sheet(styles: list[str], path: Path) -> None:
    cols = 2
    rows = (len(styles) + cols - 1) // cols
    sheet = Image.new("RGB", (cols * OUT_W, rows * OUT_H), "black")
    for i, s in enumerate(styles):
        sheet.paste(Image.open(OUT / f"{s}.webp"), ((i % cols) * OUT_W, (i // cols) * OUT_H))
    sheet.save(path)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("styles", nargs="*", help="style ids (default: every built-in)")
    ap.add_argument("--chrome", help="path to a Chrome/Chromium binary instead of Playwright's")
    ap.add_argument("--sheet", type=Path, help="also write a contact sheet of every style's still")
    args = ap.parse_args()

    known = style_ids()
    styles = args.styles or known
    unknown = sorted(set(styles) - set(known))
    if unknown:
        sys.exit(f"unknown style(s) {unknown}; add them to styles.ts first")
    if not shutil.which("ffmpeg"):
        sys.exit("ffmpeg not found on PATH")

    vite = subprocess.Popen(
        ["npx", "vite", "--config", str(HERE / "harness.config.ts")],
        cwd=REPO, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
    )
    try:
        wait_for_server(vite)
        with sync_playwright() as pw, tempfile.TemporaryDirectory() as tmp:
            browser = pw.chromium.launch(executable_path=args.chrome) if args.chrome else pw.chromium.launch()
            page = browser.new_page(
                viewport={"width": STAGE_W, "height": STAGE_H}, device_scale_factor=SCALE
            )
            errors: list[str] = []
            page.on("pageerror", lambda e: errors.append(str(e)))
            for s in styles:
                webm, still = capture(page, s, Path(tmp))
                print(f"{s}: {webm.stat().st_size // 1024} KB clip, {still.stat().st_size // 1024} KB still")
            browser.close()
            if errors:
                sys.exit("page errors:\n  " + "\n  ".join(errors))
        if args.sheet:
            contact_sheet(known, args.sheet)
            print(f"contact sheet: {args.sheet}")
    finally:
        vite.terminate()


if __name__ == "__main__":
    main()
