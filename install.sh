#!/bin/sh
# Build and install NeoOS 9. Run ./install.sh -h for the options.
set -e
cd "$(dirname "$0")"

# Downloaded on its own (wget …/install.sh): fetch NeoOS first, into the
# folder Software Update keeps it in, and carry on from there.
if [ ! -f crates/neoos9/Cargo.toml ]; then
    case " $* " in *" -h "*|*" --help "*) ;; *)
        SRC=${XDG_DATA_HOME:-$HOME/.local/share}/neoos9/source
        if ! command -v git >/dev/null 2>&1; then
            echo "Installing git (needed to download NeoOS 9)…"
            S=""; [ "$(id -u)" != 0 ] && S=${NEOOS9_SUDO:-sudo}
            if command -v pacman >/dev/null 2>&1; then $S pacman -S --needed --noconfirm git
            elif command -v apt-get >/dev/null 2>&1; then $S apt-get update && $S apt-get install -y git
            elif command -v dnf >/dev/null 2>&1; then $S dnf install -y git
            elif command -v xbps-install >/dev/null 2>&1; then $S xbps-install -Sy git
            elif command -v zypper >/dev/null 2>&1; then $S zypper --non-interactive install git
            else echo "Please install git, then run this again." >&2; exit 1
            fi
        fi
        if [ -d "$SRC/.git" ]; then
            echo "Getting the newest NeoOS 9 into $SRC…"
            git -C "$SRC" pull --ff-only || echo "(Couldn't update it; using what's there.)"
        else
            echo "Downloading NeoOS 9 into $SRC…"
            rm -rf "$SRC"
            mkdir -p "$(dirname "$SRC")"
            git clone --depth 1 -b main https://github.com/arc360alt/NeoOS9.git "$SRC"
        fi
        exec sh "$SRC/install.sh" "$@"
        ;;
    esac
fi

usage() {
    cat <<'HELP'
Usage: ./install.sh [options]

Builds NeoOS 9 from this folder and installs it (into /usr/local unless
--prefix or --user), with everything it needs from your distribution.

  -h, --help           show this help
  -u, --update         update an installed NeoOS: get the newest version from
                       GitHub (git pull), rebuild, install, and restart the
                       running desktop so the new version runs right away
                       (your windows stay open). Skips the package step;
                       add --deps to include it.
  -r, --restart        just restart the running desktop on the installed
                       version (after installing it some other way)
      --no-restart     don't restart the running desktop after installing
      --deps           install the distribution packages (default, except
                       with --update)
      --no-deps        don't install distribution packages
      --deps-only      only install the distribution packages, then stop
      --no-login-screen  don't install or switch to the NeoOS login screen
      --boot-screen      set up the NeoOS boot screen (Plymouth) without asking
      --no-boot-screen   don't set up the NeoOS boot screen
      --no-sounds      don't download the Platinum sound track
      --prefix DIR     install into DIR (default /usr/local)
      --user           install for this user only (into ~/.local, no sudo
                       for the programs themselves)
      --version        show the version in this folder and the installed one
      --uninstall      remove NeoOS 9 (your settings are kept)
HELP
}

