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
    sudo rm -rf /usr/share/sddm/themes/neoos9 /etc/sddm.conf.d/zz-neoos9.conf
    echo "NeoOS 9 removed. Your settings are still in ~/.config/neoos9."
    exit 0
fi

# Everything NeoOS uses, from the distribution's packages (skip with
# NEOOS9_NO_DEPS=1). Missing optional pieces only turn features off.
install_deps() {
    [ "$NEOOS9_NO_DEPS" = 1 ] && return
    PSUDO=""
    [ "$(id -u)" != 0 ] && PSUDO=sudo
    echo "Installing the programs NeoOS 9 needs…"
    if command -v pacman >/dev/null 2>&1; then
        $PSUDO pacman -S --needed --noconfirm base-devel git rust pkgconf gtk3 webkit2gtk-4.1 \
            xorg-server xorg-xrandr xorg-xset xorg-xrdb xorg-xinit xorg-server-xephyr \
            dbus xdg-desktop-portal xdg-desktop-portal-gtk xdg-user-dirs libnotify \
            networkmanager playerctl ffmpeg alsa-utils libpulse udisks2 polkit glib2 \
            curl unzip fontconfig ttf-dejavu sddm qt6-declarative || echo "(Some packages could not be installed.)"
    elif command -v apt-get >/dev/null 2>&1; then
        $PSUDO apt-get update
        $PSUDO apt-get install -y build-essential git cargo rustc pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev \
            xserver-xorg x11-xserver-utils xinit xserver-xephyr dbus-x11 xdg-desktop-portal xdg-desktop-portal-gtk \
            xdg-user-dirs libnotify-bin network-manager playerctl ffmpeg alsa-utils pulseaudio-utils udisks2 \
            policykit-1 libglib2.0-bin curl unzip fontconfig fonts-dejavu sddm qml6-module-qtquick || echo "(Some packages could not be installed.)"
    elif command -v dnf >/dev/null 2>&1; then
        $PSUDO dnf install -y gcc make git cargo rust pkgconf-pkg-config gtk3-devel webkit2gtk4.1-devel \
            xorg-x11-server-Xorg xrandr xset xrdb xinit xorg-x11-server-Xephyr dbus-x11 xdg-desktop-portal \
            xdg-desktop-portal-gtk xdg-user-dirs libnotify NetworkManager playerctl ffmpeg-free alsa-utils \
            pulseaudio-utils udisks2 polkit glib2 curl unzip fontconfig dejavu-sans-fonts sddm || echo "(Some packages could not be installed.)"
    elif command -v xbps-install >/dev/null 2>&1; then
        $PSUDO xbps-install -Sy base-devel git cargo rust pkg-config gtk+3-devel libwebkit2gtk41-devel \
            xorg-server xrandr xset xrdb xinit xorg-server-xephyr dbus xdg-desktop-portal xdg-desktop-portal-gtk \
            xdg-user-dirs libnotify NetworkManager playerctl ffmpeg alsa-utils pulseaudio-utils udisks2 polkit \
            glib curl unzip fontconfig dejavu-fonts-ttf sddm || echo "(Some packages could not be installed.)"
    elif command -v zypper >/dev/null 2>&1; then
        $PSUDO zypper --non-interactive install gcc make git cargo rust pkg-config gtk3-devel webkit2gtk3-devel \
            xorg-x11-server xrandr xset xrdb xinit xorg-x11-server-Xephyr dbus-1-x11 xdg-desktop-portal \
            xdg-desktop-portal-gtk xdg-user-dirs libnotify-tools NetworkManager playerctl ffmpeg alsa-utils \
            pulseaudio-utils udisks2 polkit glib2-tools curl unzip fontconfig dejavu-fonts sddm || echo "(Some packages could not be installed.)"
    else
        echo "(Unknown package manager: install Rust, WebKitGTK 4.1, xrandr, NetworkManager, playerctl, ffmpeg and udisks2 yourself.)"
    fi
    # Turn on the services that need it (systemd; other inits: by hand).
    if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
        $PSUDO systemctl enable NetworkManager >/dev/null 2>&1 || true
        if ! systemctl is-enabled display-manager >/dev/null 2>&1; then
            $PSUDO systemctl enable sddm >/dev/null 2>&1 || true
        fi
    fi
    xdg-user-dirs-update >/dev/null 2>&1 || true
}
install_deps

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
    echo "(Could not build Voyager's web view: the WebKitGTK 4.1 development package is missing. Install it and run ./install.sh again.)"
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

# The NeoOS login screen (SDDM), made the default.
if command -v sddm >/dev/null 2>&1; then
    echo "Installing the NeoOS login screen…"
    if $SUDO "$PREFIX/bin/neoos9" login-theme /usr/share/sddm/themes/neoos9 2>/dev/null \
        || sudo "$PREFIX/bin/neoos9" login-theme /usr/share/sddm/themes/neoos9; then
        sudo mkdir -p /etc/sddm.conf.d && printf '[Theme]\nCurrent=neoos9\n' | sudo tee /etc/sddm.conf.d/zz-neoos9.conf >/dev/null \
            || echo "(Could not make it SDDM's theme; set Current=neoos9 under [Theme] in /etc/sddm.conf.)"
    fi
fi
# A fresh install replaces any build waiting from Software Update.
rm -rf "$HOME/.local/share/neoos9/update"

cat <<MSG

NeoOS 9 is installed.

  • Log out, and choose "NeoOS 9" on your login screen, or
  • with startx, put   exec $PREFIX/bin/neoos9 session   in ~/.xinitrc, or
  • try it in a window first:   ./run-nested.sh   (needs Xephyr)
MSG
