#!/bin/sh
# Set up the NeoOS boot screen: installs Plymouth if needed, turns it on
# (initramfs hook and kernel options), writes the NeoOS theme, keeps it up
# until the login screen takes over, rebuilds the initramfs and checks the
# result. Run as root:
#     boot-screen.sh /path/to/neoos9 [the user's config folder, e.g. ~/.config]
# install.sh runs it; Software Update runs a copy built into neoos9.
# Everything it does is logged to /var/log/neoos9-boot-screen.log.
set -u
NEOOS9=${1:?usage: boot-screen.sh /path/to/neoos9 [config dir]}
CFG=${2:-}
THEME_DIR=/usr/share/plymouth/themes/neoos9
LOG=/var/log/neoos9-boot-screen.log
# Kernel options: the splash itself, and quiet booting so no text shows
# around it. Options with a value are only added if not set already.
OPTS="quiet splash loglevel=3 rd.udev.log_level=3 systemd.show_status=auto vt.global_cursor_default=0"

if [ "$(id -u)" != 0 ]; then
    echo "boot-screen.sh needs to run as root." >&2
    exit 1
fi

fail() {
    echo "$*"
    exit 1
}

# True when the options in "$1" already have option $2's name.
has_opt() {
    key=${2%%=*}
    echo " $1 " | tr '"'"'" '  ' | grep -Eq "[[:space:]]$key(=[^[:space:]]*)?[[:space:]]"
}