PREFIX=${PREFIX:-/usr/local}
# How to run things as root ("$SUDOCMD -A" from the graphical installer).
SUDOCMD=${NEOOS9_SUDO:-sudo}
UPDATE=0
DEPS=default
DEPS_ONLY=0
RESTART=auto
LOGIN_SCREEN=1
BOOT_SCREEN=default
SOUNDS=1
ACTION=install
[ "$NEOOS9_NO_DEPS" = 1 ] && DEPS=0
while [ $# -gt 0 ]; do
    case "$1" in
        -h|--help) usage; exit 0 ;;
        -u|--update) UPDATE=1 ;;
        -r|--restart) ACTION=restart ;;
        --no-restart) RESTART=0 ;;
        --deps) DEPS=1 ;;
        --no-deps) DEPS=0 ;;
        --deps-only) DEPS=1; DEPS_ONLY=1 ;;
        --no-login-screen) LOGIN_SCREEN=0 ;;
        --no-boot-screen) BOOT_SCREEN=0 ;;
        --boot-screen) BOOT_SCREEN=1 ;;
        --no-sounds) SOUNDS=0 ;;
        --prefix) shift; [ -n "$1" ] || { echo "--prefix needs a folder" >&2; exit 2; }; PREFIX=$1 ;;
        --prefix=*) PREFIX=${1#--prefix=} ;;
        --user) PREFIX=$HOME/.local ;;
        --version) ACTION=version ;;
        --uninstall|uninstall) ACTION=uninstall ;;
        *) echo "Unknown option: $1 (see ./install.sh -h)" >&2; exit 2 ;;
    esac
    shift
done
[ "$DEPS" = default ] && { [ "$UPDATE" = 1 ] && DEPS=0 || DEPS=1; }

SUDO=""
mkdir -p "$PREFIX" 2>/dev/null || true
if [ ! -w "$PREFIX" ] && [ "$(id -u)" != 0 ]; then
    SUDO=$SUDOCMD
fi

APPS="scribe calculator notepad stickies puzzle keycaps clock launcher sysinfo"

# Restart a running NeoOS desktop (this user's, on this display) on the
# installed version.
restart_desktop() {
    if [ -z "$DISPLAY" ] || ! pgrep -u "$(id -u)" -x neoos9 >/dev/null 2>&1; then
        echo "(NeoOS isn't running here; the new version starts next time you log in.)"
        return 0
    fi
    echo "Restarting the desktop on the new version…"
    "$PREFIX/bin/neoos9" restart-desktop || echo "(Could not restart it; log out and back in to use the new version.)"
}

# Ask for the password once, now, instead of in the middle of the build's
# output: a sudo prompt nobody sees times out, and each time-out counts as a
# failed password, so a few of them lock the account for a while (faillock)
# and even the right password is then refused. Then keep sudo's login
# fresh until the script ends, so it doesn't ask again.
sudo_once() {
    [ "$(id -u)" = 0 ] && return 0
    [ "$SUDOCMD" = sudo ] || return 0      # the graphical installer answers for itself
    [ -n "${SUDO_KEEPALIVE:-}" ] && return 0
    if ! sudo -n -v 2>/dev/null; then
        echo "NeoOS needs your password to install its system files (asked once, now)."
        sudo -v || { echo "Couldn't get administrator rights; nothing was changed." >&2; exit 1; }
    fi
    ( while kill -0 $$ 2>/dev/null; do sudo -n -v 2>/dev/null; sleep 50; done ) &
    SUDO_KEEPALIVE=$!
    trap 'kill "$SUDO_KEEPALIVE" 2>/dev/null' EXIT
}

case "$ACTION" in
    restart) restart_desktop; exit 0 ;;
    version)
        echo "This folder:  $(git rev-parse --short HEAD 2>/dev/null || echo unknown)"
        if [ -x "$PREFIX/bin/neoos9" ]; then
            echo "Installed:    $PREFIX/bin/neoos9 (built $(date -r "$PREFIX/bin/neoos9" '+%Y-%m-%d %H:%M'))"
        else
            echo "Installed:    not in $PREFIX"
        fi
        exit 0 ;;
    uninstall)
        sudo_once
        $SUDO rm -f "$PREFIX/bin/neoos9" "$PREFIX/bin/neoos9-webview"
        $SUDO rm -rf "$PREFIX/share/neoos9" "$PREFIX/share/themes/NeoOS9" "$PREFIX/share/icons/NeoOS9"
        for a in $APPS seeker; do $SUDO rm -f "$PREFIX/share/applications/neoos9-$a.desktop"; done
        $SUDOCMD rm -f /usr/share/xsessions/neoos9.desktop /usr/share/xdg-desktop-portal/portals/neoos9.portal
        $SUDOCMD rm -rf /usr/share/sddm/themes/neoos9 /etc/sddm.conf.d/zz-neoos9.conf
        if [ -d /usr/share/plymouth/themes/neoos9 ] || [ -f /etc/initcpio/install/neoos9-plymouth ]; then
            $SUDOCMD sh session/boot-screen.sh --remove || true
        fi
        rm -rf "$HOME/.local/share/neoos9/update"
        echo "NeoOS 9 removed. Your settings are still in ~/.config/neoos9."
        exit 0 ;;
