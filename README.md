# NeoOS 9

A complete desktop environment for Linux in the style of the classic
Platinum interface (Mac OS 8/9), written in Rust. It runs on any
distribution with an X11 server: it is a desktop, not an operating system.

NeoOS 9 is a Rust re-imagining of [ZacOS 9](https://github.com/chromasystemprofessional/Zac-OS-9)
and borrows its fonts, icons, patterns, sounds and GTK theme (all GPL-3.0).

## What's included

| Part | What it does |
| --- | --- |
| **Window manager** | Platinum window frames with close, zoom and collapse boxes, the grow box, title-bar double-click to collapse, application layers, floating windows, Alt-Tab, and full EWMH support so ordinary Linux apps behave |
| **Menu bar** | The NeoOS menu (Applications ▸ every installed app sorted into folders, Control Panels, Recent Applications, accessories), each app's own menus, the clock, the system tray, and the Application menu (Hide, Hide Others, Show All, switch apps) |
| **Control Strip** | The strip of quick settings along the bottom of the screen: sound volume, media player, monitor resolution, network, battery and energy. Click its tab to tuck it away; drag the tab to move it or flip it to the other side. Your apps' tray icons appear at its end |
| **Seeker** | The desktop and file browser: disks, Home, Applications and the Trash on the desktop; spatial folder windows; icon and list views with disclosure triangles; drag and drop to move, copy (hold Alt) or trash; Get Info (including *Allow running as a program* for AppImages and binaries); Find; Empty Trash, Put Away and Eject. USB drives show on the desktop greyed out before they are mounted: open one to mount it. Eject unmounts a disk (it stays, greyed, until you unplug it); Eject a greyed disk to power it off. General Controls can gather external disks into an *External Disks* folder on the desktop. *Snap to Grid* (right-click the desktop or a window, or the View menu) keeps icons on the grid, and desktop icons follow resolution changes. *Open as Administrator…* (right-click a folder) asks for your password and opens it in a Seeker running as root. Spring-loaded folders open as you rest a drag on them (and close again after the drop), and folder windows zoom open from their icons |
| **Apps** | Voyager (a web browser in the style of the late-90s browsers, with WebKit underneath), Media Player (pictures, movies and music, with the classic movie controller), Terminal (in Platinum colours, with scrollback, mouse support and a Dark scheme), Scribe (text editor with any font size and a live Markdown preview), Sherlock (find files by name or contents, or search the web), Software Catalog (install apps from Flathub), Calendar (events and reminders, stored as .ics), Archive Utility (expand and compress zip, tar, 7z…), Disk Utility (mount, eject, check and erase disks), Calculator, Note Pad, Stickies, Puzzle, Key Caps, Alarm Clock, Launcher, System Profiler, About This Computer |
| **Finding things** | Quick Find (Super+Space) for apps, control panels, files and sums; Quick Look (Space in Seeker) to preview pictures, movies, PDFs, text and folders |
| **Dark mode** | Graphite Night, a dark Platinum (Appearance ▸ Appearance) |
| **Fonts** | Platinum bitmap system fonts; Appearance ▸ Fonts sets which sizes of outline fonts are smoothed (or none, for crisp 1999 text) |
| **Boot screen** | A Plymouth theme with the Platinum "Welcome to NeoOS" box and its progress bar, leading straight into the startup screen. The installer (and the first update that has it) offers to set it up: it installs Plymouth, adds its initramfs hook and the `splash` kernel option (GRUB, systemd-boot, Limine, rEFInd, kernel-install), and rebuilds the initramfs (`session/boot-screen.sh`; `./install.sh --boot-screen` / `--no-boot-screen`) |
| **Control Panels** | Appearance (accent and highlight colours, fonts, desktop patterns and pictures, sounds, window options, interface size), Control Strip, Date & Time, General Controls, Keyboard, Mouse, Monitors, Sound, Energy Saver, Startup Items, Network, NeoOS Menu Options, Default Apps |
| **GTK theme** | Makes GTK 3/4 apps match (themes/NeoOS9) |

Your installed applications (from their `.desktop` files, including Flatpak
and Snap) appear in the NeoOS menu and in the Applications folder.

## Install

The easy way is the graphical installer, a Mac OS 9 style window that runs
in whatever desktop you use now:

```sh
cargo run --release -p neoos9-installer
```

It explains what will be installed and lets you pick the options. It asks
for your password in a Platinum dialog, then builds and installs with a
progress bar; the full output is under **Show Details**. If NeoOS 9 is
already installed it sends you to Software Update instead (pass
`--reinstall` to install anyway). Run on its own, outside the repository, it
downloads NeoOS from GitHub first.

Or use the script directly. You need Rust (`cargo`) and an X11 session. The only runtime tools are
optional: `xrandr`, `xset`, `pactl` or `amixer`, `loginctl` for power
actions, `ffmpeg` (with `ffprobe`) for the Media Player's movies and music,
`udisksctl` (udisks2) or `gio` to mount drives, and `sudo` for Open as
Administrator. Voyager's web view (`neoos9-webview`) needs WebKitGTK: the
webkit2gtk 4.1 development package to build it (install.sh skips it, and
only it, when that's missing).

```sh
./install.sh                         # installs into /usr/local
./install.sh --user                  # or just for you (~/.local)
./install.sh -u                      # update: git pull, rebuild, install, restart the desktop
./install.sh -h                      # all the options
```

Then log out and choose **NeoOS 9** on the login screen. If you use
`startx`, put `exec neoos9 session` in `~/.xinitrc`.

To try it in a window without logging out (needs Xephyr):

```sh
./run-nested.sh 1280x800
```

## Using it

* **⌘ is Ctrl** (or the Super key): ⌘N, ⌘O, ⌘W, ⌘Q and so on work everywhere.
* Right-click or Control-click shows contextual menus.
* Double-click a title bar to collapse a window; Alt-click the collapse box to collapse them all.
* Every program can be started directly: `neoos9 scribe file.txt`,
  `neoos9 panel appearance`, `neoos9 open ~/Documents`. Run `neoos9` for the list.

* In Scribe, ⌘+ and ⌘- (or ⌘ and the scroll wheel) change the text size. The
  Markdown menu formats text (⌘B, ⌘I, ⌘K, headings, lists, tables) and ⌘P
  shows a live preview beside the text. `.md` files open with the preview.

**Default apps:** the Default Apps control panel picks the web browser,
email, terminal, file browser, text editor, picture viewer, video player and
music player. Each starts as NeoOS's own app; choose *System Default* or any
installed app instead. Other programs follow these choices while you use
NeoOS: it writes `~/.config/neoos9-mimeapps.list` (read only on the NeoOS
desktop) and hidden `neoos9-*.desktop` entries in
`~/.local/share/applications`.

**Voyager:** `neoos9 browser [url]`. Type an address or words to search
for in the Location field (⌘L). Back ⌘[, Forward ⌘], Reload ⌘R, Find ⌘F,
Bookmarks ⌘D and the Bookmarks button, text size ⌘+ / ⌘-. Preferences (⌘,)
set the home page, search engine (DuckDuckGo, Google, Bing, Startpage,
Ecosia), downloads folder and JavaScript, clear cookies and history, and
manage extensions. Window ▸ Downloads (⌘J) shows progress, Cancel, Open
and Show. Cookies are kept in ~/.local/share/neoos9/web. The page is
WebKitGTK running in a helper process that docks into the window (XEmbed).

Extensions: on a Chrome Web Store extension page, click Install Extension
in the Location bar (needs `curl` and `unzip`), or add an unpacked folder
or a .crx/.zip in Preferences. Enabled extensions get a button beside the
Location field: click it for the extension's menu, floating under the
button as in Chrome; right-click it for Options and Manage Extensions.
Voyager runs Chrome extensions itself, since WebKitGTK has no extension
support. Their files are served at chrome-extension://ID/. Each
extension's background (MV2 page or scripts, MV3 service worker) runs in
a hidden `neoos9-webview --exthost` process. Its content scripts run in a
script world of its own in every page. The browser routes messages
between all of them (runtime.sendMessage/connect, tabs.sendMessage).
It also answers the rest of the API: storage (local/sync/session,
onChanged), tabs and windows (with real tab info and events),
scripting/executeScript/insertCSS, registered content scripts,
webNavigation events, the toolbar button (badge, popup, onClicked),
alarms, i18n and options pages. declarativeNetRequest rules (static
rulesets, dynamic and session rules) are converted to WebKit content
filters, compiled once into ~/.cache/neoos9/web/filters. The first
compile of a big list like uBlock Origin Lite's takes a minute or two.
Not available: webRequest blocking (MV2 ad blockers like full uBlock
Origin), native messaging and tab capture. Extension data lives in
~/.local/share/neoos9/web/extdata. Run Voyager with NEOOS9_DEBUG=1 to see
the extension traffic.

**File chooser:** every Open/Save dialog in NeoOS is a Seeker-style
chooser with Places, a sortable list, a preview pane (pictures are shown,
with their whole name, kind, size and date) and help balloons with the
full name when you point at a file. Voyager uses it for upload buttons.
Other programs get it through xdg-desktop-portal: `install.sh` registers
the `neoos9.portal` backend, and the session points the NeoOS9 desktop's
FileChooser at it (~/.config/xdg-desktop-portal/neoos9-portals.conf).
It also sets GTK_USE_PORTAL=1 so GTK 3 programs and Firefox use it.
`neoos9 choose [--save NAME] [--folder] [--multiple] [--filter
"Name|*.png;*.jpg"]` shows it from scripts and prints the chosen paths.

**Screenshots:** press Super+Shift+S, then drag across part of the screen
(or click a window to take just that window; Escape cancels). The picture
is saved as a PNG in Pictures/Screenshots (change the folder in General
Controls), copied to the clipboard, and a notification lets you open it or
show its folder. `neoos9 screenshot --full` takes the whole screen.

**Notifications:** the session runs `neoos9 notifyd`, a freedesktop
notification server, so notifications from any program (notify-send,
browsers, chat apps…) appear as small Platinum windows in the top-right
corner, with their action buttons. They go away after a few seconds, but
not while the pointer is over them. If another notification server is
already running, NeoOS leaves it alone.

**Open as Administrator:** the admin Seeker is a separate root process
with its own settings (a copy of yours), so it never leaves root-owned
files in your home. Anything you open from it also runs as root.

**Media Player:** `neoos9 media file`. For movies, Space plays and pauses,
← and → step, ↑ and ↓ change the volume and ⌘F goes full screen. For pictures,
the arrow keys go through the folder and the Picture menu zooms, rotates and
sets the desktop picture. Animated GIFs loop.

**Terminal:** `neoos9 terminal [dir] [-e command]`. Ctrl keys go to the shell,
so the Terminal's own shortcuts are ⇧⌘ (⇧⌘C copy, ⇧⌘V paste, ⇧⌘N new window).
Ctrl+= and Ctrl+- change the text size; Shift+Page Up/Down scroll back.
To start something other than your login shell (zsh, fish, `tmux new -A`…),
set the startup command in the Default Apps panel (or View ▸ Startup Command & Font…).
The same panel picks the Terminal's font: the NeoOS font (the default), the
system monospace font, or any installed font. Letters of proportional fonts
are centred in their cells and the few wide ones squeezed to fit.

**System tray:** NeoOS shows both kinds of Linux tray icon: the
DBus StatusNotifierItem / AppIndicator protocol (used by Discord, Steam,
Telegram, blueman, KDE and Electron apps) and the older XEmbed tray. Click an
icon to open the app or its menu, right-click for its menu, scroll over it to
scroll. Tray icons sit at the end of the Control Strip, or beside the clock if
the strip is hidden or you choose so in Control Strip settings.

**Sizes and layering:** the Control Strip comes in three sizes and can sit in
front of windows, behind them, or hide while a window covers it (touch the
screen's edge beside it to bring it back): right-click the strip or use the
Control Strip panel. The menu bar has its own Small / Medium / Large setting in
General Controls. The Sound panel has a separate volume for interface sounds.
Scroll bar sounds repeat while you keep scrolling and stop when you stop.

Settings live in `~/.config/neoos9/settings.conf`. Extra desktop patterns
(PNG) go in `~/.local/share/neoos9/patterns`, and extra alert sounds (WAV) in
`~/.local/share/neoos9/sounds`.

**Sounds:** menus, buttons, windows and Seeker play the Mac OS 9
"Platinum Sounds" theme track from
[EHowardHill/Mac-OS-9-Platinum-Sounds](https://github.com/EHowardHill/Mac-OS-9-Platinum-Sounds).
They are Apple's sounds, so NeoOS doesn't bundle them: `install.sh`
downloads them (or run `neoos9 get-sounds`, or click *Get Platinum Sounds*
in Appearance ▸ Sound). Turn the track or its categories off there too.

Compositors such as picom are skipped at login because their shadows fight
the Platinum look. Set `allow-compositor=1` in settings.conf to keep yours.

## Source layout

* `crates/platinum`: drawing, fonts, icons, the theme and every Platinum control
* `crates/neoui`: the toolkit (X11 windows, immediate-mode UI, menus, dialogs, drag and drop, freedesktop integration)
* `installer`: the graphical installer (`neoos9-installer`)
* `crates/neoos9`: one program holding the session, window manager, menu bar, Seeker, apps and control panels

## Licence

GPL-3.0-or-later. See LICENSE.
