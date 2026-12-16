# mousex-linux

Use your **Mouse X** cursor skins on Linux: X11 and Wayland (niri, Hyprland, Sway, KDE, GNOME).

**Status: v0.1 CLI, pre-release.**

`mousex-linux` converts the cursor skins you own in
[Mouse X](https://store.steampowered.com/app/4255580/Mouse_X/) (Steam) into native, animated
**Xcursor themes** and applies them. You need a legitimate copy of the app; the tool only reads
what Steam already downloaded for you.

> Unofficial. Not affiliated with or endorsed by CenterPoint Gaming. "Mouse X" is their
> trademark and is used only to describe compatibility.

## Requirements

- Mouse X installed through Steam (it does not need to run).
- Skins subscribed on the Steam Workshop.
- `libavif` (runtime). To build: Rust 1.88+, `clang`, `pkgconf`.

## Install

```sh
sudo pacman -S --needed rust clang pkgconf libavif     # Debian/Ubuntu: libavif-dev libclang-dev pkg-config
cargo install --locked --path crates/cli                # installs ~/.cargo/bin/mousex-linux
mousex-linux completions zsh > ~/.local/share/zsh/site-functions/_mousex-linux   # optional
```

## The app

```sh
sudo pacman -S --needed gtk4 libadwaita                 # Debian/Ubuntu: libgtk-4-dev libadwaita-1-dev (1.7+)
cargo install --locked --path crates/gtk                # installs ~/.cargo/bin/mousex-linux-gtk
```

`mousex-linux-gtk` shows every skin you own as a card with a 3x3 sheet of its cursors. Open a
card to see all its states, pick a size (up to 192 px) and Apply; the skin you are wearing is
the foil card, and Take Off on it brings back the cursor you had before. Get Skins opens the
Mouse X Workshop in Steam; skins you subscribe to show up when you switch back. Sync and
Desktop Check (the `doctor`) are there too. It calls the same library as the CLI.

On niri the app's Apply also does `niri apply` for you (with a backup of `config.kdl`), because
niri hands its own cursor setting to X11 apps such as Steam; Take Off removes it again. Apps
started by a launcher or bar that was itself started at login (noctalia, waybar launchers...)
inherit that launcher's old cursor size, so Steam shows a new size after you log out and in.

## Usage

```sh
mousex-linux list                         # your skins: Workshop + built-in
mousex-linux info "Hatsune Miku good"     # states, types, hotspots
mousex-linux apply 3744248196             # convert + make it your cursor
mousex-linux apply builtin:Duck --size 48
mousex-linux sync                         # rebuild themes after Workshop updates
mousex-linux reset                        # back to the cursor you had before
mousex-linux doctor                       # what is set where, and what to fix
```

`<skin>` is a Workshop id, `builtin:<name>`, or (part of) a title. `--offline` skips the
title lookup. Themes are installed to `~/.local/share/icons/mousex-<name>/`, so you can
also pick them in your desktop's settings.

### What `apply` changes

- `~/.local/share/icons/mousex-active` -> the chosen theme (a symlink)
- `~/.icons/default/index.theme` -> `Inherits=mousex-active` (X11 apps and the X root cursor)
- GSettings `org.gnome.desktop.interface cursor-theme` / `cursor-size`
- the systemd user environment `XCURSOR_THEME` / `XCURSOR_SIZE`
- Hyprland, Sway or KDE settings when you run one of those

Everything is recorded and undone by `reset`. X11 apps pick up a new cursor when they
restart; after the very first `apply`, log out and in once.

### niri

niri's config is yours, so `apply` never edits it. Opt in once:

```sh
mousex-linux niri show       # the cursor block, to paste yourself
mousex-linux niri apply      # or: add `include "mousex.kdl"` (shows the change, asks,
                             #     backs up config.kdl, checks it with `niri validate`)
mousex-linux niri backups    # list backups
mousex-linux niri restore    # remove our line again (or restore a named backup)
```

After that, every `apply` switches niri's cursor live.

## What works

| Skin type | Support |
|---|---|
| Static images (PNG) | yes |
| Animated GIF / AVIF | yes, original timing |
| SVG | yes, rendered sharp at every size |
| Composite (layers, tint, blend modes) | yes, flattened with default properties |
| Reactive (click / move animations) | idle animation only |
| Procedural (Bouncy) | no |

## Privacy and security

- The only network request sends **Workshop item ids** to the Steam Web API to get titles.
  `--offline` turns it off. No telemetry.
- Skins are untrusted files from the Workshop. PNG, GIF, SVG and compositing are decoded in
  memory-safe Rust with size, frame and pixel limits; AVIF uses the system libavif with the
  same limits. SVGs cannot read local files.
- Writes only to `~/.local/share/icons/mousex-*`, `~/.local/state/mousex-linux`,
  `~/.cache/mousex-linux`, `~/.icons/default`, and (opt-in) your niri config folder.

## Respecting creators

Workshop skins belong to their authors. `mousex-linux` makes cursor themes for **your own local
use only**. It has no export feature and never redistributes skin files or artwork.

## License

GPL-3.0-or-later.
