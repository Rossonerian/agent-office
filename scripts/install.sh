#!/bin/sh
# Installer for office_mode (supports sudo system-wide install and user-local install)
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh | sudo sh
#   curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh | sh
# Options:
#   --version <tag>   Install a specific release tag (e.g. v1.0.0)
#   --prefix <dir>    Install into <dir>/bin and <dir>/share/office_mode
#   --base-url <url>  Override release download base URL (requires --version)
#   --apps-dir <dir>  Install desktop entry / .app bundle into <dir>
#   --uninstall       Remove installed binaries and shared assets
#   -h, --help        Show this help

set -eu

REPO="Rossonerian/agent-office"
VERSION="${VERSION:-}"
PREFIX="${PREFIX:-}"
BASE_URL="${BASE_URL:-}"
APPS_DIR_OVERRIDE="${APPS_DIR_OVERRIDE:-}"
UNINSTALL=0

usage() {
    cat <<'EOF'
office_mode installer

Usage:
  install.sh [--version <tag>] [--prefix <dir>] [--base-url <url>] [--apps-dir <dir>] [--uninstall]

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
        --base-url)
            [ "$#" -ge 2 ] || { echo "error: --base-url requires an argument" >&2; exit 1; }
            BASE_URL="$2"
            shift 2
            ;;
        --apps-dir)
            [ "$#" -ge 2 ] || { echo "error: --apps-dir requires an argument" >&2; exit 1; }
            APPS_DIR_OVERRIDE="$2"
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
        *[[:cntrl:]]*) echo "error: $label must not contain control characters" >&2; exit 1 ;;
    esac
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

refuse_symlink_path() {
    p="$1"
    [ -L "$p" ] && { echo "error: refusing symlinked path: $p" >&2; exit 1; }
    return 0
}

validate_base_url() {
    url="$1"
    case "$url" in
        *[[:cntrl:]]*|*@*|*\?*|*#*)
            echo "error: invalid --base-url: $url" >&2
            exit 1
            ;;
    esac
    while [ "${url%/}" != "$url" ]; do
        url="${url%/}"
    done
    printf '%s\n' "$url" | grep -Eq '^(https://[A-Za-z0-9.-]+(:[0-9]{1,5})?|http://(127\.0\.0\.1|localhost)(:[0-9]{1,5})?)(/[A-Za-z0-9._~/%-]*)?$' || {
        echo "error: invalid --base-url: $url" >&2
        exit 1
    }
    authority="${url#*://}"
    authority="${authority%%/*}"
    case "$authority" in
        *:*)
            port="${authority##*:}"
            if [ "$port" -lt 1 ] || [ "$port" -gt 65535 ] 2>/dev/null; then
                echo "error: invalid port in --base-url: $url" >&2
                exit 1
            fi
            ;;
    esac
    BASE_URL="$url"
}

if [ -n "$BASE_URL" ]; then
    [ -n "$VERSION" ] || { echo "error: --base-url requires --version" >&2; exit 1; }
    validate_base_url "$BASE_URL"
fi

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

if [ -n "$APPS_DIR_OVERRIDE" ]; then
    validate_abs_dir "$APPS_DIR_OVERRIDE" "apps-dir"
    while [ "${APPS_DIR_OVERRIDE%/}" != "$APPS_DIR_OVERRIDE" ]; do
        APPS_DIR_OVERRIDE="${APPS_DIR_OVERRIDE%/}"
    done
    APPS_DIR="$APPS_DIR_OVERRIDE"
    MAC_APPS_DIR="$APPS_DIR_OVERRIDE"
fi

refuse_symlink_path "$BIN_DIR"
refuse_symlink_path "$SHARE_DIR"
refuse_symlink_path "$APPS_DIR"
refuse_symlink_path "$MAC_APPS_DIR"