esac

sudo_once

# --update: the newest version from GitHub first.
if [ "$UPDATE" = 1 ]; then
    if [ -d .git ] && command -v git >/dev/null 2>&1; then
        echo "Getting the newest version from GitHub…"
        if ! git pull --ff-only; then
            echo "(git pull failed — you may have local changes. Installing what's in this folder.)"
        fi
    else
        echo "(Not a git checkout; installing what's in this folder.)"
    fi
fi

# Everything NeoOS uses, from the distribution's packages (skip with
# NEOOS9_NO_DEPS=1). Missing optional pieces only turn features off.
# AMD graphics: X's generic "modesetting" driver can't stop windows tearing
# as they move; the amdgpu X driver can (TearFree, which NeoOS turns on).
# X picks it by itself once it's installed.
amd_x_driver() {
    amd=0
    for d in /sys/class/drm/card*/device/driver; do
        [ "$(basename "$(readlink "$d" 2>/dev/null)")" = amdgpu ] && amd=1
    done
    [ "$amd" = 1 ] || return 0
    echo "AMD graphics found: installing the AMD X driver (for tear-free windows)…"
    if command -v pacman >/dev/null 2>&1; then
        $PSUDO pacman -S --needed --noconfirm xf86-video-amdgpu
    elif command -v apt-get >/dev/null 2>&1; then
        $PSUDO apt-get install -y xserver-xorg-video-amdgpu
    elif command -v dnf >/dev/null 2>&1; then
        $PSUDO dnf install -y xorg-x11-drv-amdgpu
    elif command -v xbps-install >/dev/null 2>&1; then
        $PSUDO xbps-install -y xf86-video-amdgpu
    elif command -v zypper >/dev/null 2>&1; then
        $PSUDO zypper --non-interactive install xf86-video-amdgpu
    fi || echo "(The AMD X driver could not be installed.)"
    echo "(It's used from the next time you log in.)"
}

# Intel graphics: the stock modesetting driver can't do tear-free drawing
# and lags on low-power chips; the Intel X driver does both better.
intel_x_driver() {
    intel=0
    for d in /sys/class/drm/card*/device/driver; do
        [ "$(basename "$(readlink "$d" 2>/dev/null)")" = i915 ] && intel=1
    done
    [ "$intel" = 1 ] || return 0
    echo "Intel graphics found: installing the Intel X driver (for smooth, tear-free windows)…"
    if command -v pacman >/dev/null 2>&1; then
        $PSUDO pacman -S --needed --noconfirm xf86-video-intel
    elif command -v apt-get >/dev/null 2>&1; then
        $PSUDO apt-get install -y xserver-xorg-video-intel
    elif command -v dnf >/dev/null 2>&1; then
        $PSUDO dnf install -y xorg-x11-drv-intel
    elif command -v xbps-install >/dev/null 2>&1; then
        $PSUDO xbps-install -y xf86-video-intel
    elif command -v zypper >/dev/null 2>&1; then
        $PSUDO zypper --non-interactive install xf86-video-intel
    fi || { echo "(The Intel X driver could not be installed.)"; return 0; }
    # Its tear-free mode is set in the X config (not changeable later).
    conf=/etc/X11/xorg.conf.d/20-intel.conf
    if [ ! -e "$conf" ]; then
        $PSUDO mkdir -p /etc/X11/xorg.conf.d
        printf 'Section "Device"\n    Identifier "Intel Graphics"\n    Driver "intel"\n    Option "TearFree" "true"\nEndSection\n' | $PSUDO tee "$conf" >/dev/null
    fi
    echo "(It's used from the next time you restart.)"
}

