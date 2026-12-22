<p align="center"><img src="res/scrollpocket2-256.png" width="96" alt="ScrollPocket2"></p>

<h1 align="center">ScrollPocket2</h1>

<p align="center">Your everyday tools, one scroll away from the top of the screen.</p>

<p align="center"><a href="https://github.com/Samek86/ScrollPocket2/releases/latest"><img src="https://img.shields.io/badge/Download%20for%20Windows-0284C7?style=for-the-badge&logo=windows&logoColor=white" alt="Download for Windows"></a></p>

> **ScrollPocket2 is a fork of [PixelPerch](https://github.com/Rover1218/PixelPerch)** by [Rover1218](https://github.com/Rover1218) — original repository: **https://github.com/Rover1218/PixelPerch**
>
> With sincere thanks to Rover1218 for the foundation ScrollPocket2 is built on. The PixelPerch copyright and MIT licence notices are kept in [NOTICE](NOTICE).

<p align="center">
  <img src="https://img.shields.io/badge/platform-Windows%2011-0B1220" alt="Platform: Windows 11">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-0B1220" alt="License: GPL-3.0"></a>
  <img src="https://img.shields.io/badge/language-Rust-0B1220" alt="Language: Rust">
  <a href="https://github.com/Samek86/ScrollPocket2/releases/latest"><img src="https://img.shields.io/github/v/release/Samek86/ScrollPocket2?label=release&color=0284C7" alt="Latest release"></a>
</p>

<p align="center"><a href="README.md">日本語</a> | <strong>English</strong> | <a href="README.ko.md">한국어</a></p>

<p align="center"><img src="docs/screenshots-20261217-en/hero.png" alt="ScrollPocket2" width="760"></p>

ScrollPocket2 lives at the top of your screen as a small pill. Scroll the wheel at the top edge and a pocket opens: 16 tabs — favorites, memo, calendar, Todo, clipboard, weather, train info and more. It recreates the original ScrollPocket's features on PixelPerch's glass UI.

One portable executable, no installer, no admin rights. Settings and data live in `%APPDATA%\ScrollPocket2`; there is no account, no ads and no tracking. Japanese is the default UI language, with English and Korean switchable in settings.

## Features

### 1. Open with a scroll at the top edge

Closed, only a small pill with the time and date remains. Scroll the wheel toward you at the very top edge (about 30 px), click the pill, or press **Ctrl+Alt+S** to open; scroll away at the top edge to close. Wheel and shortcut keep working when the pill is hidden, and hover-to-open is optional. It hides for fullscreen apps and shrinks to a thin line over maximised windows.

<p align="center"><img src="docs/screenshots-20261217-en/island.png" alt="Open with a scroll at the top edge" width="760"></p>

### 2. Favorites

Organize folders, files, URLs and remote desktops in tabs and a folder tree, and open them with a click. It reads and writes the original ScrollPocket `FavoriteData` format, so your old data carries over. In team mode, shared `team_*.yaml` favorites appear alongside.

<p align="center"><img src="docs/screenshots-20261217-en/favorites.png" alt="Favorites" width="760"></p>

### 3. Memo

Markdown files in `MemoVault`, organized in nested groups. Editing and in-app preview (no WebView2), filtering, drag-and-drop ordering, and sending items to Todo or Calendar. Deleted items go to `.trash`.

<p align="center"><img src="docs/screenshots-20261217-en/memo.png" alt="Memo" width="760"></p>

### 4. Calendar

Month view with per-day events, Japanese, Korean and US holidays, and reminders. Choose holiday countries under **Settings → Calendar** (Japan: Cabinet Office; Korea and the US: Nager.Date). Today is a circle on the number, the selected day a thin outline, events category-colored dots and chips. Secret iCal links from Google Calendar, Outlook or Todoist can be overlaid read-only. Calendar, Todo, timer, sticky-note, train-trouble and conversion-failure alarms appear in a topmost window in the centre of the screen (switch back to the island under **Settings → Popups**).

<p align="center"><img src="docs/screenshots-20261217-en/calendar.png" alt="Calendar" width="760"></p>

### 5. Todo

Groups, priorities, deadlines and completion, with deadline notifications. Switch between personal and team-shared lists; the original `TodoSetting.yaml` format is used as-is.

<p align="center"><img src="docs/screenshots-20261217-en/todo.png" alt="Todo" width="760"></p>

### 6. Clipboard

History of copied text and images with pinning, filtering, plain-text paste and drag-out. History size and recording can be configured; items copied from password managers are stored encrypted.

<p align="center"><img src="docs/screenshots-20261217-en/clipboard.png" alt="Clipboard" width="760"></p>

### 7. Text templates

General and mail templates, organized with tags and search. Copy a single field or the whole template, or insert it into the app you were using. Date tags such as `{TODAY:yyyy/MM/dd}`, `{NOW:yyyy/MM/dd HH:mm}` and keyless `{yyyy/MM/dd}` are replaced with the current date and time when copied or inserted. Data from the old Snippets tab is imported automatically when templates are first opened.

<p align="center"><img src="docs/screenshots-20261217-en/template.png" alt="Text templates" width="760"></p>

### 8. Weather and trains (Japan-focused)

Weather defaults to **Yahoo!天気** (Open-Meteo fallback, JMA optional): current, hourly and 7-day. Train info shows JR West (Kinki area) and Hankyu service status with auto-refresh for chosen lines and an alert when one stops running normally. Both fetch public pages directly over HTTP — no WebView2. **Weather and train info are Japan-focused features** (trains cover Kinki lines only).

<p align="center"><img src="docs/screenshots-20261217-en/weather.png" alt="Weather and trains (Japan-focused)" width="760"></p>

<p align="center"><img src="docs/screenshots-20261217-en/train.png" alt="Train" width="760"></p>

### 9. Quick settings and detailed audio

Volume, output devices, microphone, brightness, Wi-Fi, Bluetooth and more from the pocket. The detailed sound screen covers per-role default devices (console / multimedia / communications), per-app output assignment, mic privacy and level, test tones and diagnostics — for the Teams speaker/mic problems Windows quick settings cannot fix.

<p align="center"><img src="docs/screenshots-20261217-en/controls.png" alt="Quick settings and detailed audio" width="760"></p>

### 10. Sticky notes and clock

Colored sticky notes pinned to the desktop, restored with position, size, color and opacity on next launch. The analog clock with a second hand can also sit on the desktop as a round widget.

<p align="center"><img src="docs/screenshots-20261217-en/clock.png" alt="Sticky notes and clock" width="760"></p>

<p align="center"><img src="docs/screenshots-20261217-en/sticky.png" alt="Sticky notes" width="760"></p>

### 11. Capture and file pocket

Capture a region, window or the full screen; keep history, draw with a pen, pin to the desktop. The file pocket (shelf) holds dropped files for dragging elsewhere later — it records locations, not copies.

<p align="center"><img src="docs/screenshots-20261217-en/capture.png" alt="Capture and file pocket" width="760"></p>

### 12. Team mode (optional)

Personal mode is the default and team UI stays hidden. Turn it on under **Settings → Team** and point it at a shared file-server folder to share favorites, memo, Todo and calendar. The shared folder is yours; there is no developer server.

### 13. Importing from the original ScrollPocket

Under **Settings → Data & app info → Import original backup**, choose a backup zip, a folder, or the live `%APPDATA%\ScrollPocket` data. If that folder exists, first run asks whether to import. Existing data is backed up to `Backups\BeforeImport_<timestamp>` first.

<sub>Screenshots captured with demo data.</sub>

## Install

For **Windows 11**. Download `ScrollPocket2.exe` from the [latest release](https://github.com/Samek86/ScrollPocket2/releases/latest), put it in any folder and run it. No admin rights needed. It starts at sign-in by default (**Settings → Start with Windows** to turn off).

Put an empty `portable.txt` next to the exe for portable mode, keeping settings and history in `data\`. Updating is just replacing the exe. At startup the app checks GitHub's latest stable release at most once every 24 hours and only tells you when a newer version exists. If you approve, it verifies `ScrollPocket2.exe.sha256`, replaces the exe and restarts. Turn automatic checks off or check manually under **Settings → Data & app info**.

## Data and privacy

Settings and history live in **`%APPDATA%\ScrollPocket2`**, cache in `%LOCALAPPDATA%\ScrollPocket2`. No account, ads or trackers; your memos and history are never sent to the developer.

The app's own network traffic is only update checks (GitHub Releases), weather (Yahoo!天気 / Open-Meteo / JMA), train info (JR West, Hankyu), holidays (Japan: Cabinet Office; Korea and the US: Nager.Date), subscribed calendars you registered, and your team shared folder when team mode is on.

## Building from source

On Windows, with [Rust](https://rustup.rs/) (MSVC) and the Visual Studio C++ build tools:

```powershell
git clone https://github.com/Samek86/ScrollPocket2
cd ScrollPocket2
cargo test
cargo build --release
```

## Licence

Distributed under the **GNU General Public License v3.0 (GPL-3.0)**; see [LICENSE](LICENSE). This project is based on **[PixelPerch](https://github.com/Rover1218/PixelPerch) by Rover1218** (MIT License); its notices are kept in [NOTICE](NOTICE).
