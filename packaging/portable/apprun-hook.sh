# Runs in the AppImage after linuxdeploy-plugin-gtk's own hook.
# The plugin forces X11 ("crashes on Wayland" in old GTK versions) and a
# fixed Adwaita theme; GTK 4.18 + libadwaita need neither, and X11 would
# make the app blurry on scaled Wayland outputs.
unset GDK_BACKEND
unset GTK_THEME
