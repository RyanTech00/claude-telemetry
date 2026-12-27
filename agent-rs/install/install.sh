#!/bin/sh
# Install the cc-telemetry agent (one native program) for the current user.
#
#   curl -fsSL https://github.com/RyanTech00/claude-telemetry/releases/latest/download/install.sh | sh
#   curl -fsSL .../install.sh | sh -s -- --version 0.5.0
#
# Downloads cc-telemetry-<target> from the GitHub release (the latest one, or
# --version), checks it against the release's SHA256SUMS, puts it in
# ~/.claude-telemetry/bin/cc-telemetry and adds that folder to PATH in the
# shell profile. No root needed, nothing outside $HOME is changed.
#
# With CC_TELEMETRY_SETUP (the setup code from Deploy in the dashboard) it also
# sets this computer up:
#   curl -fsSL .../install.sh | CC_TELEMETRY_SETUP='...' sh
#
# Options (or environment variables):
#   --version X        CC_TELEMETRY_VERSION       release to install (default: latest)
#   --dir DIR          CC_TELEMETRY_INSTALL_DIR   install folder (default: ~/.claude-telemetry/bin)
#   --from-dir DIR                                take the release files from a local folder
#   --no-modify-path                              do not touch the shell profiles
#   --dry-run                                     show what would be done, change nothing
set -eu

REPO="RyanTech00/claude-telemetry"
VERSION="${CC_TELEMETRY_VERSION:-}"
INSTALL_DIR="${CC_TELEMETRY_INSTALL_DIR:-}"
FROM_DIR=""
MODIFY_PATH=1
DRY_RUN=0

say() { printf '  %s\n' "$*"; }
die() { printf 'cc-telemetry install failed: %s\n' "$*" >&2; exit 1; }

# Every change goes through here, so --dry-run changes nothing.
should() {
    if [ "$DRY_RUN" = 1 ]; then
        say "[dry run] would $*"
        return 1
    fi
    return 0
}

while [ $# -gt 0 ]; do
    case "$1" in
        --version) [ $# -ge 2 ] || die "--version needs a value"; VERSION="$2"; shift 2 ;;
        --version=*) VERSION="${1#*=}"; shift ;;
        --dir) [ $# -ge 2 ] || die "--dir needs a value"; INSTALL_DIR="$2"; shift 2 ;;
        --dir=*) INSTALL_DIR="${1#*=}"; shift ;;
        --from-dir) [ $# -ge 2 ] || die "--from-dir needs a value"; FROM_DIR="$2"; shift 2 ;;
        --from-dir=*) FROM_DIR="${1#*=}"; shift ;;
        --no-modify-path) MODIFY_PATH=0; shift ;;
        --dry-run) DRY_RUN=1; shift ;;
        -h|--help) sed -n '2,21p' "$0" 2>/dev/null | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) die "unknown option: $1" ;;
    esac
done

[ -n "${HOME:-}" ] || die "HOME is not set"
DEFAULT_DIR="$HOME/.claude-telemetry/bin"
[ -n "$INSTALL_DIR" ] || INSTALL_DIR="$DEFAULT_DIR"

detect_target() {
    os=$(uname -s)
    arch=$(uname -m)
    case "$arch" in
        x86_64|amd64) arch=x86_64 ;;
        arm64|aarch64|armv8*) arch=aarch64 ;;
        *) die "unsupported processor architecture: $arch (x86_64 and arm64 are supported)" ;;
    esac
    case "$os" in
        Darwin)
            # An x86_64 shell under Rosetta on Apple silicon: install the native build.
            if [ "$arch" = x86_64 ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
                arch=aarch64
            fi
            echo "$arch-apple-darwin" ;;
        Linux) echo "$arch-unknown-linux-musl" ;;
        *) die "unsupported system: $os (macOS and Linux are supported; on Windows use install.ps1)" ;;
    esac
}

download() { # url dest
    if command -v curl >/dev/null 2>&1; then
        curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o "$2" "$1"
    elif command -v wget >/dev/null 2>&1; then
        wget --https-only -q -O "$2" "$1"
    else
        die "curl or wget is needed"
    fi
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    elif command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 -r "$1" | awk '{print $1}'
    else
        die "sha256sum, shasum or openssl is needed to check the download"
    fi
}

# A release file: from --from-dir, or downloaded into $TMP. Prints its path
# (nothing in a dry run without --from-dir).
fetch() { # name
    if [ -n "$FROM_DIR" ]; then
        [ -f "$FROM_DIR/$1" ] || die "$1 not found in $FROM_DIR"
        echo "$FROM_DIR/$1"
        return 0
    fi
    if should "download $BASE/$1" >&2; then
        download "$BASE/$1" "$TMP/$1" || die "download failed: $BASE/$1"
        echo "$TMP/$1"
    fi
}

