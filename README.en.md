> [!NOTE]
> With sincere thanks to **Rover1218**, the original author of [PixelPerch](https://github.com/Rover1218/PixelPerch), for the foundation on which ScrollPocket2 is built.

<p align="center">
  <sub><a href="README.md">日本語</a> · <a href="README.en.md">English</a> · <a href="README.ko.md">한국어</a></sub>
</p>

<div align="center">
  <img src="res/scrollpocket2-256.png" width="120" alt="ScrollPocket2 logo">

# ScrollPocket2

**Your everyday tools, one flick away.**

A portable, single-exe information pocket for Windows 11 — no installation required.

[![Latest release](https://img.shields.io/github/v/release/Samek86/ScrollPocket2?include_prereleases&label=release&style=flat-square)](https://github.com/Samek86/ScrollPocket2/releases/latest)
[![Licence: GPL-3.0](https://img.shields.io/badge/licence-GPL--3.0-blue?style=flat-square)](LICENSE)
![Windows 11](https://img.shields.io/badge/Windows-11-0078D4?style=flat-square)

### [⬇ Download the latest version](https://github.com/Samek86/ScrollPocket2/releases/latest)

</div>

The pill at the top of the screen shows the time and date. Scroll the mouse wheel toward you at the top edge, or click the pill, to open Favorites, Memos, Todo, Calendar, Snippets, Text Templates, Clipboard, Weather, Train Info, Timer, Sticky Notes, Clock, Capture, File Shelf, Tools, Quick Settings, and Task Manager.

- **Japanese first.** Switch to English / 한국어 in Settings.
- **Runs as a single exe.** No installer and no administrator rights needed.
- **Move in from the original ScrollPocket.** Import a backup folder / zip or `%APPDATA%\ScrollPocket`.
- **Team use is optional.** When it is off, there is no team UI and no access to a shared folder.
- **Your data stays on your PC.** No account registration, ads, or usage tracking.

[Features](#features) · [Screenshots](#screenshots) · [Video](#video) · [Install](#install) · [Opening](#opening) · [Importing original data](#importing-original-data) · [Team mode](#team-mode) · [Data locations](#data-locations) · [Privacy](#privacy) · [Build](#build) · [License](#license)

## Features

| Tab | What it does |
|---|---|
| **Favorites** | Compatible with the original ScrollPocket `FavoriteData` format. Register apps, files, URLs, and more in tabs and folders, and open them from the list. |
| **Memos** | Manage Markdown files in `MemoVault` with nested groups. Edit, preview, filter, and send items to Todo / Calendar. Deleted items move to `.trash`. |
| **Todo** | Manage groups, priorities, due dates, and completion. Switch between personal lists and shared lists in team mode. |
| **Calendar** | Month view, per-day events, reminders, and Japanese holidays. You can also overlay read-only secret iCal links from Google Calendar, Outlook, and Todoist. |
| **Snippets** | Copy frequently used short texts with one click. Date tags such as `{TODAY:yyyy/MM/dd}` are supported. |
| **Text Templates** | Manage general / email templates. Fill in fields such as recipient, subject, and body, then copy or insert; date tags are expanded too. |
| **Clipboard** | Keeps a history of copied text and images. Pin, filter, paste, and drag out. The number of history entries and recording on / off are configurable. |
| **Weather** | Defaults to **Yahoo! Weather**. Falls back to Open-Meteo on failure; Japan Meteorological Agency (JMA) data is also available when selected. Supports multiple locations, a 24-hour forecast, and a 5-day forecast. |
| **Train Info** | Shows official service status for JR West (Kinki area) and Hankyu. Filter lines and auto-refresh while the tab is open. |
| **Timer** | Countdown, presets, Pomodoro, and alarms at a set time. Can import the original `TimerSetting.yaml`. |
| **Sticky Notes** | Place colored sticky notes on the desktop. Position, size, color, and opacity are kept and restored on the next launch. |
| **Clock** | Analog clock with a second hand, digital time, and date. A round desktop clock is also available. |
| **Capture** | Capture a region, window, or full screen. Save to history, annotate, and pin to the desktop. |
| **File Shelf (File Pocket)** | Drop files onto the island to hold them, then drag them later to another folder or app. It records locations, not the files themselves. |
| **Tools** | Convert images, audio, video, PDF, and documents to other formats. Originals are never overwritten. Document conversion requires Microsoft Office or LibreOffice. |
| **Quick Settings** | Control volume, output device, microphone, display brightness, Wi-Fi, Bluetooth, airplane mode, night mode, and more. The detailed sound screen handles input / output devices, default device roles, per-app output, mic / speaker tests, and diagnostics. |
| **Task Manager** | Shows CPU, memory, GPU, disk, and network status plus app / process lists. Sort, filter, end tasks, and enable / disable startup apps. |

Tab visibility and order can be changed in **Settings → Tabs**. The pill hides during full-screen display and switches to a slim display under maximized windows.

> **Japan-focused features:** Weather (Yahoo! Weather / JMA / Open-Meteo) and train information (JR West / Hankyu) are Japan-focused. Train information covers Kansai (Kinki) lines only. Weather location search works anywhere, but the Yahoo! Weather and JMA sources are Japan-oriented.

## Screenshots

| | |
|---|---|
| ![The pill at the top of the screen](docs/screenshots-v22/island.png)<br>The pill at the top of the screen | ![Favorites](docs/screenshots-v22/favorites.png)<br>Favorites |
| ![Memo (Markdown preview)](docs/screenshots-v22/memo.png)<br>Memo (Markdown preview) | ![Calendar](docs/screenshots-v24/calendar.png)<br>Calendar |
| ![Clipboard](docs/screenshots-v22/clipboard.png)<br>Clipboard | ![Weather (Yahoo!天気)](docs/screenshots-v22/weather.png)<br>Weather (Yahoo!天気) |

## Video

<!-- TODO: add the clip (and a thumbnail if wanted) under docs/video/. -->
<details>
<summary>Coming soon — the clip will be added under <code>docs/video/</code></summary>


</details>

## Install

For **Windows 11**. A single exe; no extraction or installation.

1. Download `scrollpocket2.exe` from the [latest release](https://github.com/Samek86/ScrollPocket2/releases/latest).
2. Put it in any folder and run it. No administrator rights needed.
3. When the pill appears at the top of the screen, you are ready.

It starts automatically at sign-in by default. To stop this, right-click the ScrollPocket2 icon in the system tray, open **Settings**, and turn off **Start with Windows**.

To update, place the new exe in the same location and replace the old one. Settings and history remain in the data folder, separate from the exe.

### Carrying the exe and data together

Place an empty `portable.txt` in the same folder as the exe before launching. Settings and history are saved in `data\`, and regenerable cache in `data\cache\`. This mode is convenient when running from USB memory or similar.

## Opening

| Operation | Action |
|---|---|
| Scroll the wheel **toward you** at the top edge of the monitor (about 4 px from the top) | Open |
| Scroll the wheel **away from you** at the top edge while open | Close |
| Click the closed pill | Open |
| `Ctrl+Alt+S` | Open / close |

The top-edge wheel and `Ctrl+Alt+S` work even when the pill is hidden. **Settings → Behavior** also offers "Open on hover". Drag the closed pill along the top edge to change its display position.

## Importing original data

From **Settings → Data & About → Import original backup**, choose one of the following.

- The original ScrollPocket backup **zip**
- The backup **folder**
- The original **live data folder** in `%APPDATA%\ScrollPocket`

The zip requires `manifest.txt`. A folder can be read as original live data even without `manifest.txt`. If `%APPDATA%\ScrollPocket` is found, you are asked at first launch whether to import it.

`Config`, `FavoriteData`, `MemoVault`, `StickyNoteVault`, `Capture`, and more are carried over. Data from before the import is not deleted; it is moved aside to `Backups\BeforeImport_<date/time>` in the data folder.

## Team mode

Off by default. Only when using a shared file server, turn it on in **Settings → Team** and specify the shared folder containing `Team.yaml` and the `Packs` folder.

When it is on, favorites `team_*.yaml`, the memos team work folder, and personal / team switching for Todo and Calendar become available. The shared folder is prepared by users themselves, not a developer server.

## Data locations

Normal settings and history are in **`%APPDATA%\ScrollPocket2`**. Regenerable cache is in `%LOCALAPPDATA%\ScrollPocket2`. Open the data folder from **Settings → Data & About**.

| Kind | Location in the data folder |
|---|---|
| App settings | `config.toml` |
| Favorites | `FavoriteData\` |
| Memos | `MemoVault\`, `Config\MemoSetting.yaml` |
| Todo | `Config\TodoSetting.yaml` |
| Calendar, holidays | `Config\CalendarSetting.yaml`, `Config\CalendarHolidayCache.yaml` |
| Snippets, templates | `Config\SnippetSetting.yaml`, `Config\TextTemplateSetting.yaml` |
| Timer, sticky notes | `Config\TimerSetting.yaml`, `Config\StickyNoteSetting.yaml`, `StickyNoteVault\` |
| Clipboard history | `clipboard\` |
| Capture | `Capture\`, `Config\CaptureSetting.yaml` |
| File shelf, clock | `shelf.json`, `clock.json` |
| Subscribed calendar links | `calendars.json` (links are encrypted for the Windows account) |
| Backup before importing original data | `Backups\` |

The file shelf records only file locations and does not copy the files themselves. Items copied from password managers are encrypted so only your Windows account can read them. There is also a setting to turn this recording off.

## Privacy

ScrollPocket2 has no accounts, ads, or trackers. Memos, events, files, clipboard history, and the like are never sent to the developer.

The main communications made by the app itself are as follows. Weather and train info fetch public information needed for display. No usage analytics or tracking.

| Destination | When | What is sent |
|---|---|---|
| **Yahoo! Weather** | When fetching weather from Yahoo! Weather (default) | Location name, region code, or the specified weather page |
| **Open-Meteo** | On Yahoo! Weather failure, when fetching location candidates, or when selected | Location name, location information needed for the forecast |
| **Japan Meteorological Agency** | When selected as the weather source | Region code |
| **JR West, Hankyu** | When opening the Train Info tab, on auto / manual refresh | Public service status request |
| **Cabinet Office** | When the holiday list is empty, or at the annual update | Public holiday CSV request |
| **Calendar subscription provider** | Every 30 minutes after registering an iCal link | Calendar fetch request via that link |
| **Team file server chosen by the user** | Only when team mode is on | Access to team data in the shared folder |

As with normal web traffic, your IP address is visible to these services. Each service's privacy policy applies. When you choose Favorites or "Open official page" in a tab, the browser connects as your own action.

## Build

On Windows, prepare [Rust](https://rustup.rs/) (MSVC toolchain) and Visual Studio C++ build tools.

```powershell
git clone https://github.com/Samek86/ScrollPocket2
cd ScrollPocket2
cargo test
cargo build --release
```

The resulting exe is `target\release\scrollpocket2.exe`. The C runtime is statically linked into the exe, so no separate runtime installation is needed.

## License

**ScrollPocket2** is distributed under the **GNU General Public License v3.0 (GPL-3.0)**. See [LICENSE](LICENSE) for the full text.

This project is developed based on **Rover1218's [PixelPerch](https://github.com/Rover1218/PixelPerch)**. PixelPerch is provided under the **MIT License**, and its copyright and permission notices are kept in [NOTICE](NOTICE).

```text
PixelPerch
Copyright (c) 2026 Rover1218
MIT License
```