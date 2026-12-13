#!/bin/sh
# Build and install NeoOS 9.
#   ./install.sh              install into /usr/local (uses sudo when needed)
#   PREFIX=$HOME/.local ./install.sh   install for this user only
#   ./install.sh uninstall    remove what was installed
set -e
cd "$(dirname "$0")"
PREFIX=${PREFIX:-/usr/local}

SUDO=""
if [ ! -w "$PREFIX" ] && [ "$(id -u)" != 0 ]; then
    SUDO=sudo
fi

APPS="scribe calculator notepad stickies puzzle keycaps clock launcher sysinfo"

if [ "$1" = uninstall ]; then
    $SUDO rm -f "$PREFIX/bin/neoos9" "$PREFIX/bin/neoos9-webview"
    $SUDO rm -rf "$PREFIX/share/neoos9" "$PREFIX/share/themes/NeoOS9" "$PREFIX/share/icons/NeoOS9"
    for a in $APPS seeker; do $SUDO rm -f "$PREFIX/share/applications/neoos9-$a.desktop"; done
    $SUDO rm -f /usr/share/xsessions/neoos9.desktop
    $SUDO rm -f /usr/share/xdg-desktop-portal/portals/neoos9.portal
    echo "NeoOS 9 removed. Your settings are still in ~/.config/neoos9."
    exit 0
fi

if ! command -v cargo >/dev/null 2>&1; then
    echo "NeoOS 9 needs Rust (cargo) to build: https://rustup.rs" >&2
    exit 1
fi

echo "Building NeoOS 9…"
cargo build --release -p neoos9
# Voyager's web view needs WebKitGTK (webkit2gtk 4.1 development files);
# without it everything else still works.
WEBVIEW=1
echo "Building the web view for Voyager (WebKitGTK)…"
if ! cargo build --release -p neoweb; then
    WEBVIEW=0
    echo "(Could not build the web view: install the webkit2gtk-4.1 development package to use Voyager.)"
fi

echo "Installing into $PREFIX…"
$SUDO install -Dm755 target/release/neoos9 "$PREFIX/bin/neoos9"
if [ "$WEBVIEW" = 1 ]; then
    $SUDO install -Dm755 target/release/neoos9-webview "$PREFIX/bin/neoos9-webview"
fi
$SUDO mkdir -p "$PREFIX/share/neoos9/sounds" "$PREFIX/share/themes"
$SUDO cp assets/sounds/*.wav "$PREFIX/share/neoos9/sounds/"
$SUDO rm -rf "$PREFIX/share/themes/NeoOS9"
$SUDO cp -r themes/NeoOS9 "$PREFIX/share/themes/NeoOS9"
echo "Getting the Mac OS 9 Platinum sound track…"
$SUDO "$PREFIX/bin/neoos9" get-sounds "$PREFIX/share/neoos9/sounds/platinum" \
    || echo "(Could not download the Platinum sounds; get them later in Appearance ▸ Sound.)"
$SUDO mkdir -p "$PREFIX/share/icons"
$SUDO "$PREFIX/bin/neoos9" cursor-theme "$PREFIX/share/icons/NeoOS9"

# Menu entries so the built-in programs show up in other launchers too.
$SUDO mkdir -p "$PREFIX/share/applications"
entry() { # id name comment
    printf '[Desktop Entry]\nType=Application\nName=%s\nComment=%s\nExec=%s/bin/neoos9 %s %%F\nIcon=applications-accessories\nCategories=Utility;\nOnlyShowIn=NeoOS9;\n' \
        "$2" "$3" "$PREFIX" "$1" | $SUDO tee "$PREFIX/share/applications/neoos9-$1.desktop" >/dev/null
}
entry scribe "Scribe" "Edit plain text files"
entry seeker "Seeker" "Browse files and folders"

# NeoOS's file chooser for every program (xdg-desktop-portal reads its
# backends from /usr/share only).
printf '[portal]\nDBusName=org.freedesktop.impl.portal.desktop.neoos9\nInterfaces=org.freedesktop.impl.portal.FileChooser\nUseIn=NeoOS9\n' > /tmp/neoos9.portal.$$
if [ "$(id -u)" = 0 ]; then
    install -Dm644 /tmp/neoos9.portal.$$ /usr/share/xdg-desktop-portal/portals/neoos9.portal
elif ! sudo install -Dm644 /tmp/neoos9.portal.$$ /usr/share/xdg-desktop-portal/portals/neoos9.portal; then
    echo "(Could not register the file chooser portal; other programs will use their own Open dialogs.)"
fi
rm -f /tmp/neoos9.portal.$$

# The login screen entry (display managers look in /usr/share/xsessions).
sed "s|^Exec=.*|Exec=$PREFIX/bin/neoos9 session|" session/neoos9.desktop > /tmp/neoos9.desktop.$$
if [ "$(id -u)" = 0 ]; then
    install -Dm644 /tmp/neoos9.desktop.$$ /usr/share/xsessions/neoos9.desktop
elif ! sudo install -Dm644 /tmp/neoos9.desktop.$$ /usr/share/xsessions/neoos9.desktop; then
    echo "(Could not add the login screen entry; copy session/neoos9.desktop to /usr/share/xsessions yourself.)"
fi
rm -f /tmp/neoos9.desktop.$$

cat <<MSG

NeoOS 9 is installed.

  • Log out, and choose "NeoOS 9" on your login screen, or
  • with startx, put   exec $PREFIX/bin/neoos9 session   in ~/.xinitrc, or
  • try it in a window first:   ./run-nested.sh   (needs Xephyr)
MSG
