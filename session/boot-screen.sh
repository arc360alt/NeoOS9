#!/bin/sh
# Set up the NeoOS boot screen: installs Plymouth if needed, turns it on
# (initramfs hook and the "splash" kernel option), writes the NeoOS theme and
# rebuilds the initramfs. Run as root:
#     boot-screen.sh /path/to/neoos9 [the user's config folder, e.g. ~/.config]
# install.sh runs it; Software Update runs a copy built into neoos9.
set -u
NEOOS9=${1:?usage: boot-screen.sh /path/to/neoos9 [config dir]}
CFG=${2:-}
THEME_DIR=/usr/share/plymouth/themes/neoos9

if [ "$(id -u)" != 0 ]; then
    echo "boot-screen.sh needs to run as root." >&2
    exit 1
fi

# 1. Plymouth itself.
if ! command -v plymouth-set-default-theme >/dev/null 2>&1; then
    echo "Installing Plymouth…"
    if command -v pacman >/dev/null 2>&1; then pacman -S --needed --noconfirm plymouth
    elif command -v apt-get >/dev/null 2>&1; then DEBIAN_FRONTEND=noninteractive apt-get install -y plymouth
    elif command -v dnf >/dev/null 2>&1; then dnf install -y plymouth plymouth-scripts plymouth-plugin-script
    elif command -v xbps-install >/dev/null 2>&1; then xbps-install -Sy plymouth
    elif command -v zypper >/dev/null 2>&1; then zypper --non-interactive install plymouth plymouth-scripts plymouth-plugin-script
    fi
    if ! command -v plymouth-set-default-theme >/dev/null 2>&1; then
        echo "Could not install Plymouth, so the boot screen isn't set up." >&2
        exit 1
    fi
fi

# 2. The theme, drawn with the user's pattern and accent colour.
echo "Writing the NeoOS boot screen…"
if [ -n "$CFG" ]; then
    XDG_CONFIG_HOME="$CFG" "$NEOOS9" plymouth-theme "$THEME_DIR" || exit 1
else
    "$NEOOS9" plymouth-theme "$THEME_DIR" || exit 1
fi
plymouth-set-default-theme neoos9 || exit 1

# 3. Plymouth in the initramfs. Debian's initramfs-tools and dracut pick it
# up by themselves; mkinitcpio (Arch) needs its hook, after udev/systemd and
# so before any disk-unlock hook.
MKC=/etc/mkinitcpio.conf
if command -v mkinitcpio >/dev/null 2>&1 && [ -f "$MKC" ] && ! grep -Eq '^HOOKS=.*[( ]plymouth[ )]' "$MKC"; then
    if grep -Eq '^HOOKS=.*[( ]systemd[ )]' "$MKC"; then
        sed -i -E '/^HOOKS=/ s/([( ])systemd([ )])/\1systemd plymouth\2/' "$MKC"
    elif grep -Eq '^HOOKS=.*[( ]udev[ )]' "$MKC"; then
        sed -i -E '/^HOOKS=/ s/([( ])udev([ )])/\1udev plymouth\2/' "$MKC"
    else
        echo "(Add plymouth to HOOKS in $MKC yourself.)"
    fi
fi

# 4. The "splash" kernel option (and "quiet", so text doesn't cover it),
# wherever this computer's boot loader keeps its options.
has_word() { echo "$1" | grep -Eq "(^|[ \"'])$2([ \"']|$)"; }
CMDLINE_SET=0
# GRUB
if [ -f /etc/default/grub ]; then
    for w in quiet splash; do
        if ! has_word "$(grep -E '^GRUB_CMDLINE_LINUX_DEFAULT=' /etc/default/grub)" $w; then
            if grep -Eq '^GRUB_CMDLINE_LINUX_DEFAULT=' /etc/default/grub; then
                sed -i -E "s/^(GRUB_CMDLINE_LINUX_DEFAULT=[\"'])(.*)([\"'])\$/\\1\\2 $w\\3/; s/^(GRUB_CMDLINE_LINUX_DEFAULT=[\"']) /\\1/" /etc/default/grub
            else
                echo "GRUB_CMDLINE_LINUX_DEFAULT=\"$w\"" >> /etc/default/grub
            fi
        fi
    done
    if command -v update-grub >/dev/null 2>&1; then update-grub
    elif command -v grub-mkconfig >/dev/null 2>&1 && [ -f /boot/grub/grub.cfg ]; then grub-mkconfig -o /boot/grub/grub.cfg
    elif command -v grub2-mkconfig >/dev/null 2>&1 && [ -f /boot/grub2/grub.cfg ]; then grub2-mkconfig -o /boot/grub2/grub.cfg
    fi
    CMDLINE_SET=1
fi
# Fedora-style boot entries
if command -v grubby >/dev/null 2>&1; then
    grubby --update-kernel=ALL --args="quiet splash" && CMDLINE_SET=1
fi
# systemd-boot entries
for d in /boot/loader/entries /efi/loader/entries /boot/efi/loader/entries; do
    [ -d "$d" ] || continue
    for f in "$d"/*.conf; do
        [ -f "$f" ] || continue
        grep -q '^options' "$f" || continue
        for w in quiet splash; do
            grep -E '^options' "$f" | grep -Eq "(^|[[:space:]])$w([[:space:]]|\$)" || sed -i -E "/^options/ s/\$/ $w/" "$f"
        done
        CMDLINE_SET=1
    done
done
# kernel-install / unified kernel images
if [ -f /etc/kernel/cmdline ]; then
    for w in quiet splash; do
        grep -Eq "(^|[[:space:]])$w([[:space:]]|\$)" /etc/kernel/cmdline || sed -i -E "1 s/\$/ $w/" /etc/kernel/cmdline
    done
    CMDLINE_SET=1
fi
# Limine
for f in /boot/limine.conf /boot/limine/limine.conf /boot/EFI/limine/limine.conf /efi/limine.conf; do
    [ -f "$f" ] || continue
    for w in quiet splash; do
        sed -i -E "/^[[:space:]]*(kernel_)?cmdline:/ { / $w( |\$)/! s/\$/ $w/ }" "$f"
    done
    CMDLINE_SET=1
done
# rEFInd
if [ -f /boot/refind_linux.conf ]; then
    for w in quiet splash; do
        sed -i -E "/^[[:space:]]*\"/ { / $w[ \"]/! s/\"[[:space:]]*\$/ $w\"/ }" /boot/refind_linux.conf
    done
    CMDLINE_SET=1
fi
if [ "$CMDLINE_SET" = 0 ]; then
    echo "(Couldn't find your boot loader's settings: add \"quiet splash\" to the kernel options yourself.)"
fi

# 5. Rebuild the initramfs so the theme is in it.
echo "Rebuilding the initramfs (this takes a moment)…"
if command -v mkinitcpio >/dev/null 2>&1; then mkinitcpio -P
elif command -v update-initramfs >/dev/null 2>&1; then update-initramfs -u -k all
elif command -v dracut >/dev/null 2>&1; then dracut -f --regenerate-all
else plymouth-set-default-theme -R neoos9
fi
echo "The NeoOS boot screen will appear the next time you restart."
