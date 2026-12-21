#!/bin/sh
# Installer for office_mode (supports sudo system-wide install and user-local install)
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh | sudo sh
#   curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh | sh
# Options:
#   --version <tag>   Install a specific release tag (e.g. v1.0.0)
#   --prefix <dir>    Install into <dir>/bin and <dir>/share/office_mode
#   --uninstall       Remove installed binaries and shared assets
#   -h, --help        Show this help

set -eu

REPO="Rossonerian/agent-office"
VERSION="${VERSION:-}"
PREFIX="${PREFIX:-}"
UNINSTALL=0

usage() {
    cat <<'EOF'
office_mode installer

Usage:
  install.sh [--version <tag>] [--prefix <dir>] [--uninstall]

Defaults:
  When run as root (e.g. via sudo):
    bin dir:   /usr/local/bin
    assets:    /usr/local/share/office_mode/assets
  When run as a regular user:
    bin dir:   ~/.local/bin
    assets:    ~/.local/share/office_mode/assets
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --version)
            [ "$#" -ge 2 ] || { echo "error: --version requires an argument" >&2; exit 1; }
            VERSION="$2"
            shift 2
            ;;
        --prefix)
            [ "$#" -ge 2 ] || { echo "error: --prefix requires an argument" >&2; exit 1; }
            PREFIX="$2"
            shift 2
            ;;
        --uninstall)
            UNINSTALL=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown option: $1" >&2
            usage >&2
            exit 1
            ;;
    esac
done

