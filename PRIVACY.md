# Privacy

Last changed: 11 December 2026. This is for ScrollPocket2 from GitHub.

**In short:** ScrollPocket2 has no account, no advertising and no tracking. Its
maker, Samek86, receives nothing about you. What the app keeps stays on your
PC.

## What the app uses on your PC

| What | What for | Kept |
|---|---|---|
| What you copy | the clipboard history | at most 200 items unless you choose another number, until you delete them |
| Which app is in front and which run behind it | screen time: names of apps and minutes | at most 14 days |
| Wi-Fi networks nearby, when you open their list | to show and join them. Windows counts this as your location and asks you first | not saved |
| What plays on your PC | the music tab | not saved |
| Notes and reminders you write | to show them and remind you | until you delete them; reminders until a week after their time |
| The link of each calendar you follow | to show its events | until you remove it, always encrypted for your Windows account; the events are not saved |
| Files you put on the shelf | to drag them out again | only where they are, not the files |
| Team files in the folder you choose | team favorites, memos, Todo and calendar while Team mode is on | on that file server; nothing is copied to the maker |
| Wallpapers you pick | to show and use them | until you delete them |
| The last things you opened from Search | to offer them again | the last 10 |

Except team files in the folder you choose, all of it is under
`%APPDATA%\ScrollPocket2` on your PC, and so are your settings, with the place
you typed for the weather. Temporary conversion files are under
`%LOCALAPPDATA%\ScrollPocket2`. With `portable.txt` next to the exe, they are
under `data\` next to it instead.

Copies from password managers are encrypted, so only your Windows account can
read them. You can also leave them out in Settings. Pictures and settings are
ordinary files.

## What goes online

| Service | When | What it gets |
|---|---|---|
| [Yahoo!天気](https://weather.yahoo.co.jp) | in the Weather tab, for each place you add (the default) | that place, or its area code when you enter one |
| [Open-Meteo](https://open-meteo.com) | in the Weather tab, as the fallback for Yahoo or when chosen | that place |
| [Japan Meteorological Agency](https://www.jma.go.jp) | in the Weather tab, when chosen | the place's area code |
| [JR西日本](https://trafficinfo.westjr.co.jp), [阪急](https://www.hankyu.co.jp) | in Train info, while it is open and at each refresh | a request for their public running information |
| [Wallhaven](https://wallhaven.cc), [Picsum](https://picsum.photos), [Bing](https://www.bing.com) | in the Wallpapers tab, and once a day with "Daily" on | the section you look at |
| [LRCLIB](https://lrclib.net) | while music plays, with "Synced lyrics" on (off at first) | the song's title and artist |
| Your calendar's service (Google Calendar, Outlook, Todoist) | every half hour, once you pasted a calendar's link in Settings | a request for that calendar, by its link |
| Your team's file server | only while Team mode is on in Settings, Team | the team files in the folder you chose |
| Google | only when you pick "Search the web for …", in your browser | the words you typed |

As with any website or network service, the services above see your internet
address, and their own privacy rules apply. Nothing is sold or given to anyone
else.


## What you can do

- Switch off any tab in **Settings, Tabs**. Screen time stops with its tab; the
  clipboard history has its own switch in Settings.
- Delete single entries or everything in each tab, or delete the data folder.
- To remove ScrollPocket2, delete the exe and, if you no longer want your
  settings and history, `%APPDATA%\ScrollPocket2`.

## Questions

[Open an issue](https://github.com/Samek86/ScrollPocket2/issues). Don't put
anything private in it: everyone can read it.
