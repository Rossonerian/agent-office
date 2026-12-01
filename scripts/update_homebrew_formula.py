#!/usr/bin/env python3
"""Update a Homebrew tap formula from a release tag and its SHA256SUMS file."""

import re
import sys
from pathlib import Path

TARGETS = (
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-gnu",
)


def main() -> None:
    if len(sys.argv) != 4:
        raise SystemExit(
            "usage: update_homebrew_formula.py <release-tag> <SHA256SUMS.txt> <formula>"
        )

    tag, sums_path, formula_path = sys.argv[1:]
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise SystemExit(f"Expected a semantic version release tag, got {tag!r}")

    sums = {}
    for line in Path(sums_path).read_text().splitlines():
        if not line.strip():
            continue
        digest, filename = line.split(maxsplit=1)
        sums[filename.strip()] = digest

    formula = Path(formula_path)
    lines = formula.read_text().splitlines()
    version_lines = [
        index
        for index, line in enumerate(lines)
        if re.match(r'\s*version\s+"[^"]+"$', line)
    ]
    if len(version_lines) != 1:
        raise SystemExit(f"Expected one formula version line, found {len(version_lines)}")
    lines[version_lines[0]] = re.sub(r'"[^"]+"$', f'"{tag[1:]}"', lines[version_lines[0]])

    for target in TARGETS:
        filename = f"office_mode-{tag}-{target}.tar.gz"
        digest = sums.get(filename)
        if not digest or not re.fullmatch(r"[0-9a-f]{64}", digest):
            raise SystemExit(f"Missing valid SHA-256 for {filename}")

        archive_url = f"office_mode-v#{{version}}-{target}.tar.gz"
        matching_urls = [
            index
            for index, line in enumerate(lines)
            if line.lstrip().startswith("url ") and archive_url in line
        ]
        if len(matching_urls) != 1:
            raise SystemExit(f"Expected one formula URL for {target}, found {len(matching_urls)}")

        checksum_line = matching_urls[0] + 1
        if checksum_line >= len(lines) or not re.match(
            r'\s*sha256\s+"[0-9a-f]{64}"$', lines[checksum_line]
        ):
            raise SystemExit(f"Missing adjacent sha256 for {target}")
        lines[checksum_line] = re.sub(
            r'"[0-9a-f]{64}"$', f'"{digest}"', lines[checksum_line]
        )

    text = "\n".join(lines) + "\n"
    text = text.replace(
        "https://github.com/Rossonerian/office_mode",
        "https://github.com/Rossonerian/agent-office",
    )
    formula.write_text(text)


if __name__ == "__main__":
    main()
