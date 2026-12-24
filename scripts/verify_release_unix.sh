#!/bin/sh
# Native Unix release verifier for office_mode.
# Usage: sh scripts/verify_release_unix.sh <tag> <target> <bundle-dir>
set -eu

if [ "$#" -ne 3 ]; then
    echo "usage: $0 <tag> <target> <bundle-dir>" >&2
    exit 1
fi

TAG="$1"
TARGET="$2"
BUNDLE_DIR="$3"

printf '%s\n' "$TAG" | grep -Eq '^v?[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$' || {
    echo "error: invalid tag: $TAG" >&2
    exit 1
}
VER="${TAG#v}"

[ -d "$BUNDLE_DIR" ] || {
    echo "error: bundle directory not found: $BUNDLE_DIR" >&2
    exit 1
}

ARCHIVE_NAME="office_mode-${TAG}-${TARGET}.tar.gz"
ARCHIVE_PATH="${BUNDLE_DIR}/${ARCHIVE_NAME}"
SUMS_PATH="${BUNDLE_DIR}/SHA256SUMS.txt"

[ -f "$ARCHIVE_PATH" ] || {
    echo "error: archive not found: $ARCHIVE_PATH" >&2
    exit 1
}
[ -f "$SUMS_PATH" ] || {
    echo "error: SHA256SUMS.txt not found: $SUMS_PATH" >&2
    exit 1
}

SCRIPT_DIR="$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)"
INSTALL_SH="${SCRIPT_DIR}/install.sh"
[ -f "$INSTALL_SH" ] || {
    echo "error: install.sh not found: $INSTALL_SH" >&2
    exit 1
}

OS="$(uname -s)"
for cmd in python3 curl tar file; do
    command -v "$cmd" >/dev/null 2>&1 || {
        echo "error: required command not found: $cmd" >&2
        exit 1
    }
done
if [ "$OS" = "Linux" ]; then
    command -v ldd >/dev/null 2>&1 || {
        echo "error: required command not found: ldd" >&2
        exit 1
    }
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/verify_release_unix.XXXXXX")"
SERVER_PID=""
cleanup() {
    if [ -n "$SERVER_PID" ]; then
        kill "$SERVER_PID" >/dev/null 2>&1 || true
        wait "$SERVER_PID" 2>/dev/null || true
    fi
    rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

echo "==> Verifying SHA256SUMS.txt and ${ARCHIVE_NAME}"
EXPECTED_SUM="$(python3 - "$SUMS_PATH" "$ARCHIVE_NAME" <<'PY'
import re
import sys
from pathlib import Path

sums_path = Path(sys.argv[1])
archive_name = sys.argv[2]
raw = sums_path.read_bytes()
if b"\r" in raw:
    raise SystemExit("SHA256SUMS.txt contains CR characters")
lines = [line for line in raw.decode("utf-8").splitlines() if line]
if len(lines) != 5:
    raise SystemExit(f"Expected 5 lines in SHA256SUMS.txt, got {len(lines)}")
seen = {}
for line in lines:
    m = re.fullmatch(r"([0-9a-f]{64})  ([^\s*].*)", line)
    if not m:
        raise SystemExit(f"Malformed SHA256SUMS.txt line: {line!r}")
    digest, fname = m.group(1), m.group(2)
    if fname in seen:
        raise SystemExit(f"Duplicate entry in SHA256SUMS.txt: {fname}")
    seen[fname] = digest
if archive_name not in seen:
    raise SystemExit(f"Missing {archive_name} in SHA256SUMS.txt")
print(seen[archive_name])
PY
)"

if command -v sha256sum >/dev/null 2>&1; then
    ACTUAL_SUM="$(sha256sum "$ARCHIVE_PATH" | awk '{print tolower($1)}')"
elif command -v shasum >/dev/null 2>&1; then
    ACTUAL_SUM="$(shasum -a 256 "$ARCHIVE_PATH" | awk '{print tolower($1)}')"
