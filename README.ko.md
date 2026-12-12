> [!NOTE]
> ScrollPocket2의 토대가 된 [PixelPerch](https://github.com/Rover1218/PixelPerch)의 원저작자 **Rover1218** 님께 진심으로 감사드립니다.

<p align="center">
  <sub><a href="README.md">日本語</a> · <a href="README.en.md">English</a> · <a href="README.ko.md">한국어</a></sub>
</p>

<div align="center">
  <img src="res/scrollpocket2-256.png" width="120" alt="ScrollPocket2 로고">

# ScrollPocket2

**화면 상단의 작은 필에서, 늘 쓰던 도구를 빠르게.**

Windows 11용, 설치 없이 exe 하나로 동작하는 정보 포켓입니다.

[![최신 릴리스](https://img.shields.io/github/v/release/Samek86/ScrollPocket2?include_prereleases&label=release&style=flat-square)](https://github.com/Samek86/ScrollPocket2/releases/latest)
[![Licence: GPL-3.0](https://img.shields.io/badge/licence-GPL--3.0-blue?style=flat-square)](LICENSE)
![Windows 11](https://img.shields.io/badge/Windows-11-0078D4?style=flat-square)

### [⬇ 최신 버전 다운로드](https://github.com/Samek86/ScrollPocket2/releases/latest)

</div>

화면 상단의 필에는 시각과 날짜가 표시됩니다. 상단에서 마우스 휠을 안쪽으로 돌리거나 필을 클릭하면 즐겨찾기, 메모, Todo, 캘린더, 스니펫, 텍스트 템플릿, 클립보드, 날씨, 열차 정보, 타이머, 스티키 노트, 시계, 캡처, 파일 셸프, 도구, 빠른 설정, 작업 관리자가 열립니다.

- **일본어가 기본.** 설정에서 English / 한국어로 전환할 수 있습니다.
- **exe 하나로 동작.** 설치 프로그램도 관리자 권한도 필요 없습니다.
- **초대 ScrollPocket에서 이사할 수 있습니다.** 백업 폴더 / zip 또는 `%APPDATA%\ScrollPocket`를 가져올 수 있습니다.
- **팀 이용도 선택 사항.** 끌 때는 팀용 UI도 공유 폴더 액세스도 없습니다.
- **데이터는 내 PC에.** 계정 등록, 광고, 사용 상황 추적이 없습니다.

[기능](#기능) · [스크린샷](#스크린샷) · [동영상](#동영상) · [설치](#설치) · [여는 방법](#여는-방법) · [초대 데이터 가져오기](#초대-데이터-가져오기) · [팀 모드](#팀-모드) · [데이터 저장 위치](#데이터-저장-위치) · [개인정보](#개인정보) · [빌드](#빌드) · [라이선스](#라이선스)

## 기능

| 탭 | 내용 |
|---|---|
| **즐겨찾기** | 초대 ScrollPocket의 `FavoriteData` 형식을 지원합니다. 탭과 폴더에 앱, 파일, URL 등을 등록하고 목록에서 열 수 있습니다. |
| **메모** | `MemoVault` 안의 Markdown 파일을 중첩 그룹으로 관리합니다. 편집, 미리보기, 필터링, Todo / 캘린더 보내기를 지원합니다. 삭제한 항목은 `.trash`로 옮겨집니다. |
| **Todo** | 그룹, 우선순위, 기한, 완료 상태를 관리합니다. 개인용과 팀 모드 시 공유용을 전환할 수 있습니다. |
| **캘린더** | 월 표시와 날별 일정, 미리 알림, 일본 공휴일을 지원합니다. Google Calendar, Outlook, Todoist의 비밀 iCal 링크를 읽기 전용으로 겹쳐 볼 수도 있습니다. |
| **스니펫** | 자주 쓰는 짧은 문장을 원클릭으로 복사합니다. `{TODAY:yyyy/MM/dd}` 같은 날짜 태그도 쓸 수 있습니다. |
| **텍스트 템플릿** | 범용 / 메일 템플릿을 관리합니다. 받는 사람, 제목, 본문 등의 항목을 입력해 복사하거나 삽입할 수 있고, 날짜 태그도 전개됩니다. |
| **클립보드** | 텍스트와 이미지의 복사 기록을 보관합니다. 고정, 필터링, 붙여넣기, 드래그 아웃이 가능합니다. 기록 수와 기록 켜기 / 끄기도 설정할 수 있습니다. |
| **날씨** | 기본은 **Yahoo! 날씨**. 실패 시 Open-Meteo, 선택에 따라 일본 기상청 정보도 씁니다. 여러 지점, 24시간 예보, 5일 예보를 지원합니다. |
| **열차 정보** | JR 서일본(긴키 지역)과 한큐의 공식 운행 정보를 표시합니다. 노선 필터링과 탭을 열어 둔 동안의 자동 업데이트를 지원합니다. |
| **타이머** | 카운트다운, 프리셋, 뽀모도로, 시각 지정 알람. 초대의 `TimerSetting.yaml`을 가져올 수 있습니다. |
| **스티키 노트** | 색 있는 점착 메모를 바탕화면에 붙일 수 있습니다. 위치, 크기, 색, 불투명도를 유지하고 다음 시작 시 다시 붙입니다. |
| **시계** | 초침이 있는 아날로그 시계, 디지털 시각, 날짜를 표시합니다. 둥근 바탕화면 시계도 둘 수 있습니다. |
| **캡처** | 범위, 창, 전체 화면을 촬영합니다. 기록에 저장, 쓰기, 바탕화면 고정이 가능합니다. |
| **파일 셸프(파일 포켓)** | 파일을 섬에 드롭해 맡기고, 나중에 다른 폴더나 앱으로 드래그합니다. 파일 자체가 아니라 위치를 기록합니다. |
| **도구** | 이미지, 오디오, 동영상, PDF, 문서를 다른 형식으로 변환합니다. 원본 파일은 덮어쓰지 않습니다. 문서 변환에는 Microsoft Office 또는 LibreOffice가 필요합니다. |
| **빠른 설정** | 볼륨, 출력 장치, 마이크, 화면 밝기, Wi-Fi, 블루투스, 비행기 모드, 야간 모드 등을 조작합니다. 상세 사운드 화면에서는 입출력 기기, 기본 장치 역할, 앱별 출력 대상, 마이크 / 스피커 테스트, 진단을 다룹니다. |
| **작업 관리자** | CPU, 메모리, GPU, 디스크, 네트워크 상태와 앱 / 프로세스 목록을 표시합니다. 정렬, 필터링, 작업 끝내기, 시작 앱 활성화 / 비활성화가 가능합니다. |

탭 표시 / 숨기기와 순서는 **설정 → 탭**에서 변경할 수 있습니다. 필은 전체 화면 표시 중에는 숨고, 최대화 창 아래에서는 가는 표시로 바뀝니다.

> **일본 중심 기능 안내:** 날씨(Yahoo! 날씨 / 일본 기상청 / Open-Meteo)와 열차 정보(JR 서일본・한큐)는 일본 중심입니다. 열차 정보는 긴키(간사이) 노선만 다룹니다. 날씨 지점 검색 자체는 어느 지역에서나 동작하지만, Yahoo! 날씨와 일본 기상청 정보원은 일본 중심입니다.

## 스크린샷

| | |
|---|---|
| ![화면 상단의 필](docs/screenshots-v22/island.png)<br>화면 상단의 필 | ![즐겨찾기](docs/screenshots-v22/favorites.png)<br>즐겨찾기 |
| ![메모 (Markdown 미리보기)](docs/screenshots-v22/memo.png)<br>메모 (Markdown 미리보기) | ![캘린더](docs/screenshots-v23/calendar.png)<br>캘린더 |
| ![클립보드](docs/screenshots-v22/clipboard.png)<br>클립보드 | ![날씨 (Yahoo!天気)](docs/screenshots-v22/weather.png)<br>날씨 (Yahoo!天気) |

## 동영상

<!-- TODO: docs/video/에 동영상을 추가하세요. 썸네일도 같은 폴더에 둘 수 있습니다. -->
<details>
<summary>준비 중 — 동영상은 <code>docs/video/</code>에 추가될 예정입니다</summary>


</details>

## 설치

**Windows 11**용입니다. exe 하나뿐이며 압축 해제나 설치가 필요 없습니다.

1. [최신 릴리스](https://github.com/Samek86/ScrollPocket2/releases/latest)에서 `scrollpocket2.exe`를 다운로드합니다.
2. 좋아하는 폴더에 두고 실행합니다. 관리자 권한은 필요 없습니다.
3. 화면 상단에 필이 표시되면 준비 완료입니다.

기본적으로 로그인할 때 자동 시작합니다. 끄려면 작업 트레이의 ScrollPocket2 아이콘을 오른쪽 클릭해 **설정**을 열고 **Windows와 함께 시작**을 끄세요.

업데이트할 때는 새 exe를 같은 위치에 덮어쓰면 됩니다. 설정과 기록은 exe와 별도의 데이터 폴더에 남습니다.

### exe와 데이터를 함께 휴대하는 경우

exe와 같은 폴더에 빈 `portable.txt`를 두고 시작하세요. 설정과 기록은 `data\`, 재생성 가능한 캐시는 `data\cache\`에 저장됩니다. USB 메모리 등에서 쓸 때 이 모드가 편리합니다.

## 여는 방법

| 조작 | 동작 |
|---|---|
| 모니터 상단(상단에서 약 4px)에서 휠을 **안쪽**으로 돌림 | 열기 |
| 열려 있을 때 상단에서 휠을 **바깥쪽**으로 돌림 | 닫기 |
| 닫힌 필 클릭 | 열기 |
| `Ctrl+Alt+S` | 열기 / 닫기 |

상단 휠과 `Ctrl+Alt+S`는 필을 숨기고 있을 때도 쓸 수 있습니다. **설정 → 동작**에서는 「호버로 열기」도 고를 수 있습니다. 닫힌 필을 상단을 따라 드래그하면 표시 위치를 바꿀 수 있습니다.

## 초대 데이터 가져오기

**설정 → 데이터 및 앱 정보 → 초대 백업 가져오기**에서 다음 중 하나를 고를 수 있습니다.

- 초대 ScrollPocket의 백업 **zip**
- 백업 **폴더**
- `%APPDATA%\ScrollPocket`에 있는 초대의 **실데이터 폴더**

zip에는 `manifest.txt`가 필요합니다. 폴더는 `manifest.txt`가 없어도 초대 실데이터로 읽을 수 있습니다. `%APPDATA%\ScrollPocket`가 있으면 처음 시작할 때 가져올지 확인합니다.

`Config`, `FavoriteData`, `MemoVault`, `StickyNoteVault`, `Capture` 등을 가져옵니다. 가져오기 전 데이터는 지우지 않고 데이터 폴더의 `Backups\BeforeImport_<날짜 시간>`으로 옮겨 둡니다.

## 팀 모드

기본적으로 꺼져 있습니다. 공유 파일 서버를 쓰는 경우에만 **설정 → 팀**에서 켜고, `Team.yaml`과 `Packs` 폴더가 있는 공유 폴더를 지정합니다.

켜면 즐겨찾기의 `team_*.yaml`, 메모의 팀 작업 폴더, Todo와 캘린더의 개인 / 팀 전환을 쓸 수 있습니다. 공유 폴더는 사용자가 직접 준비하는 것이며 개발자 서버가 아닙니다.

## 데이터 저장 위치

보통 설정과 기록은 **`%APPDATA%\ScrollPocket2`**에 있습니다. 재생성 가능한 캐시는 `%LOCALAPPDATA%\ScrollPocket2`입니다. **설정 → 데이터 및 앱 정보**에서 데이터 폴더를 열 수 있습니다.

| 종류 | 데이터 폴더 내 위치 |
|---|---|
| 앱 설정 | `config.toml` |
| 즐겨찾기 | `FavoriteData\` |
| 메모 | `MemoVault\`, `Config\MemoSetting.yaml` |
| Todo | `Config\TodoSetting.yaml` |
| 캘린더, 공휴일 | `Config\CalendarSetting.yaml`, `Config\CalendarHolidayCache.yaml` |
| 스니펫, 템플릿 | `Config\SnippetSetting.yaml`, `Config\TextTemplateSetting.yaml` |
| 타이머, 스티키 노트 | `Config\TimerSetting.yaml`, `Config\StickyNoteSetting.yaml`, `StickyNoteVault\` |
| 클립보드 기록 | `clipboard\` |
| 캡처 | `Capture\`, `Config\CaptureSetting.yaml` |
| 파일 셸프, 시계 | `shelf.json`, `clock.json` |
| 구독 캘린더 링크 | `calendars.json` (링크는 Windows 계정용으로 암호화) |
| 초대 데이터 가져오기 전 대피 | `Backups\` |

파일 셸프는 파일 위치만 기록하고 파일 자체는 복사하지 않습니다. 비밀번호 관리자에서 복사한 항목은 Windows 계정만 읽을 수 있도록 암호화됩니다. 이 기록을 끄는 설정도 있습니다.

## 개인정보

ScrollPocket2에는 계정, 광고, 추적기가 없습니다. 메모, 일정, 파일, 클립보드 기록 등이 개발자에게 전송되지 않습니다.

앱 자체가 하는 주요 통신은 다음과 같습니다. 날씨와 열차 정보는 표시에 필요한 공개 정보를 가져옵니다. 사용 상황 분석이나 추적은 하지 않습니다.

| 연결 대상 | 시기 | 보내지는 것 |
|---|---|---|
| **Yahoo! 날씨** | 날씨를 Yahoo! 날씨로 가져올 때(기본) | 지점명, 지역 코드 또는 지정한 날씨 페이지 |
| **Open-Meteo** | Yahoo! 날씨 실패 시, 지점 후보 취득 또는 선택 시 | 지점명, 예보에 필요한 위치 정보 |
| **일본 기상청** | 날씨 정보원으로 선택했을 때 | 지역 코드 |
| **JR 서일본, 한큐** | 열차 정보 탭을 열었을 때, 자동 / 수동 업데이트 시 | 공개 운행 정보 취득 요청 |
| **내각부** | 공휴일 목록이 비었을 때 또는 연 1회 업데이트 시 | 공개 공휴일 CSV 취득 요청 |
| **구독 캘린더 제공처** | iCal 링크를 등록한 후 30분마다 | 그 링크에 의한 캘린더 취득 요청 |
| **사용자가 고른 팀 파일 서버** | 팀 모드가 켜져 있을 때만 | 공유 폴더 내 팀 데이터 액세스 |

이 서비스에는 일반 웹 통신과 마찬가지로 IP 주소가 전달됩니다. 각 서비스의 개인정보 방침이 적용됩니다. 즐겨찾기나 각 탭의 「공식 페이지 열기」 등을 고르면 사용자 조작으로서 브라우저가 접속합니다.

## 빌드

Windows에서 [Rust](https://rustup.rs/)(MSVC 툴체인)와 Visual Studio C++ 빌드 도구를 준비하세요.

```powershell
git clone https://github.com/Samek86/ScrollPocket2
cd ScrollPocket2
cargo test
cargo build --release
```

완성된 exe는 `target\release\scrollpocket2.exe`입니다. C 런타임은 exe에 정적으로 링크되므로 별도 런타임을 설치할 필요가 없습니다.

## 라이선스

**ScrollPocket2**는 **GNU General Public License v3.0(GPL-3.0)**으로 배포됩니다. 전문은 [LICENSE](LICENSE)를 참조하세요.

이 프로젝트는 **Rover1218 님의 [PixelPerch](https://github.com/Rover1218/PixelPerch)**를 바탕으로 개발되었습니다. PixelPerch는 **MIT License**로 제공되며, 그 저작권 표시와 허가 표시는 [NOTICE](NOTICE)에 보존하고 있습니다.

```text
PixelPerch
Copyright (c) 2026 Rover1218
MIT License
```