main() {
    echo "== NeoOS boot screen setup, $(date)"

    # 1. Plymouth itself.
    if ! command -v plymouth-set-default-theme >/dev/null 2>&1; then
        echo "Installing Plymouth…"
        if command -v pacman >/dev/null 2>&1; then pacman -S --needed --noconfirm plymouth
        elif command -v apt-get >/dev/null 2>&1; then DEBIAN_FRONTEND=noninteractive apt-get install -y plymouth
        elif command -v dnf >/dev/null 2>&1; then dnf install -y plymouth plymouth-scripts plymouth-plugin-script
        elif command -v xbps-install >/dev/null 2>&1; then xbps-install -Sy plymouth
        elif command -v zypper >/dev/null 2>&1; then zypper --non-interactive install plymouth plymouth-scripts plymouth-plugin-script
        fi
        command -v plymouth-set-default-theme >/dev/null 2>&1 || fail "Could not install Plymouth, so the boot screen isn't set up."
    fi

    # 2. The theme, drawn with the user's pattern and accent colour.
    echo "Writing the NeoOS boot screen…"
    rm -rf "$THEME_DIR"
    if [ -n "$CFG" ]; then
        XDG_CONFIG_HOME="$CFG" "$NEOOS9" plymouth-theme "$THEME_DIR" || fail "Could not draw the boot screen."
    else
        "$NEOOS9" plymouth-theme "$THEME_DIR" || fail "Could not draw the boot screen."
    fi
    [ -f "$THEME_DIR/neoos9.plymouth" ] || fail "The boot screen theme wasn't written to $THEME_DIR."
    plymouth-set-default-theme neoos9 || fail "Plymouth wouldn't take the NeoOS theme."
    [ "$(plymouth-set-default-theme)" = neoos9 ] || fail "Plymouth's theme is still $(plymouth-set-default-theme), not neoos9."
    echo "Plymouth theme: $(plymouth-set-default-theme)"

    # 3. Plymouth in the initramfs. Debian's initramfs-tools and dracut pick
    # it up by themselves; mkinitcpio (Arch) needs its hook, after
    # udev/systemd and so before any disk-unlock hook.
    MKC=/etc/mkinitcpio.conf
    if command -v mkinitcpio >/dev/null 2>&1; then
        HOOKS_FILE=$MKC
        for f in /etc/mkinitcpio.conf.d/*.conf; do
            [ -f "$f" ] && grep -q '^HOOKS=' "$f" && HOOKS_FILE=$f
        done
        if ! grep -Eq '^HOOKS=.*[( ]plymouth[ )]' "$HOOKS_FILE"; then
            if grep -Eq '^HOOKS=.*[( ]systemd[ )]' "$HOOKS_FILE"; then
                sed -i -E '/^HOOKS=/ s/([( ])systemd([ )])/\1systemd plymouth\2/' "$HOOKS_FILE"
            elif grep -Eq '^HOOKS=.*[( ]udev[ )]' "$HOOKS_FILE"; then
                sed -i -E '/^HOOKS=/ s/([( ])udev([ )])/\1udev plymouth\2/' "$HOOKS_FILE"
            else
                echo "(Add plymouth to HOOKS in $HOOKS_FILE yourself.)"
            fi
        fi
        echo "mkinitcpio hooks ($HOOKS_FILE): $(grep '^HOOKS=' "$HOOKS_FILE")"
    fi

    # 4. Kernel options, wherever this computer's boot loader keeps them.
    CMDLINE_SET=0
    # GRUB
    if [ -f /etc/default/grub ]; then
        grep -Eq '^GRUB_CMDLINE_LINUX_DEFAULT=' /etc/default/grub || echo 'GRUB_CMDLINE_LINUX_DEFAULT=""' >> /etc/default/grub
        for w in $OPTS; do
            has_opt "$(grep -E '^GRUB_CMDLINE_LINUX_DEFAULT=' /etc/default/grub | cut -d= -f2-)" "$w" ||
                sed -i -E "s/^(GRUB_CMDLINE_LINUX_DEFAULT=[\"'])(.*)([\"'])\$/\\1\\2 $w\\3/; s/^(GRUB_CMDLINE_LINUX_DEFAULT=[\"']) /\\1/" /etc/default/grub
        done
        echo "GRUB: $(grep -E '^GRUB_CMDLINE_LINUX_DEFAULT=' /etc/default/grub)"
        if command -v update-grub >/dev/null 2>&1; then update-grub
        elif command -v grub-mkconfig >/dev/null 2>&1 && [ -f /boot/grub/grub.cfg ]; then grub-mkconfig -o /boot/grub/grub.cfg
        elif command -v grub2-mkconfig >/dev/null 2>&1 && [ -f /boot/grub2/grub.cfg ]; then grub2-mkconfig -o /boot/grub2/grub.cfg
        fi
        CMDLINE_SET=1
    fi
    # Fedora-style boot entries
    if command -v grubby >/dev/null 2>&1; then
        grubby --update-kernel=ALL --args="$OPTS" && CMDLINE_SET=1
    fi
    # systemd-boot entries
    for d in /boot/loader/entries /efi/loader/entries /boot/efi/loader/entries; do
        [ -d "$d" ] || continue
        for f in "$d"/*.conf; do
            [ -f "$f" ] || continue
            grep -q '^options' "$f" || continue
            for w in $OPTS; do
                has_opt "$(grep -E '^options' "$f" | head -1 | cut -c8-)" "$w" || sed -i -E "/^options/ s/\$/ $w/" "$f"
            done
            echo "systemd-boot $f: $(grep -E '^options' "$f")"
            CMDLINE_SET=1
        done
    done
    # kernel-install / unified kernel images
    if [ -f /etc/kernel/cmdline ]; then
        for w in $OPTS; do
            has_opt "$(head -1 /etc/kernel/cmdline)" "$w" || sed -i -E "1 s/\$/ $w/" /etc/kernel/cmdline
        done
        echo "/etc/kernel/cmdline: $(head -1 /etc/kernel/cmdline)"
        CMDLINE_SET=1
    fi
    # Limine
    for f in /boot/limine.conf /boot/limine/limine.conf /boot/EFI/limine/limine.conf /efi/limine.conf; do
        [ -f "$f" ] || continue
        for w in $OPTS; do
            key=${w%%=*}
            sed -i -E "/^[[:space:]]*(kernel_)?cmdline:/ { /[ :]$key(=[^ ]*)?( |\$)/! s/\$/ $w/ }" "$f"
        done
        CMDLINE_SET=1
    done
    # rEFInd
    if [ -f /boot/refind_linux.conf ]; then
        for w in $OPTS; do
            key=${w%%=*}
            sed -i -E "/^[[:space:]]*\"/ { / $key(=[^ \"]*)?[ \"]/! s/\"[[:space:]]*\$/ $w\"/ }" /boot/refind_linux.conf
        done
        CMDLINE_SET=1
    fi
    if [ "$CMDLINE_SET" = 0 ]; then
        echo "(Couldn't find your boot loader's settings: add \"$OPTS\" to the kernel options yourself.)"
    fi

    # 5. Keep the boot screen up until the login screen is ready, instead of
    # dropping to the text console in between.
    if [ -d /run/systemd/system ] && { [ -f /usr/lib/systemd/system/sddm.service ] || [ -f /lib/systemd/system/sddm.service ]; }; then
        mkdir -p /etc/systemd/system/sddm.service.d
        cat > /etc/systemd/system/sddm.service.d/neoos9-plymouth.conf <<'UNIT'
# The NeoOS boot screen stays up until SDDM takes over the display.
[Unit]
Conflicts=plymouth-quit.service
After=plymouth-quit.service rc-local.service plymouth-start.service systemd-user-sessions.service
OnFailure=plymouth-quit.service

[Service]
ExecStartPre=-/usr/bin/plymouth deactivate
ExecStartPost=-/usr/bin/sleep 3
ExecStartPost=-/usr/bin/plymouth quit --retain-splash
UNIT
        systemctl daemon-reload 2>/dev/null || true
    fi

    # 6. Rebuild the initramfs so the theme is in it, and check it is.
    echo "Rebuilding the initramfs (this takes a moment)…"
    if command -v mkinitcpio >/dev/null 2>&1; then mkinitcpio -P || fail "mkinitcpio failed (see $LOG)."
    elif command -v update-initramfs >/dev/null 2>&1; then update-initramfs -u -k all || fail "update-initramfs failed (see $LOG)."
    elif command -v dracut >/dev/null 2>&1; then dracut -f --regenerate-all || fail "dracut failed (see $LOG)."
    else plymouth-set-default-theme -R neoos9 || fail "Could not rebuild the initramfs."
    fi
    if command -v lsinitcpio >/dev/null 2>&1; then
        for img in /boot/initramfs-*.img; do
            [ -f "$img" ] || continue
            case "$img" in *fallback*) continue ;; esac
            if lsinitcpio "$img" 2>/dev/null | grep -q 'plymouth/themes/neoos9/neoos9.script'; then
                echo "$img has the NeoOS boot screen."
            else
                fail "The NeoOS boot screen isn't in $img (see $LOG)."
            fi
        done
    elif command -v lsinitrd >/dev/null 2>&1; then
        lsinitrd 2>/dev/null | grep -q 'plymouth/themes/neoos9' || echo "(Couldn't find the NeoOS theme in the current initramfs.)"
    fi
    echo "The NeoOS boot screen will appear the next time you restart."
}

main > "$LOG" 2>&1
STATUS=$?
cat "$LOG"
if [ "$STATUS" != 0 ]; then
    # The last lines on standard error too, for Software Update's dialog.
    grep -v '^ ' "$LOG" | tail -n 1 >&2
fi
exit "$STATUS"
