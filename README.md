# mousex-linux

Use your **Mouse X** cursor skins on Linux: X11 and Wayland (niri, Hyprland, Sway, KDE, GNOME).

**Status: pre-alpha.**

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

## Build

```sh
sudo pacman -S --needed rust clang pkgconf libavif
cargo build --release
./target/release/mousex-linux --help
```

## Respecting creators

Workshop skins belong to their authors. `mousex-linux` makes cursor themes for **your own local
use only**. It has no export feature and never redistributes skin files or artwork.

## License

GPL-3.0-or-later.
