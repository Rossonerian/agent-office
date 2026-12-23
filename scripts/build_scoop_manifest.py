#!/usr/bin/env python3
"""Build a release Scoop manifest from a template, tag, and SHA256SUMS file."""

import argparse
import json
import re
import sys
from pathlib import Path
from urllib.parse import urlparse

SENTINEL = "__GENERATED_AT_RELEASE__"
TAG_RE = re.compile(r"^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$")
BASE_URL_RE = re.compile(
    r"^(https://[A-Za-z0-9.-]+(:[0-9]{1,5})?|http://(127\.0\.0\.1|localhost)(:[0-9]{1,5})?)(/[A-Za-z0-9._~/%-]*)?$"
)
HEX64_RE = re.compile(r"^[0-9a-fA-F]{64}$")


def validate_base_url(url: str) -> str:
    """Validate and normalize --base-url using strict HTTPS/loopback URI rules."""
    if any(ord(c) < 0x20 or ord(c) == 0x7F for c in url) or any(c in url for c in "@?#"):
        raise SystemExit(f"Invalid --base-url: {url!r}")
    trimmed = url.rstrip("/")
    if not BASE_URL_RE.fullmatch(trimmed):
        raise SystemExit(f"Invalid --base-url: {url!r}")
    parsed = urlparse(trimmed)
    if parsed.port is not None and not (1 <= parsed.port <= 65535):
        raise SystemExit(f"Invalid port in --base-url: {url!r}")
    return trimmed


def parse_sums(sums_path: Path) -> dict[str, str]:
    """Parse SHA256SUMS.txt, rejecting malformed hashes or duplicate filenames."""
    sums: dict[str, str] = {}
    for raw_line in sums_path.read_text(encoding="utf-8").splitlines():
        line = raw_line.rstrip("\r").strip()
        if not line:
            continue
        parts = line.split(maxsplit=1)
        if len(parts) != 2:
            raise SystemExit(f"Malformed SHA256SUMS line: {raw_line!r}")
        digest, filename = parts[0], parts[1].lstrip("*").strip()
        if not HEX64_RE.fullmatch(digest):
            raise SystemExit(f"Invalid SHA-256 digest {digest!r} for {filename!r}")
        if filename in sums:
            raise SystemExit(f"Duplicate filename in SHA256SUMS: {filename!r}")
        sums[filename] = digest.lower()
    return sums


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Generate a Scoop manifest from a template, release tag, and SHA256SUMS.txt."
    )
    parser.add_argument("template", type=Path, help="Path to template office_mode.json")
    parser.add_argument("tag", help="Release tag (e.g. v2.1.2)")
    parser.add_argument("sums", type=Path, help="Path to SHA256SUMS.txt")
    parser.add_argument("out", type=Path, help="Output path for generated office_mode.json")
    parser.add_argument("--base-url", default="", help="Override release download base URL")
    args = parser.parse_args()

    if not TAG_RE.fullmatch(args.tag):
        raise SystemExit(f"Invalid release tag: {args.tag!r}")

    if args.base_url:
        base_url = validate_base_url(args.base_url)
    else:
        base_url = f"https://github.com/Rossonerian/agent-office/releases/download/{args.tag}"

    win_name = f"office_mode-{args.tag}-x86_64-pc-windows-msvc.zip"
    sums = parse_sums(args.sums)
    win_hash = sums.get(win_name)
    if not win_hash:
        raise SystemExit(f"Missing Windows SHA-256 entry for {win_name}")

    data = json.loads(args.template.read_text(encoding="utf-8"))
    data["version"] = args.tag[1:]
    data["architecture"]["64bit"]["url"] = f"{base_url}/{win_name}"
    data["architecture"]["64bit"]["hash"] = win_hash

    out_text = json.dumps(data, indent=2) + "\n"
    if SENTINEL in out_text:
        raise SystemExit(f"Generated manifest still contains {SENTINEL}")

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(out_text, encoding="utf-8")


if __name__ == "__main__":
    main()
