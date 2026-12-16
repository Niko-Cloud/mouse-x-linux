#!/bin/bash
# Build the portable downloads on Debian 13 (glibc 2.41, GTK 4.18,
# libadwaita 1.7), so they run on that and anything newer: Fedora 42+,
# Ubuntu 25.04+, Debian 13+, Arch.
#
#   mousex-linux-<ver>-x86_64.tar.gz    both programs + data files; needs the
#                                       system's GTK4, libadwaita, libavif
#   mousex-linux-<ver>-x86_64.AppImage  the app with GTK and friends bundled
#
# Run as root in a debian:trixie container from the repository root:
#   docker run --rm -v "$PWD":/src -w /src debian:trixie packaging/portable/build.sh
# Output goes to dist/.
set -euo pipefail

# Pinned tools: exact release and checksum, so a changed download fails
# the build instead of ending up in the AppImage.
LINUXDEPLOY_URL=https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage
LINUXDEPLOY_SHA=c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d
GTK_PLUGIN_URL=https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gtk/7a3fbc31a9e5075073ff8790f26effbac5f84453/linuxdeploy-plugin-gtk.sh
GTK_PLUGIN_SHA=b0f4cbc684a0103a9651f0955b635eaea0096b3a66c0f5a2c2aa337960375171
RUST_VERSION=1.97.1

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n1)
appid=$(sed -n 's/^const APP_ID: &str = "\(.*\)";/\1/p' crates/gtk/src/main.rs)
name=mousex-linux-$version-x86_64
dist=$PWD/dist
work=$(mktemp -d)

echo "== Build tools and libraries"
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq --no-install-recommends \
  ca-certificates curl build-essential clang pkg-config file \
  libavif-dev libgtk-4-dev libadwaita-1-dev librsvg2-common \
  gsettings-desktop-schemas adwaita-icon-theme >/dev/null
if ! command -v cargo >/dev/null; then
  curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "$RUST_VERSION"
fi
export PATH=$HOME/.cargo/bin:$PATH

echo "== Compile"
export CARGO_TARGET_DIR=$work/target
cargo build --locked --release -p mousex-cli -p mousex-gtk
bin=$CARGO_TARGET_DIR/release

# Files both downloads share, laid out like a prefix (bin/, share/).
stage() {
  local root=$1
  install -Dm755 "$bin/mousex-linux" "$bin/mousex-linux-gtk" -t "$root/bin"
  install -Dm644 "crates/gtk/data/$appid.desktop" -t "$root/share/applications"
  install -Dm644 "crates/gtk/data/$appid.metainfo.xml" -t "$root/share/metainfo"
  install -Dm644 "crates/gtk/data/icons/$appid.svg" -t "$root/share/icons/hicolor/scalable/apps"
}

echo "== Tarball"
mkdir -p "$dist"
tar_root=$work/$name
stage "$tar_root"
mkdir -p "$tar_root/share/bash-completion/completions" "$tar_root/share/zsh/site-functions" \
         "$tar_root/share/fish/vendor_completions.d"
"$bin/mousex-linux" completions bash > "$tar_root/share/bash-completion/completions/mousex-linux"
"$bin/mousex-linux" completions zsh > "$tar_root/share/zsh/site-functions/_mousex-linux"
"$bin/mousex-linux" completions fish > "$tar_root/share/fish/vendor_completions.d/mousex-linux.fish"
install -Dm644 README.md LICENSE -t "$tar_root"
install -Dm644 packaging/portable/INSTALL.txt "$tar_root/INSTALL.txt"
tar -C "$work" --owner=0 --group=0 -czf "$dist/$name.tar.gz" "$name"

echo "== AppImage"
tools=$work/tools
mkdir -p "$tools"
curl -fsSL "$LINUXDEPLOY_URL" -o "$tools/linuxdeploy-x86_64.AppImage"
curl -fsSL "$GTK_PLUGIN_URL" -o "$tools/linuxdeploy-plugin-gtk.sh"
( cd "$tools" && printf '%s  %s\n' \
    "$LINUXDEPLOY_SHA" linuxdeploy-x86_64.AppImage \
    "$GTK_PLUGIN_SHA" linuxdeploy-plugin-gtk.sh | sha256sum -c - )
chmod +x "$tools"/*
export PATH=$tools:$PATH
export APPIMAGE_EXTRACT_AND_RUN=1   # no FUSE in containers
appdir=$work/AppDir
stage "$appdir/usr"
# Symbolic icons the app uses, for desktops without the Adwaita theme (KDE).
mkdir -p "$appdir/usr/share/icons"
cp -r /usr/share/icons/Adwaita "$appdir/usr/share/icons/"
install -Dm644 packaging/portable/apprun-hook.sh "$appdir/apprun-hooks/zz-mousex.sh"
export DEPLOY_GTK_VERSION=4
export LDAI_OUTPUT=$dist/$name.AppImage
export LDAI_UPDATE_INFORMATION="gh-releases-zsync|Niko-Cloud|mouse-x-linux|latest|mousex-linux-*x86_64.AppImage.zsync"
( cd "$work" && linuxdeploy-x86_64.AppImage --appdir "$appdir" \
    --executable "$appdir/usr/bin/mousex-linux-gtk" \
    --desktop-file "$appdir/usr/share/applications/$appid.desktop" \
    --icon-file "$appdir/usr/share/icons/hicolor/scalable/apps/$appid.svg" \
    --plugin gtk --output appimage )
mv "$work"/*.zsync "$dist/" 2>/dev/null || true

( cd "$dist" && sha256sum "$name".* > "$name.SHA256SUMS" && cat "$name.SHA256SUMS" )
ls -la "$dist"