install_deps() {
    [ "$DEPS" = 1 ] || return 0
    PSUDO=""
    [ "$(id -u)" != 0 ] && PSUDO=$SUDOCMD
    echo "Installing the programs NeoOS 9 needs…"
    if command -v pacman >/dev/null 2>&1; then
        $PSUDO pacman -S --needed --noconfirm base-devel git rust pkgconf gtk3 webkit2gtk-4.1 \
            xorg-server xorg-xrandr xorg-xset xorg-xrdb xorg-xinit xorg-server-xephyr \
            dbus xdg-desktop-portal xdg-desktop-portal-gtk xdg-user-dirs libnotify \
            networkmanager playerctl ffmpeg alsa-utils libpulse udisks2 polkit glib2 \
            curl unzip fontconfig ttf-dejavu sddm qt6-declarative \
            bluez bluez-utils cups gvfs gvfs-smb xorg-setxkbmap flatpak libarchive dosfstools exfatprogs ntfs-3g poppler xclip || echo "(Some packages could not be installed.)"
    elif command -v apt-get >/dev/null 2>&1; then
        $PSUDO apt-get update
        $PSUDO apt-get install -y build-essential git cargo rustc pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev \
            xserver-xorg x11-xserver-utils xinit xserver-xephyr dbus-x11 xdg-desktop-portal xdg-desktop-portal-gtk \
            xdg-user-dirs libnotify-bin network-manager playerctl ffmpeg alsa-utils pulseaudio-utils udisks2 \
            policykit-1 libglib2.0-bin curl unzip fontconfig fonts-dejavu sddm qml6-module-qtquick \
            bluez cups gvfs gvfs-backends x11-xkb-utils flatpak libarchive-tools dosfstools exfatprogs ntfs-3g poppler-utils xclip || echo "(Some packages could not be installed.)"
    elif command -v dnf >/dev/null 2>&1; then
        $PSUDO dnf install -y gcc make git cargo rust pkgconf-pkg-config gtk3-devel webkit2gtk4.1-devel \
            xorg-x11-server-Xorg xrandr xset xrdb xinit xorg-x11-server-Xephyr dbus-x11 xdg-desktop-portal \
            xdg-desktop-portal-gtk xdg-user-dirs libnotify NetworkManager playerctl ffmpeg-free alsa-utils \
            pulseaudio-utils udisks2 polkit glib2 curl unzip fontconfig dejavu-sans-fonts sddm \
            bluez cups gvfs gvfs-smb setxkbmap flatpak bsdtar dosfstools exfatprogs ntfs-3g poppler-utils xclip || echo "(Some packages could not be installed.)"
    elif command -v xbps-install >/dev/null 2>&1; then
        $PSUDO xbps-install -Sy base-devel git cargo rust pkg-config gtk+3-devel libwebkit2gtk41-devel \
            xorg-server xrandr xset xrdb xinit xorg-server-xephyr dbus xdg-desktop-portal xdg-desktop-portal-gtk \
            xdg-user-dirs libnotify NetworkManager playerctl ffmpeg alsa-utils pulseaudio-utils udisks2 polkit \
            glib curl unzip fontconfig dejavu-fonts-ttf sddm \
            bluez cups gvfs gvfs-smb setxkbmap flatpak bsdtar dosfstools exfatprogs ntfs-3g poppler-utils xclip || echo "(Some packages could not be installed.)"
    elif command -v zypper >/dev/null 2>&1; then
        $PSUDO zypper --non-interactive install gcc make git cargo rust pkg-config gtk3-devel webkit2gtk3-devel \
            xorg-x11-server xrandr xset xrdb xinit xorg-x11-server-Xephyr dbus-1-x11 xdg-desktop-portal \
            xdg-desktop-portal-gtk xdg-user-dirs libnotify-tools NetworkManager playerctl ffmpeg alsa-utils \
            pulseaudio-utils udisks2 polkit glib2-tools curl unzip fontconfig dejavu-fonts sddm \
            bluez cups gvfs gvfs-backends setxkbmap flatpak bsdtar dosfstools exfatprogs ntfs-3g poppler-tools xclip || echo "(Some packages could not be installed.)"
    else
        echo "(Unknown package manager: install Rust, WebKitGTK 4.1, xrandr, NetworkManager, playerctl, ffmpeg and udisks2 yourself.)"
    fi
    amd_x_driver
    intel_x_driver
    # Turn on the services that need it (systemd; other inits: by hand).
    if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
        $PSUDO systemctl enable NetworkManager >/dev/null 2>&1 || true
        $PSUDO systemctl enable --now bluetooth >/dev/null 2>&1 || true
        $PSUDO systemctl enable --now cups >/dev/null 2>&1 || true
        if ! systemctl is-enabled display-manager >/dev/null 2>&1; then
            $PSUDO systemctl enable sddm >/dev/null 2>&1 || true
        fi
    fi
    # runit (Void): Bluetooth and printing services.
    if [ -d /etc/sv ] && [ -d /var/service ]; then
        for sv in bluetoothd cupsd dbus; do
            [ -d "/etc/sv/$sv" ] && [ ! -e "/var/service/$sv" ] && $PSUDO ln -s "/etc/sv/$sv" /var/service/ 2>/dev/null || true
        done
    fi
    xdg-user-dirs-update >/dev/null 2>&1 || true
}
install_deps
[ "$DEPS_ONLY" = 1 ] && { echo "Packages installed."; exit 0; }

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

