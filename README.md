<p align="center"><img src="res/scrollpocket2-256.png" width="96" alt="ScrollPocket2"></p>

<h1 align="center">ScrollPocket2</h1>

<p align="center">画面上端の小さなピルから、いつもの道具をさっと。</p>

<p align="center"><a href="https://github.com/Samek86/ScrollPocket2/releases/latest"><img src="https://img.shields.io/badge/Windows%20用にダウンロード-0284C7?style=for-the-badge&logo=windows&logoColor=white" alt="Windows 用にダウンロード"></a></p>

> **ScrollPocket2 は [PixelPerch](https://github.com/Rover1218/PixelPerch) のフォークです** — 原作者 [Rover1218](https://github.com/Rover1218) 氏、原リポジトリ: **https://github.com/Rover1218/PixelPerch**
>
> ScrollPocket2 の礎を築いてくださった Rover1218 氏に、心より感謝いたします。PixelPerch の著作権表示と MIT 許諾表示は [NOTICE](NOTICE) に保持しています。

<p align="center">
  <img src="https://img.shields.io/badge/platform-Windows%2011-0B1220" alt="Platform: Windows 11">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-0B1220" alt="License: GPL-3.0"></a>
  <img src="https://img.shields.io/badge/language-Rust-0B1220" alt="Language: Rust">
  <a href="https://github.com/Samek86/ScrollPocket2/releases/latest"><img src="https://img.shields.io/github/v/release/Samek86/ScrollPocket2?label=release&color=0284C7" alt="Latest release"></a>
</p>

<p align="center"><strong>日本語</strong> | <a href="README.en.md">English</a> | <a href="README.ko.md">한국어</a></p>

<p align="center"><img src="docs/screenshots-20261217-ja/hero.png" alt="ScrollPocket2" width="760"></p>

ScrollPocket2 は、画面上端に小さなピルとして常駐する情報ポケットです。上端でマウスホイールを回すとポケットが開き、お気に入り、メモ、カレンダー、Todo、クリップボード、天気、電車情報など 16 のタブを切り替えて使えます。初代 ScrollPocket の機能を、PixelPerch のグラス UI の上に再現しました。

exe ひとつで動作し、インストーラーも管理者権限も不要です。設定とデータは `%APPDATA%\ScrollPocket2` に保存され、アカウント登録、広告、利用状況の追跡はありません。日本語が基本で、設定から English / 한국어 に切り替えられます。

## 機能

### 1. 上端ホイールで開く

閉じているときは時刻と日付の小さなピルだけが上端に残ります。モニター上端（約 30 px）でホイールを手前に回すか、ピルをクリックするか、**Ctrl+Alt+S** で開きます。開いているときに上端でホイールを奥に回すと閉じます。ピルを非表示にしてもホイールとショートカットは使え、「ホバーで開く」も設定できます。全画面表示中は隠れ、最大化ウィンドウの下では細い表示に切り替わります。

<p align="center"><img src="docs/screenshots-20261217-ja/island.png" alt="上端ホイールで開く" width="760"></p>

### 2. お気に入り

フォルダー、ファイル、URL、リモートデスクトップをタブとフォルダーツリーで整理し、クリックで開きます。初代 ScrollPocket の `FavoriteData` 形式をそのまま読み書きするので、初代のデータを引き継げます。チームモードでは `team_*.yaml` の共有お気に入りも並びます。

<p align="center"><img src="docs/screenshots-20261217-ja/favorites.png" alt="お気に入り" width="760"></p>

### 3. メモ

`MemoVault` 内の Markdown ファイルを入れ子のグループで管理します。編集とプレビュー（アプリ内レンダリング、WebView2 不要）、絞り込み、ドラッグ＆ドロップでの並べ替え、Todo / カレンダーへの送信に対応。削除した項目は `.trash` へ移ります。

<p align="center"><img src="docs/screenshots-20261217-ja/memo.png" alt="メモ" width="760"></p>

### 4. カレンダー

月表示と日ごとの予定、日本・韓国・米国の祝日、リマインダーに対応。祝日は **設定 → カレンダー** で国ごとに選べます（日本は内閣府、韓国・米国は Nager.Date）。今日は数字の円、選択日は細い枠、予定はカテゴリ色の点とチップで表示します。Google Calendar、Outlook、Todoist の秘密の iCal リンクを読み取り専用で重ねることもできます。カレンダー・Todo・タイマー・付箋・電車の運行異常・ファイル変換失敗のアラームは画面中央の最前面ウィンドウで知らせます（**設定 → ポップアップ** でアイランド表示に戻せます）。

<p align="center"><img src="docs/screenshots-20261217-ja/calendar.png" alt="カレンダー" width="760"></p>

### 5. Todo

グループ、優先度、期限、完了状態を管理します。期限が近づくと通知し、個人用とチーム共有用を切り替えられます。初代の `TodoSetting.yaml` 形式をそのまま使います。

<p align="center"><img src="docs/screenshots-20261217-ja/todo.png" alt="Todo" width="760"></p>

### 6. クリップボード

テキストや画像のコピー履歴を保持し、ピン留め、絞り込み、書式なし貼り付け、ドラッグアウトができます。履歴の上限や記録のオン / オフは設定できます。パスワードマネージャーからコピーした項目は暗号化して保存します。

<p align="center"><img src="docs/screenshots-20261217-ja/clipboard.png" alt="クリップボード" width="760"></p>

### 7. テキストテンプレート

一般／メール用のテンプレートを、タグと検索で整理できます。項目別または全文をコピーでき、前面のアプリへ挿入することもできます。本文に `{TODAY:yyyy/MM/dd}`、`{NOW:yyyy/MM/dd HH:mm}`、キー無しの `{yyyy/MM/dd}` などと書くと、コピー／挿入時にその日の日付・時刻へ置き換わります。以前の定型文タブのデータは、テンプレートを最初に開いたときに自動で取り込まれます。

<p align="center"><img src="docs/screenshots-20261217-ja/template.png" alt="テキストテンプレート" width="760"></p>

### 8. 天気と電車情報（日本向け）

天気は既定で **Yahoo!天気**（失敗時は Open-Meteo、選択により気象庁）から、現在・時間別・7 日間を表示します。電車情報は JR西日本（近畿エリア）と阪急の運行情報を表示し、選んだ路線は自動更新し、平常運転でなくなったら知らせます。どちらも公開情報を HTTP で直接取得し、WebView2 は使いません。**天気と電車情報は日本向けの機能です**（電車は近畿の路線のみ）。

<p align="center"><img src="docs/screenshots-20261217-ja/weather.png" alt="天気と電車情報（日本向け）" width="760"></p>

<p align="center"><img src="docs/screenshots-20261217-ja/train.png" alt="Train" width="760"></p>

### 9. クイック設定と詳細オーディオ

音量、出力デバイス、マイク、明るさ、Wi-Fi、Bluetooth などをポケットから操作できます。詳細サウンド画面では、役割ごとの既定デバイス（コンソール / マルチメディア / 通信）、アプリごとの出力先、マイクのプライバシーとレベル、テスト音と診断まで扱えます。Teams のスピーカー / マイクが Windows のクイック設定で直らないときのための画面です。

<p align="center"><img src="docs/screenshots-20261217-ja/controls.png" alt="クイック設定と詳細オーディオ" width="760"></p>

### 10. 付箋と時計

色付きの付箋をデスクトップに貼り、位置・サイズ・色・不透明度を次回起動時に復元します。秒針付きアナログ時計は丸いデスクトップ時計としても置けます。

<p align="center"><img src="docs/screenshots-20261217-ja/clock.png" alt="付箋と時計" width="760"></p>

<p align="center"><img src="docs/screenshots-20261217-ja/sticky.png" alt="付箋" width="760"></p>

### 11. キャプチャとファイルポケット

範囲・ウィンドウ・全画面を撮影し、履歴保存、ペン書き込み、デスクトップへのピン留めができます。ファイルポケット（ファイルシェルフ）はファイルをドロップして預かり、別の場所へドラッグできます。ファイル本体ではなく場所だけを記録します。

<p align="center"><img src="docs/screenshots-20261217-ja/capture.png" alt="キャプチャとファイルポケット" width="760"></p>

### 12. チームモード（任意）

既定は個人モードで、チーム用 UI は表示されません。**設定 → チーム** でオンにし、ファイルサーバーの共有フォルダーを指定すると、お気に入り、メモ、Todo、カレンダーをチームで共有できます。共有フォルダーは利用者自身が用意するもので、開発者のサーバーではありません。

### 13. 初代 ScrollPocket からの引っ越し

**設定 → データとアプリ情報 → 初代バックアップを取り込む** から、バックアップ zip、フォルダー、または `%APPDATA%\ScrollPocket` の実データを選べます。`%APPDATA%\ScrollPocket` が見つかれば初回起動時に確認します。取り込み前のデータは `Backups\BeforeImport_<日時>` へ退避します。

<sub>デモデータで撮影したスクリーンショットです。</sub>

## インストール

**Windows 11** 用です。[最新リリース](https://github.com/Samek86/ScrollPocket2/releases/latest) から `scrollpocket2.exe` をダウンロードし、好きなフォルダーに置いて実行してください。管理者権限は不要です。既定ではサインイン時に自動起動します（**設定 → Windows と同時に起動** でオフ）。

exe と同じフォルダーに空の `portable.txt` を置くと、設定と履歴を `data\` に保存するポータブルモードになります。更新は新しい exe への置き換えだけです。起動時に GitHub の最新正式版を最大で 24 時間に 1 回確認し、新しいバージョンがあるときだけ知らせます。承認すると `scrollpocket2.exe.sha256` で検証してから置き換えて再起動します。**設定 → データとアプリ情報** で自動確認を切ったり、手動で確認したりできます。

## データとプライバシー

通常の設定と履歴は **`%APPDATA%\ScrollPocket2`**、キャッシュは `%LOCALAPPDATA%\ScrollPocket2` です。アカウント、広告、トラッカーはなく、メモや履歴が開発者に送信されることはありません。

アプリ自身の通信は、更新確認（GitHub Releases）、天気（Yahoo!天気 / Open-Meteo / 気象庁）、電車情報（JR西日本・阪急）、祝日（日本は内閣府、韓国・米国は Nager.Date）、登録した購読カレンダー、チームモード時の共有フォルダーへのアクセスだけです。

## ビルド

Windows 上で [Rust](https://rustup.rs/)（MSVC）と Visual Studio の C++ ビルドツールを用意してください。

```powershell
git clone https://github.com/Samek86/ScrollPocket2
cd ScrollPocket2
cargo test
cargo build --release
```

## ライセンス

**GNU General Public License v3.0（GPL-3.0）** で配布されます。全文は [LICENSE](LICENSE) を参照してください。本プロジェクトは **Rover1218 氏の [PixelPerch](https://github.com/Rover1218/PixelPerch)**（MIT License）を基に開発されており、その表示は [NOTICE](NOTICE) に保持しています。