else
    echo "error: neither sha256sum nor shasum found" >&2
    exit 1
fi

if [ "$EXPECTED_SUM" != "$ACTUAL_SUM" ]; then
    echo "error: SHA-256 mismatch for ${ARCHIVE_NAME} (expected ${EXPECTED_SUM}, got ${ACTUAL_SUM})" >&2
    exit 1
fi

UNPACK_DIR="${TMP_DIR}/unpack"
mkdir -p "$UNPACK_DIR"
tar -xzf "$ARCHIVE_PATH" -C "$UNPACK_DIR"

echo "==> Checking unpacked archive contents"
for req in office office-hook office-desktop LICENSE README.md assets/themes/modern/theme.toml; do
    [ -e "${UNPACK_DIR}/${req}" ] || {
        echo "error: unpacked archive missing ${req}" >&2
        exit 1
    }
done

case "$TARGET" in
    *-apple-darwin)
        for req in \
            "Agent Office.app/Contents/MacOS/office-desktop" \
            "Agent Office.app/Contents/Info.plist" \
            "Agent Office.app/Contents/Resources/assets/themes/modern/theme.toml"
        do
            [ -e "${UNPACK_DIR}/${req}" ] || {
                echo "error: macOS archive missing ${req}" >&2
                exit 1
            }
        done
        ;;
    *-unknown-linux-gnu)
        [ -f "${UNPACK_DIR}/office-desktop.desktop" ] || {
            echo "error: Linux archive missing office-desktop.desktop" >&2
            exit 1
        }
        ;;
esac

check_arch() {
    bin_path="$1"
    file_out="$(file "$bin_path")"
    case "$TARGET" in
        x86_64-*)
            printf '%s\n' "$file_out" | grep -Eq 'x86-64|x86_64' || {
                echo "error: unexpected architecture for ${bin_path}: ${file_out}" >&2
                exit 1
            }
            ;;
        aarch64-*)
            printf '%s\n' "$file_out" | grep -Eq 'aarch64|arm64' || {
                echo "error: unexpected architecture for ${bin_path}: ${file_out}" >&2
                exit 1
            }
            ;;
        *)
            echo "error: unsupported target for arch check: $TARGET" >&2
            exit 1
            ;;
    esac
}

assert_eq() {
    actual="$1"
    expected="$2"
    label="$3"
    if [ "$actual" != "$expected" ]; then
        echo "error: ${label}: expected '${expected}', got '${actual}'" >&2
        exit 1
    fi
}

echo "==> Checking binary architectures, dynamic links, and --version"
for bin in office office-hook office-desktop; do
    bin_path="${UNPACK_DIR}/${bin}"
    check_arch "$bin_path"
    if [ "$OS" = "Linux" ]; then
        if ldd "$bin_path" 2>&1 | grep -q "not found"; then
            ldd "$bin_path" >&2 || true
            echo "error: missing dynamic library dependency for ${bin_path}" >&2
            exit 1
        fi
    fi
    got="$("$bin_path" --version)"
    assert_eq "$got" "${bin} ${VER}" "unpacked ${bin} --version"
done

if [ "$OS" = "Darwin" ]; then
    app_bin="${UNPACK_DIR}/Agent Office.app/Contents/MacOS/office-desktop"
    check_arch "$app_bin"
    got="$("$app_bin" --version)"
    assert_eq "$got" "office-desktop ${VER}" "unpacked Agent Office.app --version"
fi

echo "==> Starting loopback HTTP server"
PORT_FILE="${TMP_DIR}/http.port"
python3 - "$BUNDLE_DIR" "$PORT_FILE" <<'PY' &
import functools
import http.server
import os
import sys
from pathlib import Path

bundle_dir = sys.argv[1]
port_file = Path(sys.argv[2])
handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=bundle_dir)
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
tmp_port = port_file.with_suffix(".tmp")
tmp_port.write_text(str(server.server_address[1]), encoding="utf-8")
os.replace(tmp_port, port_file)
server.serve_forever()
PY
SERVER_PID="$!"

