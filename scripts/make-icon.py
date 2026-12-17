"""Render a FluentCal PNG with the project's Tauri CLI (install with npm ci)."""

import argparse
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--size", type=int, default=1024, help="PNG width in pixels")
    args = parser.parse_args()
    if args.size < 1:
        parser.error("--size must be positive")

    root = Path(__file__).resolve().parents[1]
    cli = root / "node_modules/@tauri-apps/cli/tauri.js"
    icons = root / "src-tauri/icons"
    # Prefer pixel-aligned artwork for the small Windows tray and taskbar sizes.
    source = icons / f"app-icon-{args.size}.svg"
    if not source.is_file():
        source = icons / "app-icon.svg"

    with TemporaryDirectory() as directory:
        subprocess.run(
            ["node", cli, "icon", source, "-p", str(args.size), "-o", directory],
            cwd=root,
            check=True,
        )
        png = Path(directory) / f"{args.size}x{args.size}.png"
        shutil.copyfile(png, args.output)
    print("saved", args.output)


if __name__ == "__main__":
    main()