# Install a program beside the old one, then swap it in: replacing a
# running program in place fails ("text file busy") or crashes it.
put() { # src dest
    $SUDO install -Dm755 "$1" "$2.new"
    $SUDO mv -f "$2.new" "$2"
}

echo "Installing into $PREFIX…"
put target/release/neoos9 "$PREFIX/bin/neoos9"
if [ "$WEBVIEW" = 1 ]; then
    put target/release/neoos9-webview "$PREFIX/bin/neoos9-webview"
fi
$SUDO mkdir -p "$PREFIX/share/neoos9/sounds" "$PREFIX/share/themes"
$SUDO cp assets/sounds/*.wav "$PREFIX/share/neoos9/sounds/"
$SUDO rm -rf "$PREFIX/share/themes/NeoOS9"
$SUDO cp -r themes/NeoOS9 "$PREFIX/share/themes/NeoOS9"
if [ "$SOUNDS" = 1 ] && [ ! -d "$PREFIX/share/neoos9/sounds/platinum" ]; then
    echo "Getting the Mac OS 9 Platinum sound track…"
    $SUDO "$PREFIX/bin/neoos9" get-sounds "$PREFIX/share/neoos9/sounds/platinum" \
        || echo "(Could not download the Platinum sounds; get them later in Appearance ▸ Sound.)"
fi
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
elif ! $SUDOCMD install -Dm644 /tmp/neoos9.portal.$$ /usr/share/xdg-desktop-portal/portals/neoos9.portal; then
    echo "(Could not register the file chooser portal; other programs will use their own Open dialogs.)"
fi
rm -f /tmp/neoos9.portal.$$

# The login screen entry (display managers look in /usr/share/xsessions).
sed "s|^Exec=.*|Exec=$PREFIX/bin/neoos9 session|" session/neoos9.desktop > /tmp/neoos9.desktop.$$
if [ "$(id -u)" = 0 ]; then
    install -Dm644 /tmp/neoos9.desktop.$$ /usr/share/xsessions/neoos9.desktop
elif ! $SUDOCMD install -Dm644 /tmp/neoos9.desktop.$$ /usr/share/xsessions/neoos9.desktop; then
    echo "(Could not add the login screen entry; copy session/neoos9.desktop to /usr/share/xsessions yourself.)"
fi
rm -f /tmp/neoos9.desktop.$$

# The NeoOS login screen. It's an SDDM theme, so SDDM becomes the login
# manager (instead of LightDM, GDM, ly…), after asking.
current_dm() {
    if [ -L /etc/systemd/system/display-manager.service ]; then
        basename "$(readlink /etc/systemd/system/display-manager.service)" .service
    elif [ -d /var/service ]; then
        for d in sddm lightdm gdm lxdm ly xdm slim; do
            [ -e "/var/service/$d" ] && { echo "$d"; return; }
        done
    fi
}

install_sddm() {
    if command -v pacman >/dev/null 2>&1; then $SUDOCMD pacman -S --needed --noconfirm sddm qt6-declarative
    elif command -v apt-get >/dev/null 2>&1; then $SUDOCMD apt-get install -y sddm qml6-module-qtquick
    elif command -v dnf >/dev/null 2>&1; then $SUDOCMD dnf install -y sddm
    elif command -v xbps-install >/dev/null 2>&1; then $SUDOCMD xbps-install -Sy sddm
    elif command -v zypper >/dev/null 2>&1; then $SUDOCMD zypper --non-interactive install sddm
    else return 1
    fi
}

setup_login_screen() {
    DM=$(current_dm)
    if [ "$DM" != sddm ]; then
        if [ -n "$DM" ]; then
            echo "Your login screen is $DM. The NeoOS login screen needs SDDM in its place"
            echo "(your other desktops, like Cinnamon, stay on it as choices)."
        else
            echo "The NeoOS login screen needs SDDM as the login manager."
        fi
        ANSWER=y
        if [ -t 0 ]; then
            printf "Switch to the NeoOS login screen? [Y/n] "
            read -r ANSWER || ANSWER=n
        fi
        case "$ANSWER" in [nN]*) echo "(Keeping $DM. Run ./install.sh again to switch later.)"; return 0 ;; esac
    fi
    if ! command -v sddm >/dev/null 2>&1; then
        echo "Installing SDDM…"
        install_sddm || { echo "(Could not install SDDM; install it and run ./install.sh again.)"; return 0; }
    fi
    echo "Installing the NeoOS login screen…"
    $SUDOCMD "$PREFIX/bin/neoos9" login-theme /usr/share/sddm/themes/neoos9 || { echo "(Could not write the login screen.)"; return 0; }
    # A folder of your own in it: NeoOS keeps your desktop pattern and
    # picture there, so the login screen matches the desktop.
    OWNER=${SUDO_USER:-$(id -un)}
    if [ "$OWNER" != root ]; then
        $SUDOCMD mkdir -p /usr/share/sddm/themes/neoos9/desktop && $SUDOCMD chown "$OWNER" /usr/share/sddm/themes/neoos9/desktop
    fi
    $SUDOCMD mkdir -p /etc/sddm.conf.d
    printf '[Theme]\nCurrent=neoos9\n' | $SUDOCMD tee /etc/sddm.conf.d/zz-neoos9.conf >/dev/null
    # /etc/sddm.conf is read last and would win.
    if [ -f /etc/sddm.conf ] && grep -q '^Current=' /etc/sddm.conf; then
        $SUDOCMD sed -i 's/^Current=.*/Current=neoos9/' /etc/sddm.conf
    fi
    if [ "$DM" != sddm ]; then
        if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
            [ -n "$DM" ] && $SUDOCMD systemctl disable "$DM" 2>/dev/null || true
            $SUDOCMD systemctl enable sddm && SWITCHED=1
        elif [ -d /var/service ] && [ -d /etc/sv/sddm ]; then
            [ -n "$DM" ] && $SUDOCMD rm -f "/var/service/$DM"
            $SUDOCMD ln -sf /etc/sv/sddm /var/service/ && SWITCHED=1
        else
            echo "(Turn on the sddm service and turn off $DM yourself to use the NeoOS login screen.)"
        fi
        [ "$SWITCHED" = 1 ] && echo "The NeoOS login screen will appear the next time you restart."
    else
        echo "The NeoOS login screen is set (you'll see it next time you log out)."
    fi
}
[ "$LOGIN_SCREEN" = 1 ] && setup_login_screen

