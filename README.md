> [!NOTE]
> ScrollPocket2 の礎を築いてくださった [PixelPerch](https://github.com/Rover1218/PixelPerch) の原作者 **Rover1218** 氏に、心より感謝いたします。

<p align="center">
  <sub><a href="README.md">日本語</a> · <a href="README.en.md">English</a> · <a href="README.ko.md">한국어</a></sub>
</p>

<div align="center">
  <img src="res/scrollpocket2-256.png" width="120" alt="ScrollPocket2 のロゴ">

# ScrollPocket2

**画面上端の小さなピルから、いつもの道具をさっと。**

Windows 11 用の、インストール不要・単一 exe の情報ポケットです。

[![最新リリース](https://img.shields.io/github/v/release/Samek86/ScrollPocket2?include_prereleases&label=release&style=flat-square)](https://github.com/Samek86/ScrollPocket2/releases/latest)
[![Licence: GPL-3.0](https://img.shields.io/badge/licence-GPL--3.0-blue?style=flat-square)](LICENSE)
![Windows 11](https://img.shields.io/badge/Windows-11-0078D4?style=flat-square)

### [⬇ 最新版をダウンロード](https://github.com/Samek86/ScrollPocket2/releases/latest)

</div>

画面上端のピルには時刻と日付が表示されます。上端でマウスホイールを手前に回すか、ピルをクリックすると、お気に入り、メモ、Todo、カレンダー、スニペット、テキストテンプレート、クリップボード、天気、電車情報、タイマー、付箋、時計、キャプチャ、ファイルポケット、ツール、クイック設定、タスクマネージャーが開きます。

- **日本語が基本。** 設定から English / 한국어 に切り替えられます。
- **exe ひとつで動作。** インストーラーも管理者権限も不要です。
- **初代 ScrollPocket から引っ越せます。** バックアップのフォルダー / zip、または `%APPDATA%\ScrollPocket` を取り込めます。
- **チーム利用も任意。** オフのときはチーム用 UI も共有フォルダーへのアクセスもありません。
- **データは自分の PC に。** アカウント登録、広告、利用状況の追跡はありません。

[できること](#できること) · [スクリーンショット](#スクリーンショット) · [動画](#動画) · [インストール](#インストール) · [開き方](#開き方) · [初代データの引き継ぎ](#初代データの引き継ぎ) · [チームモード](#チームモード) · [データの保存場所](#データの保存場所) · [プライバシー](#プライバシー) · [ビルド](#ビルド) · [ライセンス](#ライセンス)

## できること

| タブ | 内容 |
|---|---|
| **お気に入り** | 初代 ScrollPocket の `FavoriteData` 形式に対応。タブとフォルダーにアプリ、ファイル、URL などを登録し、一覧から開けます。 |
| **メモ** | `MemoVault` 内の Markdown ファイルを、入れ子のグループで管理。編集、プレビュー、絞り込み、Todo / カレンダーへの送信に対応します。削除した項目は `.trash` へ移ります。 |
| **Todo** | グループ、優先度、期限、完了状態を管理。個人用と、チームモード時の共有用を切り替えられます。 |
| **カレンダー** | 月表示と日ごとの予定、リマインダー、日本の祝日に対応。Google Calendar、Outlook、Todoist の秘密の iCal リンクを読み取り専用で重ねることもできます。 |
| **スニペット** | よく使う短い文章をワンクリックでコピー。`{TODAY:yyyy/MM/dd}` などの日付タグも使えます。 |
| **テキストテンプレート** | 汎用 / メールのテンプレートを管理。宛先、件名、本文などの項目を入力してコピーまたは挿入でき、日付タグも展開されます。 |
| **クリップボード** | テキストや画像のコピー履歴を保持。ピン留め、絞り込み、貼り付け、ドラッグアウトができます。履歴の件数や記録のオン / オフも設定できます。 |
| **天気** | 既定は **Yahoo!天気**。失敗時は Open-Meteo、選択により気象庁の情報も使えます。複数の地点、24 時間予報、5 日間予報に対応します。 |
| **電車情報** | JR西日本（近畿エリア）と阪急の公式運行情報を表示。路線の絞り込みと、タブを開いている間の自動更新に対応します。 |
| **タイマー** | カウントダウン、プリセット、ポモドーロ、時刻指定のアラーム。初代の `TimerSetting.yaml` を引き継げます。 |
| **付箋** | 色付きの付箋をデスクトップに貼れます。位置、サイズ、色、不透明度を保持し、次回起動時に貼り直します。 |
| **時計** | 秒針付きのアナログ時計、デジタル時刻、日付を表示。丸いデスクトップ時計も置けます。 |
| **キャプチャ** | 範囲、ウィンドウ、全画面を撮影。履歴への保存、書き込み、デスクトップへのピン留めができます。 |
| **ファイルシェルフ（ファイルポケット）** | ファイルを島へドロップして預かり、あとで別のフォルダーやアプリへドラッグ。ファイルそのものではなく場所を記録します。 |
| **ツール** | 画像、音声、動画、PDF、文書を別の形式へ変換。元のファイルは上書きしません。文書変換には Microsoft Office または LibreOffice が必要です。 |
| **クイック設定** | 音量、出力デバイス、マイク、画面の明るさ、Wi-Fi、Bluetooth、機内モード、夜間モードなどを操作。詳細サウンド画面では、入出力機器、既定デバイスの役割、アプリごとの出力先、マイク / スピーカーテスト、診断を扱えます。 |
| **タスクマネージャー** | CPU、メモリ、GPU、ディスク、ネットワークの状況と、アプリ / プロセスの一覧を表示。並べ替え、絞り込み、タスク終了、スタートアップアプリの有効 / 無効切り替えができます。 |

タブの表示 / 非表示と順序は **設定 → タブ** で変更できます。ピルは全画面表示中には隠れ、最大化ウィンドウの下では細い表示に切り替わります。

> **日本向けの機能について:** 天気（Yahoo!天気 / 気象庁 / Open-Meteo）と電車情報（JR西日本・阪急）は日本向けです。電車情報は近畿（関西）の路線だけを対象とします。天気の地点検索自体はどの地域でも使えますが、Yahoo!天気と気象庁の情報源は日本向けです。

## スクリーンショット

| | |
|---|---|
| ![画面上端のピル](docs/screenshots-v22/island.png)<br>画面上端のピル | ![お気に入り](docs/screenshots-v22/favorites.png)<br>お気に入り |
| ![メモ（Markdownプレビュー）](docs/screenshots-v22/memo.png)<br>メモ（Markdownプレビュー） | ![カレンダー](docs/screenshots-v24/calendar.png)<br>カレンダー |
| ![クリップボード](docs/screenshots-v22/clipboard.png)<br>クリップボード | ![天気（Yahoo!天気）](docs/screenshots-v22/weather.png)<br>天気（Yahoo!天気） |

## 動画

<!-- TODO: docs/video/ に動画を追加してください。サムネイルも同じフォルダーに置けます。 -->
<details>
<summary>準備中 — 動画は <code>docs/video/</code> に追加予定です</summary>


</details>

## インストール

**Windows 11** 用です。exe はひとつだけで、展開やインストールは不要です。

1. [最新リリース](https://github.com/Samek86/ScrollPocket2/releases/latest) から `scrollpocket2.exe` をダウンロードします。
2. 好きなフォルダーに置き、実行します。管理者権限は不要です。
3. 画面上端にピルが表示されたら準備完了です。

既定ではサインイン時に自動で起動します。止める場合は、タスクトレイの ScrollPocket2 アイコンを右クリックして **設定** を開き、**Windows と同時に起動** をオフにしてください。

更新するときは、新しい exe を同じ場所に置いて置き換えます。設定と履歴は exe とは別のデータフォルダーに残ります。

### exe とデータを一緒に持ち運ぶ場合

exe と同じフォルダーに、空の `portable.txt` を置いてから起動してください。設定と履歴は `data\`、再生成できるキャッシュは `data\cache\` に保存されます。USB メモリーなどから使う場合は、このモードが便利です。

## 開き方

| 操作 | 動作 |
|---|---|
| モニター上端（上端から約 4 px）でホイールを**手前**に回す | 開く |
| 開いているときに上端でホイールを**奥**に回す | 閉じる |
| 閉じたピルをクリック | 開く |
| `Ctrl+Alt+S` | 開く / 閉じる |

上端ホイールと `Ctrl+Alt+S` は、ピルを非表示にしているときも使えます。**設定 → 動作** では「ホバーで開く」も選べます。閉じたピルを上端に沿ってドラッグすると、表示位置を変えられます。

## 初代データの引き継ぎ

**設定 → データとアプリ情報 → 初代バックアップを取り込む** から、次のいずれかを選べます。

- 初代 ScrollPocket のバックアップ **zip**
- バックアップの **フォルダー**
- `%APPDATA%\ScrollPocket` にある初代の **実データフォルダー**

zip には `manifest.txt` が必要です。フォルダーは `manifest.txt` がなくても初代の実データとして読み取れます。`%APPDATA%\ScrollPocket` が見つかった場合は、初回起動時に取り込むかどうか確認します。

`Config`、`FavoriteData`、`MemoVault`、`StickyNoteVault`、`Capture` などを引き継ぎます。取り込み前のデータは消さずに、データフォルダー内の `Backups\BeforeImport_<日時>` へ退避します。

## チームモード

既定ではオフです。共有のファイルサーバーを使う場合だけ、**設定 → チーム** でオンにし、`Team.yaml` と `Packs` フォルダーを含む共有フォルダーを指定します。

オンにすると、お気に入りの `team_*.yaml`、メモのチーム作業フォルダー、Todo とカレンダーの個人 / チーム切り替えが使えます。共有フォルダーは利用者自身が用意するもので、開発者のサーバーではありません。

## データの保存場所

通常の設定と履歴は **`%APPDATA%\ScrollPocket2`** にあります。再生成できるキャッシュは `%LOCALAPPDATA%\ScrollPocket2` です。**設定 → データとアプリ情報** からデータフォルダーを開けます。

| 種類 | データフォルダー内の場所 |
|---|---|
| アプリ設定 | `config.toml` |
| お気に入り | `FavoriteData\` |
| メモ | `MemoVault\`、`Config\MemoSetting.yaml` |
| Todo | `Config\TodoSetting.yaml` |
| カレンダー、祝日 | `Config\CalendarSetting.yaml`、`Config\CalendarHolidayCache.yaml` |
| スニペット、テンプレート | `Config\SnippetSetting.yaml`、`Config\TextTemplateSetting.yaml` |
| タイマー、付箋 | `Config\TimerSetting.yaml`、`Config\StickyNoteSetting.yaml`、`StickyNoteVault\` |
| クリップボード履歴 | `clipboard\` |
| キャプチャ | `Capture\`、`Config\CaptureSetting.yaml` |
| ファイルシェルフ、時計 | `shelf.json`、`clock.json` |
| 購読カレンダーのリンク | `calendars.json`（リンクは Windows アカウント向けに暗号化） |
| 初代データ取り込み前の退避 | `Backups\` |

ファイルシェルフはファイルの場所だけを記録し、ファイル本体をコピーしません。パスワードマネージャーからコピーした項目は、Windows アカウントだけが読めるよう暗号化されます。この記録をオフにする設定もあります。

## プライバシー

ScrollPocket2 にアカウント、広告、トラッカーはありません。メモ、予定、ファイル、クリップボード履歴などが開発者に送信されることはありません。

アプリ自身が行う主な通信は次のとおりです。天気と電車情報は、表示に必要な公開情報を取得します。利用状況の分析や追跡は行いません。

| 接続先 | タイミング | 送られるもの |
|---|---|---|
| **Yahoo!天気** | 天気を Yahoo!天気で取得するとき（既定） | 地点名、地域コード、または指定した天気ページ |
| **Open-Meteo** | Yahoo!天気の失敗時、地点の候補取得、または選択時 | 地点名、予報に必要な位置情報 |
| **気象庁** | 天気情報源に選んだとき | 地域コード |
| **JR西日本、阪急** | 電車情報タブを開いたとき、自動 / 手動更新時 | 公開運行情報の取得要求 |
| **内閣府** | 祝日一覧が空のとき、または年一度の更新時 | 公開祝日 CSV の取得要求 |
| **購読カレンダーの提供元** | iCal リンクを登録した後、30 分ごと | そのリンクによるカレンダー取得要求 |
| **利用者が選んだチームのファイルサーバー** | チームモードがオンのときだけ | 共有フォルダー内のチームデータへのアクセス |

これらのサービスには、通常の Web 通信と同様に IP アドレスが伝わります。各サービスのプライバシー方針が適用されます。お気に入りや各タブの「公式ページを開く」などを選んだ場合は、利用者の操作としてブラウザーが接続します。

## ビルド

Windows 上で、[Rust](https://rustup.rs/)（MSVC ツールチェーン）と Visual Studio の C++ ビルドツールを用意してください。

```powershell
git clone https://github.com/Samek86/ScrollPocket2
cd ScrollPocket2
cargo test
cargo build --release
```

完成した exe は `target\release\scrollpocket2.exe` です。C ランタイムは exe に静的にリンクされるため、別途ランタイムをインストールする必要はありません。

## ライセンス

**ScrollPocket2** は **GNU General Public License v3.0（GPL-3.0）** で配布されます。全文は [LICENSE](LICENSE) を参照してください。

本プロジェクトは **Rover1218 氏の [PixelPerch](https://github.com/Rover1218/PixelPerch)** を基に開発されています。PixelPerch は **MIT License** で提供されており、その著作権表示と許諾表示は [NOTICE](NOTICE) に保持しています。

```text
PixelPerch
Copyright (c) 2026 Rover1218
MIT License
```