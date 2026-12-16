#!/bin/sh
# Change the app id everywhere: the GTK app, its .desktop file, metainfo,
# icon and the PKGBUILD. Use the reverse-DNS form of something you own,
# e.g. io.github.<github-user>.MousexLinux.
# usage: packaging/set-app-id.sh io.github.someone.MousexLinux
set -eu
new=${1:?usage: $0 NEW_APP_ID}
case $new in
  *[!A-Za-z0-9._]* | .* | *. | *..* ) echo "not a valid app id: $new" >&2; exit 1 ;;
esac
cd "$(dirname "$0")/.."
old=$(sed -n 's/^const APP_ID: &str = "\(.*\)";/\1/p' crates/gtk/src/main.rs)
[ "$old" = "$new" ] && { echo "already $new"; exit 0; }
data=crates/gtk/data
git mv "$data/$old.desktop" "$data/$new.desktop"
git mv "$data/$old.metainfo.xml" "$data/$new.metainfo.xml"
git mv "$data/icons/$old.svg" "$data/icons/$new.svg"
old_re=$(printf '%s' "$old" | sed 's/\./\\./g')
git grep -lF "$old" -- crates packaging README.md | xargs sed -i "s/$old_re/$new/g"
echo "app id: $old -> $new"