WAIT_TICKS=0
while [ ! -s "$PORT_FILE" ]; do
    if ! kill -0 "$SERVER_PID" 2>/dev/null; then
        echo "error: loopback HTTP server exited before it was ready" >&2
        exit 1
    fi
    WAIT_TICKS=$((WAIT_TICKS + 1))
    if [ "$WAIT_TICKS" -ge 600 ]; then
        echo "error: timed out waiting for loopback HTTP server" >&2
        exit 1
    fi
    sleep 0.1
done
PORT="$(cat "$PORT_FILE")"

PREFIX_DIR="${TMP_DIR}/pfx"
APPS_DIR="${TMP_DIR}/apps"

echo "==> Testing install.sh against http://127.0.0.1:${PORT}"
sh "$INSTALL_SH" --version "$TAG" --base-url "http://127.0.0.1:${PORT}" --prefix "$PREFIX_DIR" --apps-dir "$APPS_DIR"

assert_eq "$("${PREFIX_DIR}/bin/office" --version)" "office ${VER}" "installed office --version"
assert_eq "$("${PREFIX_DIR}/bin/office_mode" --version)" "office ${VER}" "installed office_mode --version"
assert_eq "$("${PREFIX_DIR}/bin/office-hook" --version)" "office-hook ${VER}" "installed office-hook --version"
assert_eq "$("${PREFIX_DIR}/bin/office-desktop" --version)" "office-desktop ${VER}" "installed office-desktop --version"

[ -f "${PREFIX_DIR}/share/office_mode/assets/themes/modern/theme.toml" ] || {
    echo "error: installed assets missing themes/modern/theme.toml" >&2
    exit 1
}

DOCTOR_OUT="$("${PREFIX_DIR}/bin/office" doctor 2>&1 || true)"
[ -n "$DOCTOR_OUT" ] || {
    echo "error: office doctor produced no output" >&2
    exit 1
}

if [ "$OS" = "Linux" ]; then
    DESKTOP_FILE="${APPS_DIR}/office-desktop.desktop"
    [ -f "$DESKTOP_FILE" ] || {
        echo "error: missing installed desktop entry: $DESKTOP_FILE" >&2
        exit 1
    }
    EXEC_LINE="$(grep -E '^Exec=' "$DESKTOP_FILE" | head -n 1 || true)"
    assert_eq "$EXEC_LINE" "Exec=\"${PREFIX_DIR}/bin/office-desktop\"" "desktop Exec line"
elif [ "$OS" = "Darwin" ]; then
    INSTALLED_APP_BIN="${APPS_DIR}/Agent Office.app/Contents/MacOS/office-desktop"
    [ -x "$INSTALLED_APP_BIN" ] || {
        echo "error: missing installed macOS app binary: $INSTALLED_APP_BIN" >&2
        exit 1
    }
    assert_eq "$("$INSTALLED_APP_BIN" --version)" "office-desktop ${VER}" "installed Agent Office.app --version"
fi

echo "==> Testing install.sh --uninstall"
sh "$INSTALL_SH" --prefix "$PREFIX_DIR" --apps-dir "$APPS_DIR" --uninstall

for gone in \
    "${PREFIX_DIR}/bin/office" \
    "${PREFIX_DIR}/bin/office_mode" \
    "${PREFIX_DIR}/bin/office-hook" \
    "${PREFIX_DIR}/bin/office-desktop" \
    "${PREFIX_DIR}/share/office_mode" \
    "${APPS_DIR}/office-desktop.desktop" \
    "${APPS_DIR}/Agent Office.app"
do
    if [ -e "$gone" ] || [ -L "$gone" ]; then
        echo "error: uninstall left behind ${gone}" >&2
        exit 1
    fi
done

echo "PASS: Unix release verification succeeded for ${TAG} (${TARGET})."
