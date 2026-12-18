#!/bin/sh
# Set up the NeoOS boot screen: installs Plymouth if needed, turns it on
# (initramfs hook and kernel options), writes the NeoOS theme, keeps it up
# until the login screen takes over, rebuilds the initramfs and checks the
# result. Run as root:
#     boot-screen.sh /path/to/neoos9 [the user's config folder, e.g. ~/.config]
#     boot-screen.sh --remove      (undo it: back to the system's own theme)
# install.sh runs it; Software Update runs a copy built into neoos9.
# Everything it does is logged to /var/log/neoos9-boot-screen.log.
set -u
NEOOS9=${1:?usage: boot-screen.sh /path/to/neoos9 [config dir]}
CFG=${2:-}
THEME_DIR=/usr/share/plymouth/themes/neoos9
CONF=/etc/plymouth/plymouthd.conf
# Our own mkinitcpio hook: puts the theme, the script plugin and Plymouth's
# settings in the initramfs whatever theme Plymouth's own hook picks.
HOOK=neoos9-plymouth
HOOK_INSTALL=/etc/initcpio/install/$HOOK
LOG=/var/log/neoos9-boot-screen.log
SDDM_DROPIN=/etc/systemd/system/sddm.service.d/neoos9-plymouth.conf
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

# The mkinitcpio config file that holds HOOKS (a drop-in wins).
hooks_file() {
    f=/etc/mkinitcpio.conf
    for g in /etc/mkinitcpio.conf.d/*.conf; do
        [ -f "$g" ] && grep -q '^HOOKS=' "$g" && f=$g
    done
    echo "$f"
}

# The initramfs images and unified kernel images mkinitcpio makes (not the
# fallback ones), from its presets.
initramfs_images() {
    for p in /etc/mkinitcpio.d/*.preset; do
        [ -f "$p" ] || continue
        bash -c '. "$1" >/dev/null 2>&1
            for v in "${PRESETS[@]}"; do
                [ "$v" = fallback ] && continue
                u=${v}_uki; i=${v}_image
                [ -n "${!u:-}" ] && echo "${!u}"
                [ -n "${!i:-}" ] && echo "${!i}"
            done' _ "$p"
    done | sort -u
}

rebuild_initramfs() {
    echo "Rebuilding the initramfs (this takes a moment)…"
    if command -v mkinitcpio >/dev/null 2>&1; then mkinitcpio -P || fail "mkinitcpio failed (see $LOG)."
    elif command -v update-initramfs >/dev/null 2>&1; then update-initramfs -u -k all || fail "update-initramfs failed (see $LOG)."
    elif command -v dracut >/dev/null 2>&1; then dracut -f --regenerate-all || fail "dracut failed (see $LOG)."
    elif command -v plymouth-set-default-theme >/dev/null 2>&1; then plymouth-set-default-theme -R "$(plymouth-set-default-theme)" || fail "Could not rebuild the initramfs."
    fi
    # Limine and sdboot-manage write their boot entries from their own settings.
    if command -v limine-update >/dev/null 2>&1; then limine-update || true; fi
    if command -v sdboot-manage >/dev/null 2>&1 && [ -f /etc/sdboot-manage.conf ]; then sdboot-manage gen || true; fi
}

remove() {
    echo "== Removing the NeoOS boot screen, $(date)"
    [ -f "$CONF" ] && sed -i '/^[[:space:]]*Theme[[:space:]]*=[[:space:]]*neoos9[[:space:]]*$/d' "$CONF"
    if command -v mkinitcpio >/dev/null 2>&1; then
        HF=$(hooks_file)
        sed -i -E "/^HOOKS=/ s/ $HOOK([ )])/\1/" "$HF"
    fi
    rm -f "$HOOK_INSTALL" "/etc/initcpio/hooks/$HOOK" "$SDDM_DROPIN"
    systemctl daemon-reload 2>/dev/null || true
    rm -rf "$THEME_DIR"
    rebuild_initramfs
    echo "The NeoOS boot screen is removed."
}

main() {
    echo "== NeoOS boot screen setup, $(date)"
    echo "Plymouth: $(plymouth --version 2>/dev/null || echo not installed)"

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
    # Plymouth's settings: Theme=neoos9 in [Daemon]. Written directly, as
    # plymouth-set-default-theme doesn't work the same everywhere.
    mkdir -p "$(dirname "$CONF")"
    [ -f "$CONF" ] || : > "$CONF"
    grep -q '^\[Daemon\]' "$CONF" || printf '[Daemon]\n' >> "$CONF"
    sed -i '/^[[:space:]]*Theme[[:space:]]*=/d' "$CONF"
    sed -i 's/^\[Daemon\].*$/&\nTheme=neoos9/' "$CONF"
    grep -q '^Theme=neoos9$' "$CONF" || fail "Could not set the theme in $CONF."
    echo "$CONF:"; sed 's/^/    /' "$CONF"
    plymouth-set-default-theme neoos9 >/dev/null 2>&1 || true
    echo "plymouth-set-default-theme says: '$(plymouth-set-default-theme 2>&1)'"

    # 3. Plymouth in the initramfs. Debian's initramfs-tools and dracut pick
    # it up by themselves; mkinitcpio (Arch) needs its hook, after
    # udev/systemd and so before any disk-unlock hook.
    if command -v mkinitcpio >/dev/null 2>&1; then
        HOOKS_FILE=$(hooks_file)
        if ! grep -Eq '^HOOKS=.*[( ]plymouth[ )]' "$HOOKS_FILE"; then
            if grep -Eq '^HOOKS=.*[( ]systemd[ )]' "$HOOKS_FILE"; then
                sed -i -E '/^HOOKS=/ s/([( ])systemd([ )])/\1systemd plymouth\2/' "$HOOKS_FILE"
            elif grep -Eq '^HOOKS=.*[( ]udev[ )]' "$HOOKS_FILE"; then
                sed -i -E '/^HOOKS=/ s/([( ])udev([ )])/\1udev plymouth\2/' "$HOOKS_FILE"
            else
                fail "Couldn't add plymouth to HOOKS in $HOOKS_FILE: add it after udev or systemd yourself, then run this again."
            fi
        fi
        mkdir -p "$(dirname "$HOOK_INSTALL")"
        cat > "$HOOK_INSTALL" <<'HOOK'
#!/bin/bash
# The NeoOS 9 boot screen (written by NeoOS's boot-screen.sh). Adds the NeoOS
# theme; and when Plymouth's own hook is missing or broken, Plymouth itself.

plymouth_hook_works() {
    local f
    for f in /etc/initcpio/install/plymouth /usr/lib/initcpio/install/plymouth; do
        [[ -f "$f" ]] && (unset -f build; . "$f" >/dev/null 2>&1; declare -F build >/dev/null) && return 0
    done
    return 1
}

build() {
    local d lib=
    for d in /usr/lib/plymouth /usr/lib64/plymouth /usr/lib/x86_64-linux-gnu/plymouth; do
        [[ -f "$d/script.so" ]] && { lib=$d; break; }
    done
    add_full_dir /usr/share/plymouth/themes/neoos9
    add_file /etc/plymouth/plymouthd.conf
    [[ -n "$lib" ]] && add_binary "$lib/script.so"
    [[ " ${HOOKS[*]} " == *" plymouth "* ]] && plymouth_hook_works && return 0

    # Plymouth's own hook can't do it: everything plymouthd needs at boot.
    add_dir /dev/pts
    add_dir /run/plymouth
    add_binary plymouthd
    add_binary plymouth
    add_file /usr/share/plymouth/plymouthd.defaults
    add_file /etc/os-release
    for d in text details; do
        add_file "/usr/share/plymouth/themes/$d/$d.plymouth"
        [[ -n "$lib" ]] && add_binary "$lib/$d.so"
    done
    if [[ -n "$lib" ]]; then
        add_binary "$lib/renderers/drm.so"
        add_binary "$lib/renderers/frame-buffer.so"
    fi
    for d in 70-uaccess.rules 71-seat.rules; do
        [[ -f "/usr/lib/udev/rules.d/$d" ]] && add_file "/usr/lib/udev/rules.d/$d"
    done
    if [[ " ${HOOKS[*]} " == *" systemd "* ]]; then
        local u
        for u in plymouth-start.service plymouth-quit.service plymouth-quit-wait.service \
                 plymouth-switch-root.service systemd-ask-password-plymouth.path \
                 systemd-ask-password-plymouth.service; do
            add_systemd_unit "$u" 2>/dev/null
        done
    else
        add_runscript
    fi
}

help() {
    echo "Adds the NeoOS 9 Plymouth boot screen (and Plymouth, if its own hook is broken)."
}
HOOK
        mkdir -p /etc/initcpio/hooks
        cat > "/etc/initcpio/hooks/$HOOK" <<'RUN'
#!/usr/bin/ash
# Starts Plymouth early in boot (used only when Plymouth's own hook is broken).

run_earlyhook() {
    mkdir -p /run/plymouth
    udevadm trigger --action=add --attr-match=class=0x030000 >/dev/null 2>&1
    udevadm trigger --action=add --subsystem-match=graphics --subsystem-match=drm --subsystem-match=tty >/dev/null 2>&1
    udevadm settle --timeout=30 >/dev/null 2>&1
    plymouthd --mode=boot --pid-file=/run/plymouth/pid --attach-to-session
    plymouth show-splash
}

run_latehook() {
    plymouth --newroot=/new_root
}
RUN
        if ! grep -Eq "^HOOKS=.*[( ]$HOOK[ )]" "$HOOKS_FILE"; then
            sed -i -E "/^HOOKS=/ s/([( ])plymouth([ )])/\1plymouth $HOOK\2/" "$HOOKS_FILE"
        fi
        # Plymouth's own hook broken (no build function: mkinitcpio then
        # fails)? Ours does its job: take Plymouth's out.
        if ! bash -c 'for f in /etc/initcpio/install/plymouth /usr/lib/initcpio/install/plymouth; do [ -f "$f" ] && (. "$f" >/dev/null 2>&1; declare -F build >/dev/null) && exit 0; done; exit 1'; then
            echo "Plymouth's own mkinitcpio hook is missing or broken; NeoOS's hook takes its place."
            sed -i -E '/^HOOKS=/ s/([( ])plymouth ([^)]*)/\1\2/; /^HOOKS=/ s/ plymouth\)/)/' "$HOOKS_FILE"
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
    # Limine's entry tool (CachyOS and others write limine.conf from this)
    if [ -f /etc/default/limine ] && grep -q '^[[:space:]]*KERNEL_CMDLINE' /etc/default/limine; then
        ALL=$(grep '^[[:space:]]*KERNEL_CMDLINE' /etc/default/limine | cut -d= -f2- | tr '\n' ' ')
        ADD=""
        for w in $OPTS; do has_opt "$ALL $ADD" "$w" || ADD="$ADD $w"; done
        [ -n "$ADD" ] && printf 'KERNEL_CMDLINE[default]+="%s"\n' "$ADD" >> /etc/default/limine
        echo "/etc/default/limine: $(grep '^[[:space:]]*KERNEL_CMDLINE' /etc/default/limine | tr '\n' ' ')"
        CMDLINE_SET=1
    fi
    # sdboot-manage (EndeavourOS, CachyOS with systemd-boot)
    if [ -f /etc/sdboot-manage.conf ] && grep -q '^LINUX_OPTIONS=' /etc/sdboot-manage.conf; then
        for w in $OPTS; do
            has_opt "$(grep '^LINUX_OPTIONS=' /etc/sdboot-manage.conf | cut -d= -f2-)" "$w" ||
                sed -i -E "s/^(LINUX_OPTIONS=[\"'])(.*)([\"'])\$/\\1\\2 $w\\3/; s/^(LINUX_OPTIONS=[\"']) /\\1/" /etc/sdboot-manage.conf
        done
        echo "sdboot-manage: $(grep '^LINUX_OPTIONS=' /etc/sdboot-manage.conf)"
        CMDLINE_SET=1
    fi
    if [ "$CMDLINE_SET" = 0 ]; then
        echo "(Couldn't find your boot loader's settings: add \"$OPTS\" to the kernel options yourself.)"
    fi

    # 5. Let Plymouth quit before the login screen starts, the system's normal
    # order. (An older version kept it up into SDDM's start, which left some
    # computers on a black screen instead of the login screen: undo that.)
    if [ -f "$SDDM_DROPIN" ]; then
        rm -f "$SDDM_DROPIN"
        rmdir "$(dirname "$SDDM_DROPIN")" 2>/dev/null || true
        systemctl daemon-reload 2>/dev/null || true
        echo "Removed $SDDM_DROPIN."
    fi
    # Unified kernel images with a splash picture (Arch's default preset
    # shows the Arch logo) show it before the boot screen: drop it.
    for p in /etc/mkinitcpio.d/*.preset; do
        [ -f "$p" ] || continue
        if grep -Eq '^[^#]*--splash' "$p"; then
            sed -i -E '/^[[:space:]]*#/! s#[[:space:]]*--splash[[:space:]=]+[^[:space:]"'"'"']+##' "$p"
            echo "Took the splash picture out of $p: $(grep -E '_options=' "$p" | grep -v '^#' | tr '\n' ' ')"
        fi
    done

    # 6. Rebuild the initramfs so the theme is in it, and check it is.
    rebuild_initramfs
    if command -v lsinitcpio >/dev/null 2>&1; then
        IMAGES=$(initramfs_images)
        [ -n "$IMAGES" ] || IMAGES=$(ls /boot/initramfs-*.img 2>/dev/null | grep -v fallback)
        echo "$IMAGES" | while IFS= read -r img; do
            [ -n "$img" ] || continue
            if [ ! -f "$img" ]; then
                echo "($img isn't there.)"
                continue
            fi
            LIST=$(lsinitcpio "$img" 2>/dev/null)
            if [ -z "$LIST" ]; then
                echo "(Couldn't look inside $img.)"
            elif echo "$LIST" | grep -q 'plymouth/themes/neoos9/neoos9.script'; then
                echo "$img has the NeoOS boot screen."
            else
                fail "The NeoOS boot screen isn't in $img (see $LOG)."
            fi
        done || exit 1
    elif command -v lsinitrd >/dev/null 2>&1; then
        lsinitrd 2>/dev/null | grep -q 'plymouth/themes/neoos9' || echo "(Couldn't find the NeoOS theme in the current initramfs.)"
    fi
    echo "Kernel options now: $(cat /proc/cmdline)"
    echo "(The options take effect at the next start.)"
    echo "The NeoOS boot screen will appear the next time you restart."
}

if [ "$NEOOS9" = --remove ]; then
    remove > "$LOG" 2>&1
else
    main > "$LOG" 2>&1
fi
STATUS=$?
cat "$LOG"
if [ "$STATUS" != 0 ]; then
    # The last lines on standard error too, for Software Update's dialog.
    grep -v '^ ' "$LOG" | tail -n 1 >&2
fi
exit "$STATUS"
