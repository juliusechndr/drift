#!/usr/bin/env python3
"""Build the latest.json update manifest from signed release assets.

The in-app updater reads this file from the newest GitHub release. Each
platform entry points at the signed package that cargo-packager produced in
the release bundle job; the app verifies that package's signature with the
public key embedded at build time.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import quote

SEMVER = re.compile(r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$")


def find_exactly_one(files: list[Path], predicate, label: str) -> Path:
    matches = sorted(path for path in files if predicate(path.name))
    if len(matches) != 1:
        names = ", ".join(path.name for path in matches) or "none"
        raise SystemExit(f"expected exactly one {label} asset, found {len(matches)}: {names}")
    return matches[0]


def signature_for(path: Path) -> str:
    signature_path = path.with_name(f"{path.name}.sig")
    if not signature_path.is_file():
        raise SystemExit(f"missing signature for {path.name}: {signature_path.name}")
    signature = signature_path.read_text(encoding="utf-8").strip()
    if not signature:
        raise SystemExit(f"empty signature for {path.name}")
    return signature


def build_manifest(version: str, repository: str, assets_dir: Path) -> dict:
    version = version.strip()
    if version.startswith(("v", "V")):
        version = version[1:]
    if not SEMVER.fullmatch(version):
        raise SystemExit(f"invalid release version: {version!r}")
    if "/" not in repository or repository.startswith("/") or repository.endswith("/"):
        raise SystemExit(f"invalid GitHub repository: {repository!r}")

    files = sorted(path for path in assets_dir.iterdir() if path.is_file())
    # cargo-packager puts the version in installer/AppImage names. Ignore any
    # stale bundles that a reused runner directory might still contain.
    version_token = f"_{version}_"
    selected = {
        "windows-x86_64": (
            find_exactly_one(
                files,
                lambda name: version_token in name and name.endswith("-setup.exe"),
                "Windows NSIS installer",
            ),
            "nsis",
        ),
        "macos-x86_64": (
            find_exactly_one(
                files, lambda name: name.endswith(".app.tar.gz"), "macOS app archive"
            ),
            "app",
        ),
        "linux-x86_64": (
            find_exactly_one(
                files,
                lambda name: version_token in name and name.endswith(".AppImage"),
                "Linux AppImage",
            ),
            "appimage",
        ),
    }

    tag = f"v{version}"
    platforms = {}
    for platform, (path, update_format) in selected.items():
        filename = quote(path.name, safe="")
        platforms[platform] = {
            "signature": signature_for(path),
            "url": f"https://github.com/{repository}/releases/download/{tag}/{filename}",
            "format": update_format,
        }

    return {
        "version": version,
        "pub_date": datetime.now(timezone.utc)
        .replace(microsecond=0)
        .isoformat()
        .replace("+00:00", "Z"),
        "platforms": platforms,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True, help="release version without a leading v")
    parser.add_argument("--repository", required=True, help="GitHub repository, owner/name")
    parser.add_argument("--assets", required=True, type=Path, help="directory with release assets")
    parser.add_argument("--output", required=True, type=Path, help="path for latest.json")
    args = parser.parse_args(argv)

    if not args.assets.is_dir():
        raise SystemExit(f"assets directory does not exist: {args.assets}")
    manifest = build_manifest(args.version, args.repository, args.assets)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {args.output} for version {manifest['version']}")
    for platform, entry in manifest["platforms"].items():
        print(f"  {platform}: {entry['format']} {entry['url']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
