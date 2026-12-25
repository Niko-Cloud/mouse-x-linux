# mousex-linux

Wear your **Mouse X** cursor skins on Linux. A GTK app and a command line tool.

`mousex-linux` turns the cursor skins you own in
[Mouse X](https://store.steampowered.com/app/4255580/Mouse_X/) (Steam), Workshop and built-in,
into native, animated **Xcursor themes** and applies them to your desktop. You need a legitimate
copy of Mouse X; the tool only reads what Steam already downloaded for you.

Get skins from the [Mouse X Workshop](https://steamcommunity.com/app/4255580/workshop/): subscribe
in Steam and they show up in the app.

**Status: early release.** The latest version is on the
[Releases](https://github.com/Niko-Cloud/mouse-x-linux/releases) page. Tested on niri (CachyOS).
Hyprland, Sway, KDE and GNOME have code paths but have not been tried on a real desktop yet;
reports welcome.

> Unofficial. Not affiliated with or endorsed by CenterPoint Gaming. "Mouse X" is their
> trademark and is used only to describe compatibility.

## Screenshoots
<img width="1920" height="1080" alt="image" src="https://github.com/user-attachments/assets/23227d86-746c-414b-a05d-fd67970733b4" />


## Requirements

- Mouse X installed through Steam (it does not need to run), and some skins subscribed on its
  [Workshop](https://steamcommunity.com/app/4255580/workshop/).
- **No Mouse X, no skins.** Before reading anything, the tool checks that Steam lists Mouse X as
  fully installed and that its program is the real one (it must contain Mouse X's built-in
  skins). If not, it refuses everything: Workshop folders copied from elsewhere and loose
  `.curskin` files are not read either. Personal themes on the Custom shelf are not affected,
  since they are not Mouse X data.
- Runtime: `libavif`; for the app also GTK 4.14+ and libadwaita 1.7+ (Arch, Fedora 42+,
  Ubuntu 25.04+).

## Install

**Arch and derivatives**: download the `.pkg.tar.zst` from the latest
[release](https://github.com/Niko-Cloud/mouse-x-linux/releases), then:

```sh
sudo pacman -U mousex-linux-*.pkg.tar.zst
```

This installs both programs, the app's launcher entry and icon, and shell completions.

**Any other distro**, from a [release](https://github.com/Niko-Cloud/mouse-x-linux/releases)
(built on Debian 13, so they run on Fedora 42+, Ubuntu 25.04+, Debian 13+ and newer):

- **AppImage** (`mousex-linux-*-x86_64.AppImage`): the app with GTK and libadwaita inside.
  Nothing to install: `chmod +x` it and run it. It contains the app only, not the command line
  tool.
- **Tarball** (`mousex-linux-*-x86_64.tar.gz`): both programs, launcher entry, icon and
  completions. Uses your system's GTK4, libadwaita and libavif (`INSTALL.txt` lists the package
  names); install with `cp -r bin share ~/.local/`.

Check downloads against `SHA256SUMS` on the release page.

**From source** (Rust 1.88+):

```sh
sudo pacman -S --needed rust clang pkgconf libavif gtk4 libadwaita
# Debian/Ubuntu: cargo libclang-dev pkg-config libavif-dev libgtk-4-dev libadwaita-1-dev
git clone https://github.com/Niko-Cloud/mouse-x-linux
cd mouse-x-linux
cargo install --locked --path crates/gtk       # the app: ~/.cargo/bin/mousex-linux-gtk
cargo install --locked --path crates/cli       # the CLI:  ~/.cargo/bin/mousex-linux
```

`~/.cargo/bin` must be on your `PATH`. A source install has no launcher entry; start the app
with `mousex-linux-gtk`.

## Using the app

Open **mousex-linux** from your launcher.

- Every skin you own is a card showing a 3x3 sheet of its cursors. The one you are wearing has
  a foil edge.
- Open a card to see every state animate, pick a **size** (24 to 192 px; character skins look
  best at 64 px or more) and press **Apply**. Animated skins also get an **Animation Speed**
  choice (a quarter speed up to double) for animations that feel too busy.
- **Take Off**, on the card you are wearing, brings back the cursor you had before, with Undo.
- **Get Skins** opens the Mouse X Workshop in Steam. Skins you subscribe to show up by
  themselves when you switch back to the app.
- **Custom** holds personal cursors. **Add Cursor** takes either:
  - a Linux cursor theme you downloaded: the `.tar.gz`, `.tar.xz`, `.tar.bz2` or `.zip` file
    itself, or its unpacked folder;
  - a folder of your own images, built into a theme for you (see below).

  They apply and take off like the others, but stay on your computer. **Remove Theme** on a
  custom cursor's page deletes it. To share a cursor, publish your own art through Mouse X on
  the Steam Workshop.
- **Sync** rebuilds skins their authors updated. **Desktop Check** shows what is set where and
  what to fix.
- **Update to x.y.z** appears at the bottom of the sidebar when a new release is out (menu:
  Check for Updates checks right away). The AppImage downloads and replaces itself, then
  restarts; other installs open the release page, since your package manager owns those files.

### Making a cursor from your own images

Put the images in one folder, named after the cursor they replace, and add that folder:

- `left_ptr.png` (or `default.png`) is the arrow; `pointer.png`, `text.png`, `wait.png`,
  `not-allowed.png` and so on are the others. Any X11 or CSS cursor name works, and the other
  names of the same cursor are filled in for you.
- Animations: an animated `wait.gif`, or numbered frames `wait-01.png`, `wait-02.png`, ...
  (50 ms each).
- Any size up to 1024 px. Transparent borders are cut off, and 24, 32, 48, 64 and 96 px
  versions are made.
- The hotspot (the pixel that clicks) is guessed: the tip for arrows, the top for hands, the
  middle for the rest. To set it exactly, use the X11 way instead: one
  [xcursorgen](https://man.archlinux.org/man/xcursorgen.1) `<name>.cfg` per cursor, with lines
  like `24 3 2 left_ptr-24.png` (size, hotspot x, hotspot y, image, optional delay in ms).
  A folder with `.cfg` files is built exactly as they say.

Windows cursors (`.cur`, `.ani`) are not supported; most themes also publish a Linux version.

On niri, Apply also points niri's own cursor setting at your skin (adding one `include` line
to `config.kdl`, after a backup), because niri hands that setting to X11 apps such as Steam.
Take Off removes the line again.

## Command line

```sh
mousex-linux list                         # your skins: Workshop + built-in
mousex-linux info "Hatsune Miku good"     # states, types, hotspots
mousex-linux apply 3744248196 --size 64   # convert + make it your cursor
mousex-linux apply builtin:Duck
mousex-linux apply 3744248196 --speed 0.5 # play the animation at half speed (0.25 to 4)
mousex-linux sync                         # rebuild themes after Workshop updates
mousex-linux reset                        # back to the cursor you had before
mousex-linux remove --all                 # delete installed themes (not the active one)
mousex-linux doctor                       # what is set where, and what to fix

mousex-linux custom add ~/Downloads/Bibata-Modern-Classic.tar.xz   # or a folder
mousex-linux custom list
mousex-linux custom apply bibata-modern-classic --size 32
mousex-linux custom remove bibata-modern-classic
```

`<skin>` is a Workshop id, `builtin:<name>`, or (part of) a title. `--offline` skips the
title lookup. Themes are installed to `~/.local/share/icons/mousex-<name>/`, so you can also
pick them in your desktop's settings.

The CLI never edits niri's config by itself. Opt in once and every later `apply` switches
niri's cursor live:

```sh
mousex-linux niri show       # the cursor block, to paste yourself
mousex-linux niri apply      # or let it add `include "mousex.kdl"` (shows the change, asks,
                             # backs up config.kdl, checks it with `niri validate`)
mousex-linux niri backups    # list backups
mousex-linux niri restore    # remove our line again (or restore a named backup)
```

## What Apply changes

- `~/.local/share/icons/mousex-active` -> the chosen theme (a symlink)
- `~/.icons/default/index.theme` -> `Inherits=mousex-active` (X11 apps and the X root cursor)
- GSettings `org.gnome.desktop.interface cursor-theme` / `cursor-size`
- the systemd user environment `XCURSOR_THEME` / `XCURSOR_SIZE`
- niri: `mousex.kdl` and one `include` line in `config.kdl` (the app always, the CLI if you
  opted in); Hyprland, Sway or KDE settings when you run one of those

Everything is recorded and undone by Take Off / `reset`.

## Troubleshooting

- **Steam (or another X11 app) still shows the old cursor.** Restart it. After the very first
  Apply, log out and back in once.
- **Steam shows the new skin but at the old size.** Apps opened from a bar or launcher that
  started at login (noctalia, waybar and similar) inherit that launcher's cursor size from the
  moment you logged in. Log out and back in after changing the size. Switching skins at the
  same size only needs a Steam restart.
- **Something else looks wrong.** Open Desktop Check in the app, or run `mousex-linux doctor`.

## What works

| Skin type | Support |
|---|---|
| Static images (PNG) | yes |
| Animated GIF / AVIF | yes, original timing or your chosen speed |
| SVG | yes, rendered sharp at every size |
| Composite (layers, tint, blend modes) | yes, flattened with default properties |
| Reactive (click / move animations) | idle animation only |
| Procedural (Bouncy) | no |

## Limitations

These come from how Linux cursors work, not from a missing setting:

- **X11 apps (Steam, Wine games, older apps) only read the cursor when they start.** After
  Apply, restart them. The very first Apply also needs one log out and back in, so the X11
  side learns the fixed theme name `mousex-active`; after that, switching skins only needs a
  restart of the X11 app.
- **Size changes can lag until you log in again.** Apps started from a bar or launcher that
  started at login keep the size they were given then.
- **A Linux cursor is a fixed animation.** It cannot react to clicks or movement, so reactive
  skins play their idle animation only, and procedural skins (drawn live by Mouse X) cannot
  be converted.
- **Apps can draw their own cursor.** Games, web pages with their own cursors, and some
  Electron or Flatpak apps may show their own cursor or fall back to the default one.
- **Desktops other than niri are untested.** Hyprland, Sway, KDE and GNOME have code paths;
  if something looks wrong there, Desktop Check (`mousex-linux doctor`) shows what is set,
  and reports are welcome.

## Uninstall

Take Off first (or `mousex-linux reset`) so your old cursor comes back, then:

```sh
mousex-linux remove --all                      # installed mousex themes
sudo pacman -R mousex-linux                    # or: cargo uninstall mousex-gtk mousex-cli
rm -rf ~/.local/state/mousex-linux ~/.cache/mousex-linux
```

## Privacy and security

- Two network requests, both anonymous: **Workshop item ids** go to the Steam Web API to get
  titles, and the app asks GitHub for the latest release (at most once a day). `--offline`
  (or `MOUSEX_OFFLINE=1` for the app) turns both off. No telemetry. Get Skins only opens Steam.
- Updates are never installed without asking. The AppImage checks the download against the
  release's `SHA256SUMS` before replacing itself.
- Skins are untrusted files from the Workshop. PNG, GIF, SVG and compositing are decoded in
  memory-safe Rust with size, frame and pixel limits; AVIF uses the system libavif with the
  same limits. SVGs cannot read local files.
- Downloaded cursor themes are untrusted too. Archives are unpacked in Rust into a temporary
  folder: paths that try to leave it refuse the whole archive, links may only point at another
  cursor of the same theme, and size and entry count are capped. Every cursor is checked before
  it is copied; anything that is not a cursor is left out.
- Writes only to `~/.local/share/icons/mousex-*`, `~/.local/state/mousex-linux`,
  `~/.cache/mousex-linux`, `~/.icons/default`, and on niri its config folder (backed up first).
  Adding a downloaded theme also uses a temporary folder, deleted when it is done.

## Respecting creators

Workshop skins belong to their authors. `mousex-linux` makes cursor themes for **your own local
use only**. It has no export feature and never redistributes skin files or artwork.

## For developers

Built one feature per commit; `git log --reverse` reads as the build story.

**Releasing.** `ci` runs on every push to `main` and every pull request (format, clippy, tests,
launcher entry and AppStream checks) in an Arch container. To release,
bump `version` in `Cargo.toml` and the `<releases>` list in
`crates/gtk/data/*.metainfo.xml`, then push a matching tag such as `v0.2.0`. The `release`
workflow builds and tests the Arch package from GitHub's tarball of the tag, builds the
tarball and AppImage on Debian 13 (`packaging/portable/build.sh`, which also runs locally in a
`debian:trixie` container), publishes one GitHub release with all of them, and updates the AUR if the `AUR_SSH_PRIVATE_KEY` secret is set (the private
half of an SSH key added to your AUR account). The app id lives in one place:
`packaging/set-app-id.sh NEW_ID` changes it everywhere.

## License

GPL-3.0-or-later.
