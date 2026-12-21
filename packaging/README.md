# Packaging

Notch is one Rust binary. The tools it calls are system packages; a package
declares them so one install pulls everything.

## What the app needs

| Tool | Why | Required |
|---|---|---|
| `playerctl` | MPRIS: tracks, position, play/pause/seek | yes |
| `curl` | LRCLIB and the word-timed catalog, cover art over HTTP | yes |
| `libxkbcommon` | the Downloads field: compositor keymap to text | yes |
| `ffmpeg` | Downloads: joining a video's picture and sound | yes |
| `yt-dlp` | Downloads: the engine; the install script fetches a pinned copy | optional |
| `ip` (iproute2) | the Network page's IPv4 address | yes |
| `gtk-launch` (gtk3 or gtk4) | a notice's Open chip starts the app that sent it | optional |
| `rsvg-convert` (librsvg) | SVG tray and app icons, rendered to PNG | optional |
| `pactl` (libpulse) or `wpctl` (wireplumber) | volume HUD | optional |
| a compositor with `wlr-layer-shell` | drawing the island (niri, Hyprland, Sway, KDE) | yes |
| `tuf-power` in `/usr/local/bin` with its `sudo -n` rule | fan preset picker; local to ASUS TUF machines | optional |

## Declaring them

Arch (`PKGBUILD`):
```sh
depends=('playerctl' 'curl' 'iproute2' 'ffmpeg' 'libxkbcommon')
optdepends=('yt-dlp: Downloads page' 'libpulse: volume HUD' 'wireplumber: volume HUD' 'gtk3: notice Open' 'librsvg: SVG app and tray icons' 'tuf-power: fan presets on ASUS TUF')
```

Debian (`debian/control`):
```
Depends: playerctl, curl, iproute2, ffmpeg, libxkbcommon0
Recommends: yt-dlp, pulseaudio-utils | wireplumber, gtk3, librsvg2-bin, tuf-power
```

Fedora (`notch.spec`):
```
Requires: playerctl, curl, iproute2, ffmpeg, libxkbcommon
Recommends: yt-dlp, pulseaudio-utils, wireplumber, gtk3, librsvg, tuf-power
```

With this, `yay -S notch`, `apt install notch` or `dnf install notch` resolves
everything; the user never sees an "install playerctl" message.

## Autostart (niri)

`packaging/notch.service` is a systemd user unit (`Restart=on-failure`,
`RestartSec=0.1`, `TimeoutStopSec=0.5`, `PartOf=niri.service`) that restarts notch after a crash or if the compositor
closes its layer surface; a Quit from the tray still exits cleanly and stays
closed. Install it to `~/.config/systemd/user/`, `systemctl --user enable
notch.service`, or put the line from `packaging/notch-autostart.kdl` in niri's
`spawn-at-startup` config (`systemctl --user start notch.service`) instead of
spawning `notch` directly. **Remove/comment the dunst line** in niri's config:
notch prefers `org.freedesktop.Notifications` with `DoNotQueue`, and if the
fallback `dunst` grabbed the name during a restart it takes it back.

## Downloads (yt-dlp)

The Downloads page runs `yt-dlp`. It looks for a copy the install script put
in `${XDG_DATA_HOME:-~/.local/share}/notch/addons/yt-dlp`, then for `yt-dlp`
on `PATH`; a package that depends on `yt-dlp` is enough. The add-on is a
zipapp: it needs `python3` (present on any desktop) and is pinned to the
release this build was tested with, with its SHA-256 checked before install.

YouTube also wants a JavaScript runtime and yt-dlp's EJS scripts. Node is
detected (`--js-runtimes node`); on Arch, `yt-dlp-ejs` supplies the scripts.
Other sites download without them.

## Local/dev install

`packaging/install.sh` does the same for a user without a package: detects the
package manager, asks before installing, copies the binary to
`~/.local/bin`, drops the autostart entry, and fetches the pinned `yt-dlp`
into `~/.local/share/notch/addons` when neither the add-on nor a system copy
exists. `--dry-run` prints the commands.

## Why not AppImage / Flatpak / Snap

- **AppImage**: the app can be bundled, but `playerctl` links glib/GIO; bundling
  it (and its modules) is fragile, and `wlr-layer-shell` is a runtime protocol
  that cannot be bundled. The AppImage would still depend on the host for the
  two things that matter.
- **Flatpak/Snap**: the sandbox has no layer-shell, no free session-bus MPRIS,
  and cannot own `org.freedesktop.Notifications`. Running it with the needed
  permissions means sandbox off.

So the honest formats are the distribution packages plus a plain binary; the
runtime "install playerctl" hint stays only for people running the raw binary.

## Icons

A notice's icon is the sending app's own: its `app_icon` hint, its
`desktop-entry`, or a desktop file whose `Name`/`StartupWMClass` matches. That
file and its icon live in the app's package (or its Flatpak/Snap export), so
nothing is downloaded per user. An app with no icon at all gets a built-in
glyph (chat, camera, terminal, …) drawn by the binary itself — no asset files
to ship.