if [ "$UNINSTALL" -eq 1 ]; then
    echo "Removing office_mode from $BIN_DIR and $SHARE_DIR ..."
    refuse_symlink_path "$BIN_DIR/office"
    refuse_symlink_path "$BIN_DIR/office-hook"
    refuse_symlink_path "$BIN_DIR/office-desktop"
    refuse_symlink_path "$SHARE_DIR/assets"
    refuse_symlink_path "$APPS_DIR/office-desktop.desktop"
    rm -f "$BIN_DIR/office" "$BIN_DIR/office-hook" "$BIN_DIR/office_mode" "$BIN_DIR/office-desktop"
    rm -rf "$SHARE_DIR"
    rm -f "$APPS_DIR/office-desktop.desktop"
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$APPS_DIR" >/dev/null 2>&1 || true
    fi
    if [ -z "$PREFIX" ] || [ -n "$APPS_DIR_OVERRIDE" ]; then
        refuse_symlink_path "${MAC_APPS_DIR}/Agent Office.app"
        rm -rf "${MAC_APPS_DIR}/Agent Office.app"
    elif [ "$(uname -s)" = "Darwin" ] && [ -d "${MAC_APPS_DIR}/Agent Office.app" ]; then
        echo "Preserved macOS app bundle at: ${MAC_APPS_DIR}/Agent Office.app"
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

curl_fetch() {
    url="$1"
    shift
    case "$url" in
        http://127.0.0.1:*|http://127.0.0.1/*|http://127.0.0.1|http://localhost:*|http://localhost/*|http://localhost)
            curl -fsSL --proto =http --max-redirs 0 "$@" "$url"
            ;;
        https://*)
            curl -fsSL --proto =https --proto-redir =https --max-redirs 5 "$@" "$url"
            ;;
        *)
            echo "error: refusing unsupported URL scheme: $url" >&2
            return 1
            ;;
    esac
}

if [ -z "$VERSION" ]; then
    API_URL="https://api.github.com/repos/${REPO}/releases/latest"
    VERSION="$(curl_fetch "$API_URL" | sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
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
if [ -z "$BASE_URL" ]; then
    BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/office_mode.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT INT TERM

echo "Downloading ${ARCHIVE} (${VERSION})..."
curl_fetch "${BASE_URL}/${ARCHIVE}" -o "${TMP_DIR}/${ARCHIVE}"
curl_fetch "${BASE_URL}/SHA256SUMS.txt" -o "${TMP_DIR}/SHA256SUMS.txt"

EXPECTED_SUM="$(awk -v f="$ARCHIVE" '
{
    sub(/\r$/, "")
    if (NF == 2) {
        name = $2
        sub(/^\*/, "", name)
        if (name == f) {
            if ($1 ~ /^[0-9a-fA-F]{64}$/) {
                sum = tolower($1)
                count++
            } else {
                bad = 1
            }
        }
    }
}
END {
    if (bad || count != 1) exit 1
    print sum
}' "${TMP_DIR}/SHA256SUMS.txt" || true)"
if [ -n "$EXPECTED_SUM" ]; then
    if command -v sha256sum >/dev/null 2>&1; then
        ACTUAL_SUM="$(sha256sum "${TMP_DIR}/${ARCHIVE}" | awk '{print tolower($1)}')"
    elif command -v shasum >/dev/null 2>&1; then
        ACTUAL_SUM="$(shasum -a 256 "${TMP_DIR}/${ARCHIVE}" | awk '{print tolower($1)}')"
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
refuse_symlink_path "$BIN_DIR"
refuse_symlink_path "$SHARE_DIR"
mkdir -p "$BIN_DIR" "$SHARE_DIR"
refuse_symlink_path "${SHARE_DIR}/assets"
ASSETS_STAGE="$(mktemp -d "${SHARE_DIR}/.assets.stage.XXXXXX")"
chmod 755 "$ASSETS_STAGE"
cp -R "${UNPACK_DIR}/assets/." "${ASSETS_STAGE}/"
if [ -e "${SHARE_DIR}/assets" ]; then
    ASSETS_OLD="${SHARE_DIR}/.assets.old.$$"
    refuse_symlink_path "$ASSETS_OLD"
    rm -rf "$ASSETS_OLD"
    if mv "${SHARE_DIR}/assets" "$ASSETS_OLD" && mv "$ASSETS_STAGE" "${SHARE_DIR}/assets"; then
        rm -rf "$ASSETS_OLD"
    else
        [ -e "$ASSETS_OLD" ] && mv "$ASSETS_OLD" "${SHARE_DIR}/assets" || true
        rm -rf "$ASSETS_STAGE"
        echo "error: failed to swap ${SHARE_DIR}/assets" >&2
        exit 1
    fi
