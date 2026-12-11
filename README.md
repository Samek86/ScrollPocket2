<div align="center">

<img src="res/scrollpocket2.ico" width="88" alt="ScrollPocket2's logo">

# ScrollPocket2

**A Dynamic Island and a glass dock for Windows 11. One small file, written in Rust.**

[![Latest release](https://img.shields.io/github/v/release/Samek86/ScrollPocket2)](https://github.com/Samek86/ScrollPocket2/releases/latest)
[![Licence: MIT](https://img.shields.io/badge/licence-MIT-blue)](LICENSE)
![Windows 11](https://img.shields.io/badge/Windows-11-0078D4)


### [⬇ Download the latest release](https://github.com/Samek86/ScrollPocket2/releases/latest)
![The island opens with music, an event is added to the calendar, a file is dropped on the shelf, and the pointer goes along the dock](docs/pictures/film.webp)

</div>

ScrollPocket2 sits at the top of your screen as a small pill with the time. Point
at it and it opens: music, search, clipboard history, notes, events, quick
settings and more. If you like, it also replaces the taskbar with a glass dock.

- **Light.** The download is about 2 MB. It usually takes 15 to 40 MB of memory
  and next to no processor time.
- **Private.** No account and no tracking. What it keeps stays in one folder on
  your PC.
- **Out of the way.** It hides for games and fullscreen videos, and shrinks to
  a thin line over maximised windows.

![The closed island](docs/pictures/closed.png)

## Contents

[Install](#install) · [The island](#the-island) · [The dock](#the-dock) ·
[File preview](#file-preview) · [Updates](#updates) ·
[What goes online](#what-goes-online) · [Your data](#your-data) ·
[Questions](#questions) · [Build it yourself](#build-it-yourself) · [Licence](#licence)

## Install

You need Windows 11.

1. Download `ScrollPocket2.exe` from the
   [latest release](https://github.com/Samek86/ScrollPocket2/releases/latest)
   and put it where you want it.
2. Open it. Windows may say "Windows protected your PC", because the file isn't
   signed with a paid certificate. Click **More info**, then **Run anyway**.

That's all. ScrollPocket2 starts right away, and again each time you sign in. You
can switch that off in Settings.

## The island

Point at the pill to open it. Right-click ScrollPocket2's icon near the clock for
Settings. Every tab can be switched on or off there.

| | |
|---|---|
| **Music**: whatever plays on your PC, with a seek bar, volume and, if you like, synced lyrics.<br>![Music](docs/pictures/music.png) | **Search** (Alt+Space): apps, settings and files. With nothing typed, the last 10 things you opened.<br>![Search](docs/pictures/search.png) |
| **AI**: ChatGPT, Claude, Gemini and others, one click away in your browser.<br>![AI](docs/pictures/ai.png) | **Calendar**: the month, holidays and your events. Right-click a day to add one.<br>![Calendar](docs/pictures/calendar.png) |
| **Memo**: Markdown notes in folders and subfolders, with search, an editor and a preview. Deleting puts them in `.trash`.<br>![Memo](docs/pictures/notes.png) | **File shelf**: drop files on the island, go to another folder or app, and drag them out again.<br>![File shelf](docs/pictures/shelf.png) |
| **Weather**: the sky now, the next hours and five days, for the places you add. Yahoo!天気 is the default, Open-Meteo the fallback, and JMA can be chosen.<br>![Weather](docs/pictures/weather.png) | **Wallpapers**: sections such as Calm, Nature and Space, cut to your screen. "Daily" brings a new one every day.<br>![Wallpapers](docs/pictures/wallpapers.png) |
| **Tools**: drop files on the island to convert them into other formats.<br>![Tools](docs/pictures/tools.png) | **Task Manager**: what your PC is doing, and an ✕ to end an app.<br>![Task Manager](docs/pictures/taskmgr.png) |
| **Screen time**: how long you used each app, today and in the last 7 days.<br>![Screen time](docs/pictures/screentime.png) | **Clipboard**: what you copied, to paste, pin, search or drag out.<br>![Clipboard](docs/pictures/clipboard.png) |
| **Quick Controls**: volume, brightness, Wi-Fi, Bluetooth, night light and more.<br>![Quick Controls](docs/pictures/controls.png) | **Snippets**: saved text, copied with one click; `{TODAY:yyyy/MM/dd}` fills in the date. It reads the first ScrollPocket's `SnippetSetting.yaml`. |
| **Timer**: countdowns, presets, a wall-clock alarm (with an optional label) and Pomodoro, using the first ScrollPocket's `TimerSetting.yaml`. | **Favorites**: the first ScrollPocket's `FavoriteData` tabs, folders and links. Search, and click one to open it. |
| **Sticky notes**: write notes, colour them, and pin them to the desktop as small always-on-top windows. Drag to move, drag an edge to resize; their place, size, colour and opacity are remembered. | **Analog clock**: an analog face with a second hand, the digital time and the date. The desktop clock is a round widget you can put anywhere. |

### Sticky notes and the desktop clock

Sticky notes use the first ScrollPocket's `Config\StickyNoteSetting.yaml` and
`StickyNoteVault\` folder. Unknown fields in that file are kept, and note
text is written to the same `body.txt` files, so the first ScrollPocket can
read the notes again. A note pinned to the desktop is restored at the next
start. The desktop clock opens from the clock tab and remembers where it was.

**Train info**: JR West's Kinki lines and Hankyu, with delays and notices,
refreshed while the tab is open. A company sign-in page shows the last saved
information and a button to sign in.

**Popups**: volume, brightness, microphone, Caps Lock, Bluetooth devices,
reminders show in the island for a moment.

**Colours**: in **Settings, Appearance** there are several sets. "Wallpaper"
takes its colour from your desktop picture and changes with it.

*The pictures are drawn by the app itself with made-up content.*

### Keys

| Key | What it does |
|---|---|
| Alt+Space | Search. Enter opens, Ctrl+Enter shows the file's folder, Esc closes |
| Space on a file in Explorer | Preview |
| Win+1 to Win+9 | The dock's apps, while the dock is on |

Search can have another key, or none, in Settings. Alt+Space
normally opens a window's menu; that comes back when you pick another key.

### Calendar events and reminders

Right-click a day in the Calendar tab and choose **Add event**. The editor has
the title, date, start and end times (or all day), a category, a memo and a
reminder. Click an event in the day's list to edit it, or its ✕ to delete it.
Hover a day to see what is on. Days with events have a dot, and a title when
there is room.

Reminders can be at the start, 5, 15 or 30 minutes before, at 9:00, noon or the
evening before an all-day event, or at a time you pick. If the island is hidden
at that time, for example behind a game, you hear the sound and see the
reminder afterwards. If the PC was off, you see it at the next start.

The Calendar tab reads and writes the first ScrollPocket's
`Config\CalendarSetting.yaml`, and reads `Config\CalendarHolidayCache.yaml`
for Japanese holidays. Unknown keys in those files are kept.

### Your calendars

The Calendar tab can show the events of Google Calendar, Outlook or Todoist
too, each calendar with a colour of its own. In **Settings, Calendar**, pick
where your calendar is, follow the three steps to copy its secret link, and
press **Paste link**: ScrollPocket2 checks it at once and says how many events it
found. There is no sign-in, and ScrollPocket2 only reads the calendar, every half
hour. Ten minutes before an event, the island says so; that can be switched
off on the same page.

### Team mode

Team mode is off at first, and then there is no team UI and no access to a
team folder. In **Settings, Team**, turn it on and choose the shared folder
that holds the team's `Team.yaml` and `Packs` folder. Its connection state is
shown there.

Then Favorites shows the team's `team_*.yaml` tabs and writes them like your
own, Memo has a **Team work folder**, and Todo and Calendar have a Personal /
Team switch. The shared paths are the first ScrollPocket's:
`Packs\Memo\Vault`, `Packs\Todo\Todo.yaml`,
`Packs\Calendar\Calendar.yaml`, `Packs\Favorite\FavoriteData`, and
`Packs\Favorite\FavoriteSetting.yaml`. If `Config\TeamSetting.yaml` exists,
its first joined team is used when no root is typed into Settings; the switch
and path are kept in `config.toml`.

The file server is the one you choose, not a service of the developer.

### The file shelf

Hold the files over the pill until it opens, and drop them on "Keep on the
shelf". They stay where they are; the shelf only remembers them. The switch at
the top says what dragging out does:

- **Copy**: like copy and paste. The original stays, and the file stays on the
  shelf for the next place.
- **Move**: like cut and paste. The file goes to the new folder and leaves the
  shelf.

### Convert files

Open the Tools tab and choose files, or drag files onto the island and drop them
on "Convert". The new file goes next
to the original, which is never changed or overwritten.

| From | Into |
| --- | --- |
| Pictures | PNG, JPG, TIFF, BMP, or one PDF of several |
| Sound | MP3, M4A, WAV, FLAC |
| Video | MP4, a smaller MP4, or just the sound |
| PDF | Word, text, a picture of each page |
| Word, RTF, ODT, text | PDF, Word, text, RTF, pictures |
| Excel, ODS, CSV | PDF, Excel, CSV (a file for each sheet) |
| PowerPoint, ODP | PDF, PowerPoint, pictures |

Documents need Microsoft Office or LibreOffice (free) on the PC. Pictures,
sound, video and PDF pages need nothing. Everything happens on your PC. Files
with a password, and videos Windows can't play, can't be converted.

### Quick Controls

A click on a tile switches it. The **›** opens a page inside the island: Wi-Fi
networks, Bluetooth devices, accessibility, projecting and casting. Scroll over
the tiles for the second page. What your PC doesn't have, such as Wi-Fi on a
desktop with a cable, is grey and comes last.

## The dock

![The dock](docs/pictures/dock.png)

Off at first. Switch it on in **Settings, Taskbar**, and it takes the place of
Windows' taskbar:

- your pinned apps, running apps, and live previews of their windows
- tray icons, battery, microphone, and a clock if you want one
- at the bottom, top, left or right, on one screen or all
- hanging from the edge like the island, or floating
- hidden while a window is maximised, always, or never

Drag apps to reorder them. Drop a file on an app to open it there. To get
Windows' own taskbar back, right-click ScrollPocket2's tray icon. If ScrollPocket2
ever stops unexpectedly, Windows' taskbar comes back by itself.

## File preview

Select a file in Explorer or on the desktop and press **Space**. The arrow keys
go on to the next file; Space or Esc closes it.

## Updates

New versions are posted on the
[releases page](https://github.com/Samek86/ScrollPocket2/releases). Download the
new exe and put it where the old one was; your settings and history stay where
they are.

## Uninstall

Delete the exe. Settings and history stay in `%APPDATA%\ScrollPocket2`; delete
that folder too if you no longer want it.

## What goes online

Only this. There is no account and no tracking, and nothing about you or your
files is sent.

| Service | When | What it gets |
|---|---|---|
| Yahoo!天気 | in the Weather tab, for each place you add (the default) | that place, or its area code when you enter one |
| Open-Meteo | in the Weather tab, as the fallback for Yahoo or when chosen | that place |
| Japan Meteorological Agency | in the Weather tab, when chosen | the place's area code |
| JR西日本, 阪急 | in Train info, while it is open and at each refresh | a request for their public running information |
| Wallhaven, Picsum, Bing | in the Wallpapers tab, and once a day with "Daily" on | the section you look at |
| LRCLIB | while music plays, with "Synced lyrics" on (off at first) | the song's title and artist |
| Your calendar's service (Google Calendar, Outlook, Todoist) | every half hour, once you pasted its link in Settings, Calendar | a request for that calendar, by its link |
| Google | only when you pick "Search the web for …" | the words you typed |
| Your team's file server | only while Team mode is on in Settings, Team | the team files in the folder you chose |

As with any website, these services see your internet address. The whole
[privacy page](PRIVACY.md) is short, too.

## Your data

Settings and history are in `%APPDATA%\ScrollPocket2` (Roaming), with
`config.toml` directly in that folder. **Settings, Data & about** opens it.
Temporary conversion files are in `%LOCALAPPDATA%\ScrollPocket2` instead.

If `portable.txt` is next to `scrollpocket2.exe`, everything stays beside the
program: `data\` for settings and history, and `data\cache\` for work files.

| What | Where, under the data folder |
|---|---|
| Settings | `config.toml` |
| Clipboard history (at most 200 items; pictures at most 200 MB) | `clipboard\` |
| Wallpapers you picked, and a copy of your own one | `wallpapers\` |
| The last things opened from Search | `search.json` |
| Memos, in the first ScrollPocket's format | `MemoVault\` (Markdown files and folders), `Config\MemoSetting.yaml` |
| Snippets, in the first ScrollPocket's format | `Config\SnippetSetting.yaml` |
| Personal favorites, in the first ScrollPocket's format | `FavoriteData\` |
| Sticky notes, in the first ScrollPocket's format | `Config\StickyNoteSetting.yaml`, `StickyNoteVault\` |
| The desktop clock's place and switches | `clock.json` |
| Events and the calendar's own settings, in the first ScrollPocket's format | `Config\CalendarSetting.yaml` |
| Japanese holidays, in the first ScrollPocket's format | `Config\CalendarHolidayCache.yaml` |
| Reminders made by earlier versions, until a week after their time | `reminders.json` |
| Where the files on the shelf are, not the files themselves | `shelf.json` |
| How long each app was in front and in the background, for at most 14 days | `screentime.json` |

With Team mode on, the team's favorites, memos, Todo and calendar are read
from and written to the chosen team folder, not the data folder. The switch and
its path are the `[team]` table of `config.toml`.

Copies from password managers are encrypted, so only your Windows account can
read them. You can also leave them out in Settings.

**Screen time** never leaves your PC. It counts only names of apps and minutes,
not what you do in them. "Background" is how long an app ran behind another one,
also in the tray, while you were at the PC; it counts for apps you have opened in
the last days, and isn't part of the total. To stop it, switch the tab off in **Settings, Tabs**; the
bin in the tab deletes what was counted.

## Questions

**A song doesn't show up.** The app that plays it must appear in Windows' own
media controls. Browsers, Spotify and most players do.

**Something is wrong.**
[Open an issue](https://github.com/Samek86/ScrollPocket2/issues) and say what
you did, what happened, and your Windows version.

## Build it yourself

You need [Rust](https://rustup.rs) with the Visual Studio C++ build tools.

```powershell
git clone https://github.com/Samek86/ScrollPocket2
cd ScrollPocket2
cargo test
cargo build --release
```

`target\release\scrollpocket2.exe` is the app. How the code is put together is in
[CLAUDE.md](CLAUDE.md), for people as well as for coding agents.

## Licence

[MIT](LICENSE). The logos in `res/brands` belong to their owners and are only
used to point to their services; see
[res/brands/LICENSE.txt](res/brands/LICENSE.txt). ScrollPocket2 has nothing to do
with Microsoft, Apple or any of the services it links to.