# The NeoOS boot screen: Plymouth with the NeoOS theme. session/boot-screen.sh
# installs Plymouth if needed and turns it on (initramfs hook, the "splash"
# kernel option). It's offered once — on install, or on the first update
# that has it — and the theme is refreshed on later updates when it changes.
setup_boot_screen() {
    CFG=${XDG_CONFIG_HOME:-$HOME/.config}
    ASKED="$CFG/neoos9/boot-screen-offered"
    # Set up by an older version that didn't add its own initramfs hook:
    # set it up again.
    if [ -f /usr/share/plymouth/themes/neoos9/neoos9.plymouth ] && command -v mkinitcpio >/dev/null 2>&1 && [ ! -f /etc/initcpio/install/neoos9-plymouth ]; then
        [ "$BOOT_SCREEN" = default ] && BOOT_SCREEN=1
    fi
    if [ -f /usr/share/plymouth/themes/neoos9/neoos9.plymouth ] && [ "$BOOT_SCREEN" != 1 ]; then
        # Installed already: refresh it only if this version draws it differently.
        T=$(mktemp -d) || return 0
        XDG_CONFIG_HOME="$CFG" "$PREFIX/bin/neoos9" plymouth-theme "$T" >/dev/null 2>&1
        SAME=1
        for f in "$T"/*; do cmp -s "$f" "/usr/share/plymouth/themes/neoos9/$(basename "$f")" || SAME=0; done
        rm -rf "$T"
        [ "$SAME" = 1 ] && return 0
        echo "Updating the NeoOS boot screen…"
    else
        [ "$BOOT_SCREEN" = default ] && [ "$UPDATE" = 1 ] && [ -f "$ASKED" ] && return 0
        mkdir -p "$CFG/neoos9" && : > "$ASKED"
        if [ "$BOOT_SCREEN" = default ] && [ -t 0 ]; then
            echo "NeoOS can show its own boot screen as your computer starts. This installs"
            echo "Plymouth and adds \"splash\" to your kernel options."
            printf "Use the NeoOS boot screen? [Y/n] "
            read -r ANSWER || ANSWER=n
            case "$ANSWER" in [nN]*) echo "(Run ./install.sh --boot-screen to set it up later.)"; return 0 ;; esac
        fi
        echo "Installing the NeoOS boot screen…"
    fi
    $SUDOCMD sh session/boot-screen.sh "$PREFIX/bin/neoos9" "$CFG" || echo "(The boot screen could not be set up: see /var/log/neoos9-boot-screen.log.)"
}
[ "$BOOT_SCREEN" != 0 ] && setup_boot_screen
# A fresh install replaces any build waiting from Software Update.
rm -rf "$HOME/.local/share/neoos9/update"

if [ "$UPDATE" = 1 ] || { [ "$RESTART" = auto ] && [ -n "$DISPLAY" ] && pgrep -u "$(id -u)" -x neoos9 >/dev/null 2>&1; }; then
    if [ "$RESTART" != 0 ]; then
        restart_desktop
    fi
    [ "$UPDATE" = 1 ] && { echo; echo "NeoOS 9 is up to date."; exit 0; }
fi

cat <<MSG

NeoOS 9 is installed.

  • Log out, and choose "NeoOS 9" on your login screen, or
  • with startx, put   exec $PREFIX/bin/neoos9 session   in ~/.xinitrc, or
  • try it in a window first:   ./run-nested.sh   (needs Xephyr)
MSG