validate_abs_dir() {
    val="$1"
    label="$2"
    [ -n "$val" ] || { echo "error: $label must not be empty" >&2; exit 1; }
    case "$val" in
        /*) ;;
        *) echo "error: $label must be an absolute path: $val" >&2; exit 1 ;;
    esac
    case "/$val/" in
        */../*) echo "error: $label must not contain '..': $val" >&2; exit 1 ;;
    esac
    trimmed="${val%/}"
    while [ "${trimmed%/}" != "$trimmed" ]; do
        trimmed="${trimmed%/}"
    done
    [ -n "$trimmed" ] || { echo "error: $label must not be '/': $val" >&2; exit 1; }
}

if [ -n "$PREFIX" ]; then
    validate_abs_dir "$PREFIX" "PREFIX"
    while [ "${PREFIX%/}" != "$PREFIX" ]; do
        PREFIX="${PREFIX%/}"
    done
    BIN_DIR="$PREFIX/bin"
    SHARE_DIR="$PREFIX/share/office_mode"
    APPS_DIR="$PREFIX/share/applications"
    if [ "$(id -u)" -eq 0 ]; then
        MAC_APPS_DIR="/Applications"
    else
        validate_abs_dir "${HOME:-}" "HOME"
        MAC_APPS_DIR="${HOME}/Applications"
    fi
elif [ "$(id -u)" -eq 0 ]; then
    BIN_DIR="/usr/local/bin"
    SHARE_DIR="/usr/local/share/office_mode"
    APPS_DIR="/usr/local/share/applications"
    MAC_APPS_DIR="/Applications"
else
    validate_abs_dir "${HOME:-}" "HOME"
    BIN_DIR="${HOME}/.local/bin"
    SHARE_DIR="${HOME}/.local/share/office_mode"
    APPS_DIR="${HOME}/.local/share/applications"
    MAC_APPS_DIR="${HOME}/Applications"
fi

[ -L "$SHARE_DIR" ] && { echo "error: refusing symlinked SHARE_DIR: $SHARE_DIR" >&2; exit 1; }
[ -L "$MAC_APPS_DIR" ] && { echo "error: refusing symlinked MAC_APPS_DIR: $MAC_APPS_DIR" >&2; exit 1; }

if [ "$UNINSTALL" -eq 1 ]; then
    echo "Removing office_mode from $BIN_DIR and $SHARE_DIR ..."
    rm -f "$BIN_DIR/office" "$BIN_DIR/office-hook" "$BIN_DIR/office_mode" "$BIN_DIR/office-desktop"
    rm -rf "$SHARE_DIR"
    rm -f "$APPS_DIR/office-desktop.desktop"
    if [ -z "$PREFIX" ]; then
        rm -rf "${MAC_APPS_DIR}/Agent Office.app"
    fi
    echo "Done. (Agent hooks are removed with 'office install-hooks --uninstall', and 'office install-hooks --uninstall --opencode' for OpenCode, before uninstalling. If you did not do that, remove the office-hook entries from ~/.claude/settings.json and delete ~/.gemini/config/plugins/agent-office, ~/.config/opencode/plugins/agent-office.ts and ~/.config/opencode/plugins/agent-office-protocol.mjs.)"
    exit 0
fi

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
    Darwin) OS_PART="apple-darwin" ;;
    Linux)  OS_PART="unknown-linux-gnu" ;;
    *)
        echo "error: unsupported OS: $OS (use install.ps1 on Windows)" >&2
        exit 1
        ;;
esac

case "$ARCH" in
    arm64|aarch64) ARCH_PART="aarch64" ;;
    x86_64|amd64)  ARCH_PART="x86_64" ;;
    *)
        echo "error: unsupported architecture: $ARCH" >&2
        exit 1
        ;;
esac

TARGET="${ARCH_PART}-${OS_PART}"

need_cmd() {
    command -v "$1" >/dev/null 2>&1 || {
        echo "error: required command not found: $1" >&2
        exit 1
    }
}

need_cmd curl
need_cmd tar

if [ -z "$VERSION" ]; then
    API_URL="https://api.github.com/repos/${REPO}/releases/latest"
    VERSION="$(curl -fsSL "$API_URL" | sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
    if [ -z "$VERSION" ]; then
        echo "error: could not determine latest release tag from $API_URL" >&2
        exit 1
    fi
fi

printf '%s\n' "$VERSION" | grep -Eq '^v?[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$' || {
    echo "error: invalid version: $VERSION" >&2
    exit 1
}

ARCHIVE="office_mode-${VERSION}-${TARGET}.tar.gz"
BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/office_mode.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT INT TERM

echo "Downloading ${ARCHIVE} (${VERSION})..."
curl -fsSL -o "${TMP_DIR}/${ARCHIVE}" "${BASE_URL}/${ARCHIVE}"
curl -fsSL -o "${TMP_DIR}/SHA256SUMS.txt" "${BASE_URL}/SHA256SUMS.txt"

EXPECTED_SUM="$(awk -v f="$ARCHIVE" '$2 == f {print $1; found=1} END {exit !found}' "${TMP_DIR}/SHA256SUMS.txt" || true)"
if [ -n "$EXPECTED_SUM" ]; then
    if command -v sha256sum >/dev/null 2>&1; then
        ACTUAL_SUM="$(sha256sum "${TMP_DIR}/${ARCHIVE}" | awk '{print $1}')"
    elif command -v shasum >/dev/null 2>&1; then
        ACTUAL_SUM="$(shasum -a 256 "${TMP_DIR}/${ARCHIVE}" | awk '{print $1}')"
    else
        echo "error: neither sha256sum nor shasum found to verify checksum" >&2
        exit 1
    fi
    if [ "$EXPECTED_SUM" != "$ACTUAL_SUM" ]; then
        echo "error: SHA-256 mismatch for ${ARCHIVE}" >&2
        echo "  expected: ${EXPECTED_SUM}" >&2
        echo "  actual:   ${ACTUAL_SUM}" >&2
        exit 1
    fi
    echo "Checksum verified (${ACTUAL_SUM})."
else
    echo "error: checksum entry for ${ARCHIVE} not found in SHA256SUMS.txt" >&2
    exit 1
fi

UNPACK_DIR="${TMP_DIR}/unpack"
mkdir -p "$UNPACK_DIR"
tar -xzf "${TMP_DIR}/${ARCHIVE}" -C "$UNPACK_DIR"

[ -f "${UNPACK_DIR}/office" ] || { echo "error: archive missing office binary" >&2; exit 1; }
[ -f "${UNPACK_DIR}/office-hook" ] || { echo "error: archive missing office-hook binary" >&2; exit 1; }

[ -d "${UNPACK_DIR}/assets" ] || { echo "error: archive missing assets directory" >&2; exit 1; }
[ -L "$SHARE_DIR" ] && { echo "error: refusing symlinked SHARE_DIR: $SHARE_DIR" >&2; exit 1; }
mkdir -p "$BIN_DIR" "$SHARE_DIR"
rm -rf "${SHARE_DIR}/assets.new" "${SHARE_DIR}/assets.old"
cp -R "${UNPACK_DIR}/assets" "${SHARE_DIR}/assets.new"
if [ -e "${SHARE_DIR}/assets" ]; then
    if mv "${SHARE_DIR}/assets" "${SHARE_DIR}/assets.old" && mv "${SHARE_DIR}/assets.new" "${SHARE_DIR}/assets"; then
        rm -rf "${SHARE_DIR}/assets.old"
    else
        [ -e "${SHARE_DIR}/assets.old" ] && mv "${SHARE_DIR}/assets.old" "${SHARE_DIR}/assets" || true
        rm -rf "${SHARE_DIR}/assets.new"
        echo "error: failed to swap ${SHARE_DIR}/assets" >&2
        exit 1
    fi
else
    mv "${SHARE_DIR}/assets.new" "${SHARE_DIR}/assets"
fi

install_bin() {
    src="$1"
    dst="$2"
    if command -v install >/dev/null 2>&1; then
        install -m 755 "$src" "$dst"
    else
        cp "$src" "$dst"
        chmod 755 "$dst"
    fi
}

install_bin "${UNPACK_DIR}/office" "${BIN_DIR}/office"
install_bin "${UNPACK_DIR}/office-hook" "${BIN_DIR}/office-hook"
ln -sf "${BIN_DIR}/office" "${BIN_DIR}/office_mode"
INSTALLED_BINS="${BIN_DIR}/office, ${BIN_DIR}/office-hook, ${BIN_DIR}/office_mode"
if [ -f "${UNPACK_DIR}/office-desktop" ]; then
    install_bin "${UNPACK_DIR}/office-desktop" "${BIN_DIR}/office-desktop"
    INSTALLED_BINS="${INSTALLED_BINS}, ${BIN_DIR}/office-desktop"
fi

INSTALLED_DESKTOP=""
if [ "$OS" = "Linux" ]; then
    DESKTOP_SRC=""
    if [ -f "${UNPACK_DIR}/office-desktop.desktop" ]; then
        DESKTOP_SRC="${UNPACK_DIR}/office-desktop.desktop"
    elif [ -f "${UNPACK_DIR}/packaging/linux/office-desktop.desktop" ]; then
        DESKTOP_SRC="${UNPACK_DIR}/packaging/linux/office-desktop.desktop"
    fi
    if [ -n "$DESKTOP_SRC" ]; then
        mkdir -p "$APPS_DIR"
        cp "$DESKTOP_SRC" "${APPS_DIR}/office-desktop.desktop"
        chmod 644 "${APPS_DIR}/office-desktop.desktop"
        INSTALLED_DESKTOP="${APPS_DIR}/office-desktop.desktop"
    fi
elif [ "$OS" = "Darwin" ] && [ -d "${UNPACK_DIR}/Agent Office.app" ]; then
    [ -L "$MAC_APPS_DIR" ] && { echo "error: refusing symlinked MAC_APPS_DIR: $MAC_APPS_DIR" >&2; exit 1; }
    mkdir -p "$MAC_APPS_DIR"
    rm -rf "${MAC_APPS_DIR}/Agent Office.app.new" "${MAC_APPS_DIR}/Agent Office.app.old"
    cp -R "${UNPACK_DIR}/Agent Office.app" "${MAC_APPS_DIR}/Agent Office.app.new"
    if [ -e "${MAC_APPS_DIR}/Agent Office.app" ]; then
        if mv "${MAC_APPS_DIR}/Agent Office.app" "${MAC_APPS_DIR}/Agent Office.app.old" && mv "${MAC_APPS_DIR}/Agent Office.app.new" "${MAC_APPS_DIR}/Agent Office.app"; then
            rm -rf "${MAC_APPS_DIR}/Agent Office.app.old"
        else
            [ -e "${MAC_APPS_DIR}/Agent Office.app.old" ] && mv "${MAC_APPS_DIR}/Agent Office.app.old" "${MAC_APPS_DIR}/Agent Office.app" || true
            rm -rf "${MAC_APPS_DIR}/Agent Office.app.new"
            echo "error: failed to swap ${MAC_APPS_DIR}/Agent Office.app" >&2
            exit 1
        fi
    else
        mv "${MAC_APPS_DIR}/Agent Office.app.new" "${MAC_APPS_DIR}/Agent Office.app"
    fi
    INSTALLED_DESKTOP="${MAC_APPS_DIR}/Agent Office.app"
fi

echo ""
echo "Installed office_mode (${VERSION})!"
echo "  binaries: ${INSTALLED_BINS}"
echo "  assets:   ${SHARE_DIR}/assets"
if [ -n "$INSTALLED_DESKTOP" ]; then
    echo "  desktop:  ${INSTALLED_DESKTOP}"
fi
echo ""
echo "Next steps:"
echo "  office setup           # wire Claude Code, Antigravity & optional OpenCode hooks"
echo "  office cleanup-legacy  # remove legacy/duplicate binaries (dry-run by default)"
echo "  office doctor          # check setup & bundled themes"
echo "  office desktop --demo  # preview native desktop app (or 'office-desktop')"
echo "  office demo            # preview terminal office with synthetic agents"
echo "  office                 # launch live terminal office (or 'office desktop')"

case ":${PATH}:" in
    *":${BIN_DIR}:"*) ;;
    *)
        echo ""
        echo "Note: ${BIN_DIR} is not currently in your PATH. Add it to your shell profile:"
        echo "  export PATH=\"${BIN_DIR}:\$PATH\""
        ;;
esac
