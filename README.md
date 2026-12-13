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
| **Seeker** | The desktop and file browser: disks, Home, Applications and the Trash on the desktop; spatial folder windows; icon and list views with disclosure triangles; drag and drop to move, copy (hold Alt) or trash; Get Info; Find; Empty Trash, Put Away and Eject |
| **Apps** | Scribe (text editor with any font size and a live Markdown preview), Calculator, Note Pad, Stickies, Puzzle, Key Caps, Alarm Clock, Launcher, System Profiler, About This Computer |
| **Control Panels** | Appearance (accent and highlight colours, desktop patterns and pictures, sounds, window options, interface size), Control Strip, Date & Time, General Controls, Keyboard, Mouse, Monitors, Sound, Energy Saver, Startup Items, Network, NeoOS Menu Options |
| **GTK theme** | Makes GTK 3/4 apps match (themes/NeoOS9) |

Your installed applications (from their `.desktop` files, including Flatpak
and Snap) appear in the NeoOS menu and in the Applications folder.

## Install

You need Rust (`cargo`) and an X11 session. The only runtime tools are
optional: `xrandr`, `xset`, `pactl` or `amixer`, and `loginctl` for power
actions.

```sh
./install.sh                         # installs into /usr/local
PREFIX=$HOME/.local ./install.sh     # or just for you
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

**System tray:** NeoOS is an XEmbed system tray, the kind most Linux
applications fall back to when no StatusNotifier host is running (as in a
NeoOS session). Tray icons sit at the end of the Control Strip, or beside the
clock if the strip is hidden or you choose so in Control Strip settings.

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
* `crates/neoos9`: one program holding the session, window manager, menu bar, Seeker, apps and control panels

## Licence

GPL-3.0-or-later. See LICENSE.
