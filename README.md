<div align="center">

# RustWin

### A desktop environment for Windows, written entirely in Rust.

**The look of Windows. The feel of macOS. Not a theme — a real shell that replaces `explorer.exe`.**

**Made with Rust and a lot of Direct2D. Native, fast, and it looks great.**

[![License: GPL-3.0](https://img.shields.io/badge/License-GPL--3.0-2d8cf0.svg)](LICENSE)
[![Platform: Windows 10 & 11](https://img.shields.io/badge/Windows-10%20%26%2011-0078d6.svg)](#install)
[![Built with Rust](https://img.shields.io/badge/Built%20with-Rust%20100%25-dea584.svg)](#build-from-source)
[![Version 0.11.1](https://img.shields.io/badge/version-0.11.1-22a56b.svg)](https://github.com/remdph/rustwin/releases)
[![11 languages](https://img.shields.io/badge/languages-11-8a63d2.svg)](#languages)

**🌐 [rustwin.dev](https://rustwin.dev)**

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/stage-dark.webp"><img src="docs/images/stage-light.webp" alt="Stage mode: turning it on, going from one app to another, and putting two together"></picture>

**[Stage mode](#stage-mode)** — one app in the middle, the others waiting at the side

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/tiling-dark.webp"><img src="docs/images/tiling-light.webp" alt="Tiling mode: turning it on, moving the line between two windows, taking one to another place and opening one more"></picture>

**[Tiling mode](#tiling-mode)** — every window in its place, and none over another

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/spaces-dark.webp"><img src="docs/images/spaces-light.webp" alt="The overview: every window at once, and one of them dragged into another desktop"></picture>

**[The overview](#spaces--windows)** — every window and every desktop, one drag away

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/dock-dark.webp"><img src="docs/images/dock-light.webp" alt="Dragging two applications from the launcher to the Dock, which opens a gap for each one"></picture>

**[The launcher and the Dock](#search--ai)** — take an app and leave it where you want it

</div>

---

RustWin is a complete graphical shell for Windows. It shuts down the Windows desktop (`explorer.exe`) and takes its place: it paints your wallpaper and icons, a macOS-style **menu bar** along the top and a floating **Dock** along the bottom, and it brings its own file manager, terminal, settings, screenshot tool, notes, calculator, camera, resource monitor, PDF viewer, window switcher, virtual desktops and search — each a separate native executable, all sharing one Direct2D rendering core.

Nothing here is a web view or an Electron wrapper. Every pixel is drawn in Rust with Direct2D, and on Windows 11 every window uses the real acrylic material. Everything that stays running — desktop, Dock, spaces, search, keyboard and agents — takes about 150 MB of private memory in total (measured on one Windows 11 PC with a 4K screen). You keep Windows' colours, fonts and translucency; you gain the Dock, the spaces, the keyboard model and the polish of a Mac.

> **Status: 0.11.1, an early public release.** See the [changelog](CHANGELOG.md). It runs as a daily desktop on Windows 11 and Windows 10 22H2. See [Install](#install) for what SmartScreen and antivirus may say.

<div align="center">

![RustWin in dark mode: Files, Monitor and Terminal, with the status bar and the Dock](docs/images/hero-dark.webp)
![The same desktop in light mode](docs/images/hero-light.webp)

</div>

## Table of contents

- [Highlights](#highlights)
- [Install](#install)
- [The applications](#the-applications)
- [Search & AI](#search--ai) · [Terminal](#terminal) · [Spaces & windows](#spaces--windows) · [Stage mode](#stage-mode) · [Tiling mode](#tiling-mode) · [Keyboard](#keyboard) · [Capture](#capture) · [Monitor](#monitor) · [Preview](#preview) · [Notes](#notes) · [Calculator & Camera](#calculator--camera) · [Store](#store) · [Panels](#status-bar-panels) · [Settings](#settings)
- [Languages](#languages)
- [Themes](#themes)
- [Build from source](#build-from-source)
- [How the shell switch works](#how-the-shell-switch-works)
- [Known limitations](#known-limitations)
- [Automatic updates](#automatic-updates)
- [Data & privacy](#data--privacy)
- [License & third-party software](#license--third-party-software)

## Highlights

| | |
| --- | --- |
| 🦀 **100% Rust, 0% web.** Direct2D rendering, native Win32 windows, real DWM acrylic. No Electron, no Chromium, no WebView. | 🪟 **Keeps the Windows look.** Your accent colour, Segoe UI, light/dark mode and transparency — RustWin follows them, and switching a RustWin theme switches Windows too. |
| 🍎 **macOS where it matters.** A top menu bar, a floating Dock with window previews, Mission-Control spaces, **stage mode**, `Cmd`-key shortcuts, Spotlight-style search and Quick Look. | 🔌 **Drop-in, reversible.** One installer, no admin required. Switch back to the Windows desktop any time with `Ctrl+Alt+Shift+V`. Uninstall restores Explorer and keeps your settings. |
| ⌨️ **A keyboard that travels.** Turn a Windows keyboard into a Mac layout (`Alt`→`Cmd`), or plug in a real Apple keyboard and pick its layout. Per-device, with the full macOS shortcut set. | 🤖 **AI built in.** Press `Tab` in search to hand a task to Claude Code, Codex, Gemini or Antigravity. It runs in the background; click it to keep chatting. |
| 🎨 **12 themes, fully editable.** Six dark, six light — each a JSON file with more than 150 options for colours, sizes, spacing, fonts and translucency. | 🛡️ **Built to survive.** A watchdog restarts the desktop if it crashes and falls back to Explorer. Installers can't kill it. If all else fails, one Task Manager command brings Explorer back. |
| 🌍 **Eleven languages.** RustWin starts in the language of your Windows, and one option changes it in every application. [See them all](#languages). | 🧩 **Its own applications.** Files, Terminal, Monitor, Capture, Preview, Notes, Calculator, Camera and a Store, all with the same look. |

## Install

1. Download **[`RustWinSetup.exe`](https://github.com/remdph/rustwin/releases/latest/download/RustWinSetup.exe)**. It is about a megabyte, and always brings the latest version.
2. Run it. A small progress bar appears; when it finishes, RustWin is already your desktop. **No administrator is required.**

To install without a connection, take `RustWin-<version>-setup.exe` from the [releases](https://github.com/remdph/rustwin/releases): it has everything inside.

RustWin installs into your own user folder (`%LOCALAPPDATA%\Programs\RustWin`). It needs **Windows 11**, or **Windows 10 version 2004 or newer** (tested on 22H2).

> [!IMPORTANT]
> **Windows does not know RustWin yet.** Two things follow from that:
> - **SmartScreen** may show *"Windows protected your PC"* when you run the installer. Click **More info → Run anyway**. This is expected for a new program. `RustWinSetup.exe` is the same file in every version, so the warning should go away as more people use it.
> - **Windows Security (Defender)** can mistake a new program that becomes your shell for a threat. The installer does not touch any security setting. If something gets quarantined, you can review it and restore it in *Windows Security → Virus & threat protection → Protection history*.
>
> GitHub shows the SHA-256 of every file next to it. You can also [build it yourself](#build-from-source) from this source.

**The first time RustWin starts**, it shows its [terms of use](TERMS.md): it comes as it is, without any warranty. Until you accept them nothing changes, and Windows keeps its own desktop. Then a short welcome walks you through choosing a theme and learning the desktop:

<div align="center">

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/intro-dark.webp"><img src="docs/images/intro-light.webp" alt="The four-page welcome tour, starting with the theme picker"></picture>

</div>

**Updating** — RustWin [does it on its own](#automatic-updates). You can also run `RustWinSetup.exe` again, even while RustWin is running: it downloads only what changed, and repairs what is missing. **Uninstalling** — Windows Settings → *Installed apps*, or Control Panel → *Programs and Features*. Your configuration and themes are kept.

## The applications

Each component is a standalone executable in its own folder. They all live in the same directory and find each other there.

| Application | Executable | What it does | Status |
| --- | --- | --- | --- |
| [**Desktop**](rustwin-desktop/) | `rustwin-desktop.exe` | Wallpaper, icons, the top status bar, and the switch between RustWin and Explorer | ✅ Ready |
| [**Dock**](rustwin-dock/) | `rustwin-dock.exe` | Application dock with live window previews, floating or as wide as the screen | ✅ Ready |
| [**Files**](rustwin-files/) | `rustwin-files.exe` | Tabbed file manager with your native right-click menu | ✅ Ready |
| [**Settings**](rustwin-settings/) | `rustwin-settings.exe` | RustWin's options **and** a native Windows Settings built on the Win32 APIs | ✅ Ready |
| [**Search**](rustwin-search/) | `rustwin-search.exe` | Files + apps search, the launcher, and the way into the AI agents | ✅ Ready |
| [**Terminal**](rustwin-terminal/) | `rustwin-terminal.exe` | A modern terminal: PowerShell underneath, a Linux look on top | ✅ Ready |
| [**Monitor**](rustwin-monitor/) | `rustwin-monitor.exe` | CPU, GPU, memory, disk, temperatures and processes | ✅ Ready |
| [**Capture**](rustwin-capture/) | `rustwin-capture.exe` | Flameshot-style screenshots to annotate, plus MP4 video | ✅ Ready |
| [**Game Bar**](rustwin-game/) | `rustwin-game.exe` | Over your game: frames, temperatures, performance modes, music and volume, captures, instant replay and your last games | ✅ Ready |
| [**Spaces**](rustwin-spaces/) | `rustwin-spaces.exe` | Virtual desktops, an overview of everything open, stage mode, tiling mode and places for windows | ✅ Ready |
| [**Preview**](rustwin-preview/) | `rustwin-preview.exe` | PDFs and images — view, annotate, sign; Quick Look with the spacebar | ✅ Ready |
| [**Notes**](rustwin-notes/) | `rustwin-notes.exe` | Notes with folders, tags, checklists, tables, pictures and a password | ✅ Ready |
| [**Calculator**](rustwin-calculator/) | `rustwin-calculator.exe` | Standard, scientific, programmer, graphs, dates, currencies and units | ✅ Ready |
| [**Camera**](rustwin-camera/) | `rustwin-camera.exe` | Photos, videos and QR codes | ✅ Ready |
| [**Store**](rustwin-store/) | `rustwin-store.exe` | Find, install and update the apps of the Microsoft Store, without Explorer | ✅ Ready |
| [**Intelligence**](rustwin-intelligence/) | `rustwin-intelligence.exe` | AI agents running in the background | ✅ Ready |
| [**Control**](rustwin-control/) | `rustwin-control.exe` | Control centre | 🔜 Planned |
| [**Flow**](rustwin-flow/) | `rustwin-flow.exe` | Desktop automation | 🔜 Planned |

[`rustwin-keyboard`](rustwin-keyboard/) holds the keyboard shortcuts and layouts (it listens in its own process, `rustwin-keys.exe`). [`rustwin-launcher`](rustwin-launcher/) is the small program that people download, and [`rustwin-setup`](rustwin-setup/) the installer that it opens. [`rustwin-core`](rustwin-core/) is the shared library every component is built on — themes, config, Direct2D rendering, the acrylic material, menus and inter-process messaging.

### Everyday shortcuts

| Action | How |
| --- | --- |
| Switch between RustWin and Explorer | `Ctrl+Alt+Shift+V`, right-click the desktop, or Settings → System |
| Return to RustWin from Explorer | The RustWin icon in the system tray |
| Search | `Win+Space` |
| Launcher (all apps) | The `Windows` key, or its Dock icon |
| System menu | Click the logo (optionally bound to the `Windows` key) |
| Run / Files / Terminal | `Win+R` / `Win+E` / `Ctrl+Alt+T` |
| Capture a region / the whole screen | `Win+Shift+S` or `PrintScreen` / `Win+PrintScreen` |
| Record the screen / stop | `Win+Shift+R` / again, or its bar indicator |
| Game bar / picture / record / keep the last seconds | `Win+G` / `Win+Alt+PrtScn` / `Win+Alt+R` / `Win+Alt+G` |
| Switch apps / windows of one app, or of the set in stage mode | `Alt+Tab` / `Alt` + the key above `Tab` |

**Every one of these can be changed**, and so can those of each application: *Settings → Keyboard shortcuts*. Click on one and press the new keys.

With several monitors, `Alt+Tab` is seen on all of them, or only on the one where the pointer is: *Settings → System*.

The system menu mirrors the macOS Apple menu: *About This PC, System Settings, Store, Resource Monitor, Recent Items, Force Quit, Sleep, Restart, Shut Down, Lock Screen, Log Out*.

### Files, with your own right-click menu

Tabs, thumbnails, list and icon views, search as you type, and the spacebar for Quick Look. Each place keeps its own view, and `Ctrl` with the wheel changes the size. Everything is in a single line: the arrows, a short path that turns into a box when you click on it, the actions and the search. Drag a folder between two others in the sidebar to pin it there, or use *Pin to the sidebar* in its menu. The right-click menu is drawn by RustWin but filled by Windows: the entries your programs add are there too, in the same style as the rest of the desktop.

<div align="center">

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/files-dark.webp"><img src="docs/images/files-light.webp" alt="Files: from a list to large pictures, and a look at one with the spacebar"></picture>

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/context-menu-dark.webp"><img src="docs/images/context-menu-light.webp" alt="The right-click menu in RustWin Files, with the entries of the installed programs"></picture>

</div>

## Search & AI

`Win+Space` opens a Spotlight-style box that searches apps, files and settings at once: type *dock size* or *resolution* and it opens Settings right there. It also does maths (`15% of 85`), converts units (`5 miles in km`), and offers to search the web or hand the task to an AI agent. The launcher view (`Windows` key) follows macOS: suggested apps on top, categories, and type-to-filter. RustWin's own apps get their own first category.

<div align="center">

**To keep an app in the Dock, drag its icon there** from the launcher or from the results of a search: the Dock opens a gap where it will go.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/search-dark.webp"><img src="docs/images/search-light.webp" alt="Searching files and settings, a percentage and a conversion of units in the same box"></picture>

</div>

**AI mode** (`Tab` in search) hands your question or task to the first installed agent it finds — **Claude Code, Codex, Gemini CLI or Antigravity (`agy`)** — and runs it in the background. The answer appears right in the search box; running tasks sit below it with their status. Click one to open its conversation, read it, or give more instructions. Closing search doesn't stop the agent. In **Settings → Intelligence** you choose the agent, account, model, effort, working folder and permissions — by default it can do anything that doesn't need an administrator, and only asks for elevation.

## Terminal

A minimalist terminal with no menus and no status bar: **PowerShell underneath, a Linux look on top.** The prompt shows `user@host:~$` with the git branch; `ls`, `grep`, `sed`, `nano`, `vim` and friends work, and `apt` maps to winget. It opens WSL, Git Bash and cmd too. You can start typing the moment the window opens, and `Tab` completes the suggestion from your history. Pasting a picture writes the path of a temporary copy, so Claude Code and others attach it. Transparency, tabs, split panes, search, clickable links, and a command palette (`Ctrl+Shift+P`) with twelve live-preview colour schemes.

<div align="center">

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/terminal-dark.webp"><img src="docs/images/terminal-light.webp" alt="RustWin Terminal: Linux commands and the window split in three"></picture>

</div>

| Action | Shortcut |
| --- | --- |
| Command palette | `Ctrl+Shift+P` |
| New tab / next tab | `Ctrl+Shift+T` / `Ctrl+Tab` |
| Split right / down / close pane | `Ctrl+Shift+D` / `Ctrl+Shift+E` / `Ctrl+Shift+W` |
| Find / clear | `Ctrl+Shift+F` / `Ctrl+Shift+K` |
| Previous / next command | `Ctrl+↑` / `Ctrl+↓` |

A dot beside each command shows whether it succeeded. With macOS shortcuts, `Cmd` replaces `Ctrl+Shift` and `Ctrl` is left free for the shell.

## Spaces & windows

RustWin brings its own **virtual desktops and Mission Control** — Windows' own belong to Explorer. Open the overview on all your monitors at once, create and remove spaces, and **drag a window onto a small desktop**: it shrinks and glides into place, exactly like macOS. While you drag a window you can also hold it at the side of the screen to go with it to the next desktop, or take it to the top, where the row of desktops comes down for you to choose one. The mouse alone brings it too, at the very top, where the status bar is empty. The whole desktop — wallpaper, icons and windows — slides as one when you switch.

| Action | Windows shortcuts | macOS shortcuts |
| --- | --- | --- |
| Overview of all windows & desktops | `Win+Tab` | `Ctrl+↑` |
| Move to the next / previous space | `Ctrl+Win+←/→` | `Cmd+Shift+←/→`, or `Ctrl+←/→` |
| Jump to one of the first six | `Ctrl+Win+1…6` | `Cmd+1…6` |
| Send the window to the next space | `Ctrl+Win+Alt+←/→`, or hold it at the edge | hold it at the edge |
| Tile to half / quarter / fill | `Ctrl+Alt+←→` / `+↑↓` / `+Enter` | `Ctrl+Option+…` |

Drag a window to a side (half), a corner (quarter), the bottom (a third) or the very top (full screen); near the top centre, seven layouts appear to choose from. **Clicking a Dock icon brings its window to the front, or shows a thumbnail of each one if the app has several.**

<div align="center">

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/peek-dark.webp"><img src="docs/images/peek-light.webp" alt="The thumbnails of the windows of an app, over its Dock icon"></picture>

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/switcher-dark.webp"><img src="docs/images/switcher-light.webp" alt="Going from one application to another with Alt+Tab"></picture>

</div>

With several monitors, the Dock goes to the one where the pointer is, and the overview is on all of them. Scrolling a window in one does not move the game that fills another: it gets the front back when the pointer returns to it.

A thin transparent strip in the corner of the screen hides every window to show the desktop, and brings them back.

### Stage mode

One app in the middle, and the others at the left as small live windows, like the Stage Manager of macOS. **Click one to swap it in; drag it to the middle, or `Shift`+click it, to use both together**; from then on they come and go as one. **Drag a window to the side and it shrinks into one of them**: leave it between two, or on one to put both together. **Press the mouse wheel on one to close it** without bringing it. Click the wallpaper to see the desktop: its icons slide in from their side of the screen, and out again when a window comes back.

A maximized window takes the whole screen, and the others hide. Move the mouse to the left edge to see them: they come over the window, and go when the mouse leaves. If you would rather have the window shrink to make room for them, turn that off in *Settings → Desktops and windows* or in the menu of its icon.

Turn it on with its icon in the status bar, in *Settings → Desktops and windows*, or with the keys you choose for it.

### Tiling mode

Windows share the screen on their own and none covers another, as in Hyprland and [Omarchy](https://omarchy.org), with the movement of the rest of RustWin. Each window that opens takes half of the place of the one in use, and gives it back when it closes. It takes the place of stage mode: only one of them is on at a time.

Every desktop can be in **tiles**, on a **tape** of columns that moves to where you are, or with **free** windows; its icon in the status bar goes from one to the next. With more than four windows, the last four used stay and the rest go to the next desktops. Windows in a tile are neither minimized nor maximized, so they lose those two buttons until you leave the mode. Programs that draw their own title, such as browsers, keep them, but the window goes back to its tile.

| Action | Windows shortcuts | macOS shortcuts |
| --- | --- | --- |
| Go to the window beside | `Win+←→↑↓` | `Ctrl+Opt+←→↑↓` |
| Change places with it | `Win+Shift+←→↑↓` | `Ctrl+Opt+Shift+←→↑↓` |
| Move the dividing line | `Win+−/+`, and with `Shift` up and down | `Ctrl+Opt+−/+`, and with `Shift` |
| Side by side, or one over the other | `Win+J` | `Ctrl+Opt+J` |
| Take it out of the tiles, or put it back | `Win+T` | `Ctrl+Opt+V` |
| Whole screen / with the bar / inside its tile | `Win+F` / `Win+Alt+F` / `Win+Ctrl+F` | `Ctrl+Opt+F` / `Ctrl+Opt+Shift+F` / `Ctrl+Opt+I` |
| Small, over the others and in every desktop | `Win+O` | `Ctrl+Opt+O` |
| Tiles, free windows or tape | `Win+Y` | `Ctrl+Opt+L` |
| Group of windows in one tile / next one | `Win+Shift+G` / `Win+Alt+Tab` | `Ctrl+Opt+G` / `Ctrl+Opt+Tab` |
| Join the group beside | `Win+Alt+←→↑↓` | `Ctrl+Opt+Cmd+←→↑↓` |
| Keep a window apart / show those kept apart | `Win+Alt+S` / `Win+S` | `Ctrl+Opt+Shift+S` / `Ctrl+Opt+S` |
| Go to a desktop / take the window there | `Win+1…0` / `Win+Shift+1…0` | `Ctrl+Opt+1…0` / `Ctrl+Opt+Shift+1…0` |
| Take it to another monitor | `Win+Ctrl+Shift+←→↑↓` | `Ctrl+Opt+Cmd+Shift+←→↑↓` |
| Move or resize with the mouse, by any part | `Win` and the left or right button | `Ctrl+Opt` and the left or right button |
| Resize with the mouse | Drag the space between two windows | The same |
| Take a window to another desktop | Drag it to the side of the screen, or to the top to choose one | The same |

There are some more, and all of them can be changed, in *Settings → Keyboard shortcuts*. The space between windows, the line around the one in use, whether the mouse is enough to go to a window and the programs that are never in tiles are in *Settings → Desktops and windows*.

## Keyboard

The language chip in the bar switches input language and layout. **Settings → Keyboard** has two independent choices:

- **System shortcuts** — Windows, macOS, or follow the keyboard. Applies to every keyboard.
- **Each connected keyboard** — RustWin detects Apple vs. Windows (you can correct it), lets you choose what the keys next to the space bar do, and sets its physical layout automatically. On a **Windows keyboard with macOS shortcuts**, the keys take a Mac's positions: `Alt` becomes `Cmd` on both sides of the space bar, and `Windows` becomes `Option` (which types what `AltGr` used to).

These are the ones it comes with. You can choose others in *Settings → Keyboard shortcuts*.

| With macOS shortcuts | |
| --- | --- |
| Copy, paste, undo… | `Cmd+C`, `Cmd+V`, `Cmd+Z` |
| Switch app / window | `Cmd+Tab` / `Cmd`+the key above `Tab` |
| Search / launcher | `Cmd+Space` / `Option+Cmd`, pressed and released |
| Close, minimise, hide, hide others | `Cmd+Q`, `Cmd+M`, `Cmd+H`, `Cmd+Opt+H` |
| Show desktop / hide the Dock | `Cmd+F3` / `Cmd+Opt+D` |
| Screenshots / screen recording | `Cmd+Shift+3/4` / `Cmd+Shift+5` |
| Resource Monitor / Lock | `Cmd+Opt+Esc` / `Ctrl+Cmd+Q` |
| Suspend / resume all key handling | `Ctrl+Opt+Cmd+P` |

## Capture

Screenshots with the toolset of Flameshot — pen, arrows, shapes, text, numbered steps, highlighter, pixelate — plus **screen recording to MP4** (region, window or full screen; system and microphone audio; pause). Compression is done on your GPU (H.264 or H.265) with a quality you pick, and ffmpeg is bundled. `Enter` copies and saves; you can also pin the shot on top or open it elsewhere.

<div align="center">

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/capture-dark.webp"><img src="docs/images/capture-light.webp" alt="Taking a part of the screen, and a box, an arrow and a text over it"></picture>

</div>

## Monitor

A live view of CPU, GPU, memory, disk and network with graphs and temperatures, and one page per resource. The process list shows **your** processes, grouped by app; *All* adds the system's. Sort by any column, search as you type, and close a process with the row's `×` (polite) or `Del` (forced, with confirmation). The CPU temperature needs HWiNFO or Core Temp open, because Windows doesn't expose it otherwise.

**Tuning** has three modes for the whole computer: *Normal*, *Performance* and *Ultra Gaming*, which puts the game and the voice chat first and, while you play, puts everything else to sleep. You decide, for each mode, what goes first, what runs, what goes slowly and what sleeps. If something goes wrong with a mode, `Record` writes a file with everything that it does, for whoever can find out why. **Startup** lists everything that starts with Windows, by each of its ways, services and drivers included, and turns it off and on. Both need an administrator's permission, which is asked for once.

Some programs listen to the mouse or to the keys, and one of those asleep would slow them down. If that happens, RustWin notices, wakes it up and leaves it awake from then on.

<div align="center">

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/monitor-dark.webp"><img src="docs/images/monitor-light.webp" alt="Monitor: the live graphs, the three modes of Tuning, and what starts with Windows"></picture>

</div>

## Preview

PDFs and images that open the way macOS Preview does: thumbnails, outline, search, loupe, and annotation — highlight, draw, add text and shapes, and **sign a PDF**. Insert, rotate, extract and reorder pages. Quick Look any file by selecting it and pressing the spacebar.

<div align="center">

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/preview-dark.webp"><img src="docs/images/preview-light.webp" alt="Preview showing a PDF with its page thumbnails"></picture>

</div>

## Notes

Works like Notes on a Mac, in a Windows window: folders, tags, a list or a gallery, and one page per note. The first line is the title and everything is saved as you write. It has titles, lists, **checklists**, tables, quotes, a highlighter, pictures and files, links between notes (`>>`), find and replace, and it works out what you write before an equals sign. Pin a note, **lock it with a password**, or export it as PDF, Markdown, HTML or text. Deleted notes wait for 30 days.

Each note is a file on your computer. Put the folder in OneDrive (*Settings → Notes*) to have them on others.

## Calculator & Camera

Those of Windows need Explorer. These don't, and whatever asks for those opens these.

**Calculator** has the standard, scientific and programmer modes with their memory and history, graphs of functions, the days between two dates, 12 kinds of units and 61 currencies.

**Camera** takes photos and records video with any camera that Windows knows: timer, zoom, guide lines, several cameras and qualities, and the brightness, focus or exposure that each one lets you change. It reads QR codes, and turns the camera off when you minimise it.

## Store

The Microsoft Store app needs Explorer, so RustWin has its own window on it: rankings and categories, search, product pages with screenshots, one-click install of free apps, and an *Updates* page for every Store app on the computer. It talks to the command-line tool that comes with the Microsoft Store of Windows, so everything comes from Microsoft, with your account. Paid apps are bought on the Store's web site.

Links to the Store (`ms-windows-store:`) opened from RustWin go there too.

## Status bar panels

Click any bar icon for a panel — no Windows applets involved:

- **Sound** — what is playing, with its cover, its buttons and a line to go to any moment of it; output and input device, per-app volume, balance, live level, mic test. The **multimedia keys** of the keyboard go to what is heard, in any program.
- **Network** — Wi-Fi connect/forget, mobile hotspot, adapter details, static or automatic IP & DNS, VPNs.
- **Bluetooth** — toggle, connected devices and their battery, pair and remove.
- **Clipboard** — the last thing you copied and twenty more before it: text, pictures and files. A click puts one back in the clipboard, with its format. It is only kept in memory, what password managers mark as private is left out, and it can be turned off in *Settings → Status bar*.
- **Battery** — charge, time left, draw, screen brightness and power mode.
- **Clock** — an analog clock, a calendar you can page through, and a world clock, with the latest **system notifications** and a *Clear all* below.

**Volume and brightness** show under the bar while they change, with their percentage and the level moving along with each press. It can be dragged there too.

**Notifications** appear at the top right for a moment, over the other windows, and stay in the clock panel. The bell in that panel turns on *Do not disturb*, and right-clicking a notification silences one program or everything for an hour. They also stay quiet while something fills the screen or is being recorded. A crossed bell in the bar shows that they are off, and a dot on the clock that there is something you haven't seen.

When there is a **new version of RustWin**, a coloured arrow appears next to the clock and takes you to the update.

<div align="center">

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/clock-dark.webp"><img src="docs/images/clock-light.webp" alt="The clock panel with calendar and notifications"></picture>
<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/clipboard-dark.webp"><img src="docs/images/clipboard-light.webp" alt="The clipboard panel: what was copied before, and a click to have it back"></picture>

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/network-dark.webp"><img src="docs/images/network-light.webp" alt="The network panel: turning the mobile hotspot on and joining another network"></picture>

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/level-dark.webp"><img src="docs/images/level-light.webp" alt="The volume and the brightness, with their percentage"></picture>

</div>

What a program opens from its tray icon goes right below it, even if the program expects a taskbar at the bottom. The small arrow at the left of the icons collapses them, and remembers its state.

## Settings

RustWin's options **and** a full Windows settings, rebuilt by RustWin on the Win32 APIs because the real Settings app needs Explorer: Windows Update, display, sound, network, Bluetooth, power, storage, date & region, apps, accounts, privacy & security, accessibility, and an *Advanced* page that opens the classic Windows dialogs. Anything that needs an administrator runs in a small separate helper.

The pages about how RustWin looks open in **Simple** mode: *Size of the Dock*, *Transparency*, *Corners* or *Size of everything* are one slider each, and move every option behind them. **Advanced** has all of the options, one by one. Both change the same things, so you can go from one to the other at any time.

<div align="center">

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/settings-dark.webp"><img src="docs/images/settings-light.webp" alt="Settings: the size of the Dock, the accent colour and the theme, with everything changing at once"></picture>

</div>

## Languages

**English · Español · Français · Italiano · Deutsch · Português · 日本語 · 简体中文 · 繁體中文 · 한국어 · Русский**

RustWin takes the language of Windows, and *Settings → System* changes it for every application. Most of the translations have not been read by a native speaker yet: each language is one text file, and [anyone can correct it](docs/languages.md).

## Themes

Twelve themes ship in the box — **six dark** (RustWin Dark, Northern Tide, Reef, Sunset, Graphite, Cocoa) and **six light** (RustWin Light, Caribbean, Sand, Coral, Lavender, Mint). Choosing one also switches Windows to light or dark, so the apps that follow Windows come along. With *"Same as Windows"*, RustWin follows Windows instead.

<div align="center">

![The twelve built-in themes](docs/images/themes.webp)

</div>

Themes are JSON files with more than 150 options — colours, icon sizes, spacing, fonts, translucency, corner radii. Create your own in Settings or any text editor; RustWin applies your edits the moment you save. See the [**theme guide**](docs/themes.md). Four wallpapers are included (Caribbean Wave, Reef, Sunset, Northern Tide), and you can add your own. Programs with animated wallpapers, such as Wallpaper Engine, find room under the icons.

## Build from source

Requires stable Rust (`x86_64-pc-windows-msvc`) and the Visual Studio Build Tools with the Windows SDK.

```powershell
cargo build --release
```

If RustWin is running, use `.\update.ps1` — Windows won't overwrite a program in use, so the script moves it aside first. To build the installer, use `.\installer.ps1` ([details](rustwin-setup/)). The executables land in `target\release` and must stay together.

To run without installing:

```powershell
.\target\release\rustwin-desktop.exe
```

| Flag | Effect |
| --- | --- |
| `--explorer` | Restore Explorer and put RustWin on standby (also a rescue if no desktop is up) |
| `--rustwin`, `--toggle` | Return to RustWin, or toggle |
| `--quit` | Restore Explorer and close RustWin |
| `--preview` | Show the desktop and bar in a window, without touching Explorer |

`--preview --theme=light` and `rustwin-dock.exe --theme=dark` show the other theme without changing Windows' setting.

## How the shell switch works

- On sign-in, Windows launches RustWin instead of Explorer via your user's `Shell` registry value — **no administrator**. RustWin also starts your startup programs (nobody else would, without Explorer) and respects the ones you disabled in Task Manager. Turn it off in Settings → System.
- If RustWin can't start, or no desktop appears within 90 seconds, Explorer comes back and Windows boots with it next time.
- If an antivirus removes that registry value, RustWin doesn't fight it — it starts *after* Explorer, as an ordinary startup program.
- Installers that ask to close programs can't close RustWin.
- A second process (`--guard`) watches the desktop: if it exits unexpectedly it reopens it, and after repeated failures it restores Explorer.
- Last resort: `Ctrl+Shift+Esc` → *Run new task* → `explorer.exe`.

**Default file explorer** — when enabled (it is by default), programs that ask Windows to open a folder use RustWin Files. It only writes to your user's registry and is undone in Settings → *Files and windows*, or with `rustwin-files.exe --unregister`. Turn it off before deleting or moving the executables.

## Known limitations

- Most Store apps (WhatsApp, Photos, Paint…) open without Explorer. The few pure-UWP ones can't — RustWin says so and offers to switch to the Windows desktop. For Calculator, Camera, Settings and the Store it has its own.
- The Xbox app and the Game Bar of Windows need Explorer. RustWin has [a game bar of its own](rustwin-game/), which the Xbox button of a controller opens, with or without a game. If you turn that off in Settings → Games, the button offers instead to switch to the Windows desktop and open Xbox there.
- On Windows 10, windows have a flat background and icons come from that system's icon font. Many of its Store apps are pure UWP and won't open without Explorer.
- Windows doesn't expose the CPU temperature; Monitor shows it when HWiNFO or Core Temp is open.
- The Start menu of Windows depends on Explorer. Notifications don't: RustWin shows them itself, without the buttons some of them carry.
- Store needs a recent Microsoft Store in Windows (22611 or newer). If yours is older, it offers to update it with one click.
- With an **administrator program in the foreground**, Windows won't let RustWin read or write keys. `Cmd+Tab` and `Cmd+Space` still work; for the rest (like `Cmd+V`), allow it in Settings → Keyboard (Windows asks once).
- With multiple monitors, all screens change desktop together.
- Programs that call `explorer.exe` directly (e.g. "Show in Explorer") still open the Windows Explorer; the desktop stays RustWin's.

## Automatic updates

RustWin checks its public GitHub Releases when it starts and every two hours. By default it installs a new version when nobody is using the computer; in Settings → Updates you can ask it to only notify, or not check at all. It downloads only the programs that change. **Only releases published on this GitHub repository are accepted**, and every file has to match the SHA-256 in the list of its release before it is used.

Publishing a release: change `release` in `Cargo.toml`, write `docs/releases/<version>.md`, build with `.\installer.ps1 -Public`, and create a GitHub release tagged `v<version>` with the four files it leaves in `dist\public\<version>`. Its notes become the "What's new" text. A program that has not changed since another release is published again exactly as it was ([how](rustwin-setup/#preparing-a-version)).

## Data & privacy

Configuration (`config.json`), themes, added wallpapers, icon positions, pinned apps and logs live in `%LOCALAPPDATA%\RustWin`. Development builds use `%LOCALAPPDATA%\RustWin Dev` so they never mix. 

**RustWin has no account and does not follow what you do.** The only thing it can send to its authors is a report when something fails, and you decide how:

- **With the box about reports ticked**, next to the terms of use the first time it starts, a report is sent on its own when a program of RustWin closes because of an error or stops answering.
- **Without it**, nothing is sent. RustWin asks after each failure, and you can read the whole report before you press *Send the report*.

Change it at any time in *Settings → System*, where it can be turned off altogether. A report says what failed and where, the versions of RustWin and Windows, the graphics card, the screens, the language and the last lines of its log, without names of files, of people or of the computer. It is used only to diagnose the failure, and deleted when it is no longer needed: within 90 days at most. There is a copy of each one in `%LOCALAPPDATA%\RustWin\reports`. [More about them](https://rustwin.dev/privacy).

This is everything that uses the network:

- **Reports of failures** — go to `report.rustwin.dev`, only as said above.
- **Updates of RustWin** — asks GitHub for the latest release and downloads what changed. You can turn it off in Settings → Updates.
- **Store** — while it is open, it asks the Microsoft Store through Microsoft's own tool, and brings logos and screenshots from Microsoft's servers.
- **Currencies** — the Calculator brings the exchange rates of the day when you open that page, from a [public list](https://github.com/fawazahmed0/exchange-api). It sends nothing about you or what you convert.
- **Windows Update** — when you use its page in Settings, through Windows' own service.
- **Web searches** — only when you choose one; they open in your browser.
- **AI agents** — only when you hand them a task. Claude Code, Codex, Gemini or Antigravity send it to their own provider, under your account and their terms.
- **`apt` in the terminal** — runs winget, like any other program you start there.

## License & third-party software

RustWin is free software under the [**GNU General Public License v3.0**](LICENSE) or later, and comes **without any warranty**: see the [terms of use](TERMS.md). What comes with it keeps its own license, and every text is installed next to the programs (*Settings → About → Licences*):

- **FFmpeg** with x264 and x265 (recording) — GPL. A separate program, built without changes: [sources and license](rustwin-capture/ffmpeg/rustwin-ffmpeg-license.txt), [build script](rustwin-capture/ffmpeg/build.sh).
- **PDFium** (PDF rendering) — [BSD-3-Clause and others](rustwin-preview/pdfium/rustwin-pdfium-license.txt).
- **Rust libraries** — MIT, Apache-2.0 and similar: [the full list with every notice](rustwin-core/licenses/rustwin-libraries-license.txt).

The wallpapers were made for RustWin by its author.

RustWin is an independent project. It is not affiliated with, endorsed by or sponsored by Microsoft, Apple, the Rust Foundation or the Rust Project. Windows, Microsoft Store and Explorer are trademarks of the Microsoft group of companies; macOS, Mac, Spotlight and Mission Control are trademarks of Apple Inc. All other names belong to their owners and are only used to describe what RustWin does.

---

<div align="center">

Made with Rust and a lot of Direct2D. **[Download the latest release →](https://github.com/remdph/rustwin/releases)** · **[rustwin.dev](https://rustwin.dev)**

Made with ❤️ by a Mac user who works on Windows.

</div>