add_to_path() {
    # The line uses $HOME, not the expanded folder, when it is the default one.
    if [ "$INSTALL_DIR" = "$DEFAULT_DIR" ]; then
        dir_expr='$HOME/.claude-telemetry/bin'
    else
        dir_expr="$INSTALL_DIR"
    fi
    line="export PATH=\"$dir_expr:\$PATH\"  # cc-telemetry"
    profiles="$HOME/.profile"
    case "${SHELL:-}" in
        */zsh) profiles="$profiles $HOME/.zshrc" ;;
        */bash)
            profiles="$profiles $HOME/.bashrc"
            # A ~/.bash_profile hides ~/.profile from bash login shells (macOS Terminal).
            [ -f "$HOME/.bash_profile" ] && profiles="$profiles $HOME/.bash_profile" ;;
    esac
    for f in $profiles; do
        if [ -f "$f" ] && grep -q '\.claude-telemetry/bin' "$f" 2>/dev/null; then
            say "PATH already set in $f"
            continue
        fi
        if should "add to $f: $line"; then
            printf '\n%s\n' "$line" >> "$f"
            say "added $INSTALL_DIR to PATH in $f"
        fi
    done
    case "${SHELL:-}" in
        */fish)
            fish_file="$HOME/.config/fish/conf.d/cc-telemetry.fish"
            if [ -f "$fish_file" ]; then
                say "PATH already set in $fish_file"
            elif should "write $fish_file"; then
                mkdir -p "$(dirname "$fish_file")"
                printf 'fish_add_path -g "%s"\n' "$INSTALL_DIR" > "$fish_file"
                say "added $INSTALL_DIR to PATH in $fish_file"
            fi ;;
    esac
}

main() {
    if [ -n "$VERSION" ]; then
        VERSION="${VERSION#v}"
        echo "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+([-+.][0-9A-Za-z.-]+)?$' || die "not a version: $VERSION"
        BASE="https://github.com/$REPO/releases/download/v$VERSION"
    else
        BASE="https://github.com/$REPO/releases/latest/download"
    fi
    TARGET=$(detect_target)
    ASSET="cc-telemetry-$TARGET"

    echo "cc-telemetry installer"
    say "release:  ${VERSION:-latest}"
    say "target:   $TARGET"
    say "folder:   $INSTALL_DIR"
    if [ -n "$FROM_DIR" ]; then say "source:   $FROM_DIR"; else say "source:   $BASE"; fi

    TMP=""
    if [ "$DRY_RUN" = 0 ]; then
        TMP=$(mktemp -d 2>/dev/null || mktemp -d -t cc-telemetry)
        trap 'rm -rf "$TMP"' EXIT INT TERM
    fi

    sums=$(fetch SHA256SUMS)
    bin=$(fetch "$ASSET")
    if [ -n "$bin" ]; then
        expected=$(awk -v f="$ASSET" '{n=$2; sub(/^\*/, "", n); if (n == f) {print tolower($1); exit}}' "$sums")
        [ -n "$expected" ] || die "$ASSET is not listed in SHA256SUMS"
        actual=$(sha256_of "$bin")
        [ "$actual" = "$expected" ] || die "checksum mismatch for $ASSET (expected $expected, got $actual)"
        say "checksum ok: $ASSET"
    fi

    dest="$INSTALL_DIR/cc-telemetry"
    if should "install $ASSET as $dest"; then
        mkdir -p "$INSTALL_DIR"
        # Copy next to the target, then rename: atomic, and safe while the
        # daemon runs the old file.
        cp "$bin" "$dest.new"
        chmod 755 "$dest.new"
        mv -f "$dest.new" "$dest"
        say "installed: $("$dest" --version)"
    fi

    if [ "$MODIFY_PATH" = 1 ]; then
        add_to_path
    else
        say "PATH not changed (--no-modify-path)"
    fi

    # The command to type next: plain 'cc-telemetry' only if that finds this copy.
    cmd="cc-telemetry"
    if [ "$DRY_RUN" = 0 ]; then
        first=$(command -v cc-telemetry 2>/dev/null || true)
        if [ "$first" != "$dest" ]; then
            cmd="$dest"
            if [ -n "$first" ]; then
                echo "Warning: another cc-telemetry comes first on PATH: $first (the old Python agent?)." >&2
                echo "Use the full path below; after 'migrate' the old package can be removed with: python3 -m pip uninstall cc-telemetry" >&2
            fi
        fi
    fi

    if [ -n "${CC_TELEMETRY_SETUP:-}" ]; then
        if should "set this computer up with the code from the dashboard"; then
            echo
            # Not from this script's stdin, which is the rest of the script itself.
            "$dest" setup </dev/null || die "the program is installed, but setup didn't finish (see above)"
            echo "(to use cc-telemetry yourself, open a new terminal)"
        fi
        return 0
    fi

    echo
    if [ -f "$HOME/.claude-telemetry/config.json" ]; then
        echo "Existing setup found. Next step, move it to the native agent:"
        echo "    $cmd migrate"
    else
        echo "Next step:"
        echo "    $cmd setup"
    fi
    if [ "$MODIFY_PATH" = 1 ] && [ "$DRY_RUN" = 0 ]; then
        echo "(open a new terminal, or run: export PATH=\"$INSTALL_DIR:\$PATH\")"
    fi
}

main
