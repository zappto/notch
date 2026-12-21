#!/usr/bin/env bash
# Install Notch for the current user, with the tools its features need.
#
#   ./install.sh             install (asks before touching system packages)
#   ./install.sh --dry-run   show the commands, change nothing
#
# System packages need sudo; the Notch binary and its autostart entry go to
# the user's own directories. Nothing else is touched.
set -euo pipefail

DRY=0
[[ "${1:-}" == "--dry-run" ]] && DRY=1

say() { printf ':: %s\n' "$*"; }
run() {
    if (( DRY )); then
        printf '   [dry-run] %s\n' "$*"
    else
        "$@"
    fi
}

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"

# Feature -> package per family. playerctl: media/lyrics; curl: lyrics/art;
# the volume HUD is optional (pactl or wpctl).
declare -a core_arch=(playerctl curl ffmpeg)
declare -a core_deb=(playerctl curl ffmpeg)
declare -a core_rpm=(playerctl curl ffmpeg)
declare -a opt_arch=(libpulse wireplumber)
declare -a opt_deb=(pulseaudio-utils wireplumber)
declare -a opt_rpm=(pulseaudio-utils wireplumber)

# yt-dlp, the Downloads page's engine. The app looks here first, then PATH.
# Pinned to the release this build was tested with; the checksum is its own
# (github.com/yt-dlp/yt-dlp/releases/download/<version>/SHA2-256SUMS).
YTDLP_VERSION=2026.12.12
YTDLP_SHA=64dc23fcd1838b1c085d20b4e60c63add7d8847f93348f58f28dc91ddf9a07cf

install_ytdlp() {
    local dir="${XDG_DATA_HOME:-$HOME/.local/share}/notch/addons"
    local dest="$dir/yt-dlp"
    if [[ -x "$dest" ]]; then
        say "yt-dlp already in $dest"
        return
    fi
    if command -v yt-dlp >/dev/null; then
        say "system yt-dlp found; no add-on needed"
        return
    fi
    if ! command -v python3 >/dev/null; then
        say "python3 missing: yt-dlp skipped (the Downloads page will ask)"
        return
    fi
    local url="https://github.com/yt-dlp/yt-dlp/releases/download/$YTDLP_VERSION/yt-dlp"
    if (( DRY )); then
        printf '   [dry-run] curl -fsSL %s -> %s\n' "$url" "$dest"
        return
    fi
    local tmp
    tmp="$(mktemp -d)"
    if ! curl -fsSL -o "$tmp/yt-dlp" "$url"; then
        say "yt-dlp download failed; the Downloads page will ask for it"
        rm -rf "$tmp"
        return
    fi
    local got
    got="$(sha256sum "$tmp/yt-dlp" | cut -d' ' -f1)"
    if [[ "$got" != "$YTDLP_SHA" ]]; then
        say "yt-dlp checksum mismatch; not installed"
        rm -rf "$tmp"
        return
    fi
    install -Dm755 "$tmp/yt-dlp" "$dest"
    say "yt-dlp $YTDLP_VERSION -> $dest"
    rm -rf "$tmp"
}

install_current() {
    local bin="$root/target/release/notch"
    [[ -x "$bin" ]] || { say "build first: cargo build --release"; exit 1; }
    run install -Dm755 "$bin" "$HOME/.local/bin/notch"
    run install -Dm644 "$root/packaging/notch.desktop" \
        "$HOME/.config/autostart/notch.desktop"
    run install -Dm644 "$root/packaging/notch.service" \
        "$HOME/.config/systemd/user/notch.service"
    run install -Dm644 "$root/packaging/notch.svg" \
        "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps/notch.svg"
    if command -v gtk-update-icon-cache >/dev/null; then
        run gtk-update-icon-cache -q -t "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor" || true
    fi
    if command -v systemctl >/dev/null; then
        run systemctl --user daemon-reload
        run systemctl --user enable notch.service || true
    fi
    say "notch -> ~/.local/bin/notch (systemd user service + autostart + icon installed)"
}

if command -v pacman >/dev/null; then
    say "Arch family: playerctl curl ffmpeg (+ optional: libpulse wireplumber librsvg)"
    run sudo pacman -S --needed --noconfirm "${core_arch[@]}" "${opt_arch[@]}"
elif command -v apt-get >/dev/null; then
    say "Debian family: playerctl curl ffmpeg (+ optional: pulseaudio-utils wireplumber librsvg2-bin)"
    run sudo apt-get install -y "${core_deb[@]}" "${opt_deb[@]}"
elif command -v dnf >/dev/null; then
    say "Fedora family: playerctl curl ffmpeg (+ optional: pulseaudio-utils wireplumber librsvg2-tools)"
    run sudo dnf install -y "${core_rpm[@]}" "${opt_rpm[@]}"
elif command -v zypper >/dev/null; then
    say "openSUSE: playerctl curl ffmpeg (+ optional: pulseaudio-utils wireplumber librsvg2-tools)"
    run sudo zypper install -y playerctl curl ffmpeg pulseaudio-utils wireplumber
else
    say "unknown package manager: install playerctl, curl and ffmpeg yourself (+ optional: librsvg for SVG icons)"
fi

install_current
install_ytdlp
say "done: run 'notch' (or log out and in for autostart)"