else
    mv "$ASSETS_STAGE" "${SHARE_DIR}/assets"
fi

install_bin() {
    src="$1"
    dst="$2"
    refuse_symlink_path "$dst"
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
        refuse_symlink_path "$APPS_DIR"
        mkdir -p "$APPS_DIR"
        DESKTOP_TMP="$(mktemp "${APPS_DIR}/.office-desktop.desktop.XXXXXX")"
        awk -v bin="${BIN_DIR}/office-desktop" '
        BEGIN {
            gsub(/\\/, "\\\\", bin)
            gsub(/"/, "\\\"", bin)
            gsub(/`/, "\\`", bin)
            gsub(/\$/, "\\$", bin)
            gsub(/%/, "%%", bin)
        }
        /^Exec=/ { print "Exec=\"" bin "\""; next }
        { print }
        ' "$DESKTOP_SRC" > "$DESKTOP_TMP"
        chmod 644 "$DESKTOP_TMP"
        refuse_symlink_path "${APPS_DIR}/office-desktop.desktop"
        mv -f "$DESKTOP_TMP" "${APPS_DIR}/office-desktop.desktop"
        if command -v update-desktop-database >/dev/null 2>&1; then
            update-desktop-database "$APPS_DIR" >/dev/null 2>&1 || true
        fi
        INSTALLED_DESKTOP="${APPS_DIR}/office-desktop.desktop"
    fi
elif [ "$OS" = "Darwin" ] && [ -d "${UNPACK_DIR}/Agent Office.app" ] && [ -n "$PREFIX" ] && [ -z "$APPS_DIR_OVERRIDE" ]; then
    echo "Skipped Agent Office.app: --prefix installs leave the app out unless --apps-dir <dir> is given."
elif [ "$OS" = "Darwin" ] && [ -d "${UNPACK_DIR}/Agent Office.app" ]; then
    refuse_symlink_path "$MAC_APPS_DIR"
    mkdir -p "$MAC_APPS_DIR"
    refuse_symlink_path "${MAC_APPS_DIR}/Agent Office.app"
    APP_STAGE="$(mktemp -d "${MAC_APPS_DIR}/.Agent Office.app.stage.XXXXXX")"
    chmod 755 "$APP_STAGE"
    cp -R "${UNPACK_DIR}/Agent Office.app/." "${APP_STAGE}/"
    if [ -e "${MAC_APPS_DIR}/Agent Office.app" ]; then
        APP_OLD="${MAC_APPS_DIR}/.Agent Office.app.old.$$"
        refuse_symlink_path "$APP_OLD"
        rm -rf "$APP_OLD"
        if mv "${MAC_APPS_DIR}/Agent Office.app" "$APP_OLD" && mv "$APP_STAGE" "${MAC_APPS_DIR}/Agent Office.app"; then
            rm -rf "$APP_OLD"
        else
            [ -e "$APP_OLD" ] && mv "$APP_OLD" "${MAC_APPS_DIR}/Agent Office.app" || true
            rm -rf "$APP_STAGE"
            echo "error: failed to swap ${MAC_APPS_DIR}/Agent Office.app" >&2
            exit 1
        fi
    else
        mv "$APP_STAGE" "${MAC_APPS_DIR}/Agent Office.app"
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
