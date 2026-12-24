# ローカルAPI（外部アプリ連携）

ScrollPocket2 は、同じPC上の他アプリ（デスクトップペットなど）向けに
読み取り専用のローカルAPIを提供します。既定はオフです。

## 有効化

設定 →「データとアプリ情報」→「外部アプリ連携（ローカルAPI）」をオンにし、
共有する範囲（予定 / Todo / 天気）を選びます。同じ画面の「連携トークン」を
コピーして、連携アプリ側に貼り付けてください。再発行すると古いトークンは
使えなくなります。トークンは DPAPI で暗号化して保存され、設定ファイルには
書かれません。

## 接続先の発見

起動中は `%LOCALAPPDATA%\ScrollPocket2\bridge.json` に
`{"port": N, "host": "127.0.0.1", "version": "...", "pid": ...}` が書かれ、
終了・オフで削除されます。トークンはこのファイルには含まれません。
サーバーは `127.0.0.1` のみにバインドします（LAN公開なし）。

## 認証

`/v1/health` 以外は `Authorization: Bearer <トークン>` が必要です。
範囲がオフのエンドポイントは 403 を返します。

## エンドポイント

| メソッド | パス | 範囲 | 内容 |
|---|---|---|---|
| GET | `/v1/health` | — | `{"ok":true,"app":"ScrollPocket2","version":"..."}` |
| GET | `/v1/schedule/upcoming?hours=24` | 予定 | `{"items":[{id,title,summary,start,end,all_day,category,memo}]}`。時刻付きは title が `HH:MM 題名`、start はローカル ISO 形式、終日は日付のみ |
| GET | `/v1/todos?status=open` | Todo | `{"todos":[{id,title,status,group,due,priority}]}`。status は `open`（既定）/ `done` / `all` |
| GET | `/v1/weather` | 天気 | `{"items":[{id,condition,place,temp_c,feels_c,high_c,low_c,precipitation,updated,cached}]}`。キャッシュが無ければ 503 |
| GET | `/v1/events` | いずれか | SSE。`ready` イベントの後、25秒ごとにハートビートコメント |

書き込み（Todo追加など）は提供しません。読み取り専用です。
予定・Todo は個人データのみで、チーム共有分は含みません。
天気は天気タブのキャッシュ（選択中の地域）を返します。
