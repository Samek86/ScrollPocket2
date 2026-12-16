<p align="center"><img src="res/scrollpocket2-256.png" width="96" alt="ScrollPocket2"></p>

<h1 align="center">ScrollPocket2</h1>

<p align="center">화면 상단의 작은 필에서, 평소 도구를 바로.</p>

<p align="center"><a href="https://github.com/Samek86/ScrollPocket2/releases/latest"><img src="https://img.shields.io/badge/Windows용%20다운로드-0284C7?style=for-the-badge&logo=windows&logoColor=white" alt="Windows용 다운로드"></a></p>

> **ScrollPocket2는 [PixelPerch](https://github.com/Rover1218/PixelPerch)의 포크입니다** — 원작자 [Rover1218](https://github.com/Rover1218), 원본 레포: **https://github.com/Rover1218/PixelPerch**
>
> ScrollPocket2의 기초를 만들어 주신 Rover1218 님께 진심으로 감사드립니다. PixelPerch의 저작권 표시와 MIT 허가 표시는 [NOTICE](NOTICE)에 유지하고 있습니다.

<p align="center">
  <img src="https://img.shields.io/badge/platform-Windows%2011-0B1220" alt="Platform: Windows 11">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-0B1220" alt="License: GPL-3.0"></a>
  <img src="https://img.shields.io/badge/language-Rust-0B1220" alt="Language: Rust">
  <a href="https://github.com/Samek86/ScrollPocket2/releases/latest"><img src="https://img.shields.io/github/v/release/Samek86/ScrollPocket2?label=release&color=0284C7" alt="Latest release"></a>
</p>

<p align="center"><a href="README.md">日本語</a> | <a href="README.en.md">English</a> | <strong>한국어</strong></p>

<p align="center"><img src="docs/screenshots-20261217-ko/hero.png" alt="ScrollPocket2" width="760"></p>

ScrollPocket2는 화면 상단에 작은 필로 상주하는 정보 포켓입니다. 상단에서 마우스 휠을 굴리면 포켓이 열리고, 즐겨찾기·메모·캘린더·Todo·클립보드·날씨·전철 정보 등 16개 탭을 전환해 쓸 수 있습니다. 초대 ScrollPocket의 기능을 PixelPerch의 글래스 UI 위에 재현했습니다.

exe 하나로 동작하며 설치도 관리자 권한도 필요 없습니다. 설정과 데이터는 `%APPDATA%\ScrollPocket2`에 저장되고, 계정·광고·추적은 없습니다. 기본 언어는 일본어이며 설정에서 English / 한국어로 바꿀 수 있습니다.

## 기능

### 1. 상단 휠로 열기

닫혀 있을 때는 시간과 날짜의 작은 필만 상단에 남습니다. 모니터 상단(약 30px)에서 휠을 앞으로 굴리거나, 필을 클릭하거나, **Ctrl+Alt+S**로 엽니다. 열린 상태에서 상단 휠을 뒤로 굴리면 닫힙니다. 필을 숨겨도 휠과 단축키는 동작하고, 호버로 열기도 설정할 수 있습니다. 전체 화면에서는 숨고, 최대화 창 아래에서는 얇은 표시로 바뀝니다.

<p align="center"><img src="docs/screenshots-20261217-ko/island.png" alt="상단 휠로 열기" width="760"></p>

### 2. 즐겨찾기

폴더·파일·URL·원격 데스크톱을 탭과 폴더 트리로 정리해 클릭으로 엽니다. 초대 ScrollPocket의 `FavoriteData` 형식을 그대로 읽고 쓰므로 기존 데이터를 이어받을 수 있습니다. 팀 모드에서는 `team_*.yaml` 공유 즐겨찾기도 함께 보입니다.

<p align="center"><img src="docs/screenshots-20261217-ko/favorites.png" alt="즐겨찾기" width="760"></p>

### 3. 메모

`MemoVault` 안의 Markdown 파일을 중첩 그룹으로 관리합니다. 편집과 앱 내 미리보기(WebView2 불필요), 필터, 드래그 앤 드롭 정렬, Todo/캘린더로 보내기를 지원합니다. 삭제한 항목은 `.trash`로 이동합니다.

<p align="center"><img src="docs/screenshots-20261217-ko/memo.png" alt="메모" width="760"></p>

### 4. 캘린더

월 표시와 날짜별 일정, 일본·한국·미국 공휴일, 리마인더를 지원합니다. 공휴일은 **설정 → 캘린더**에서 국가별로 고를 수 있습니다(일본은 내각부, 한국·미국은 Nager.Date). 오늘은 숫자 원, 선택한 날은 얇은 테두리, 일정은 카테고리 색 점과 칩으로 표시합니다. Google Calendar·Outlook·Todoist의 비밀 iCal 링크를 읽기 전용으로 겹쳐 볼 수도 있습니다. 캘린더·Todo·타이머·메모지·열차 운행 이상·파일 변환 실패 알람은 화면 중앙의 최상위 창으로 알려주며, **설정 → 팝업**에서 아일랜드 표시로 되돌릴 수 있습니다.

<p align="center"><img src="docs/screenshots-20261217-ko/calendar.png" alt="캘린더" width="760"></p>

### 5. Todo

그룹·우선순위·기한·완료 상태를 관리하고 기한 알림을 보냅니다. 개인용과 팀 공유용을 전환할 수 있으며, 초대의 `TodoSetting.yaml` 형식을 그대로 씁니다.

<p align="center"><img src="docs/screenshots-20261217-ko/todo.png" alt="Todo" width="760"></p>

### 6. 클립보드

텍스트와 이미지 복사 히스토리를 유지하고, 핀 고정·필터·서식 없이 붙여넣기·드래그 아웃이 됩니다. 히스토리 상한과 기록 온/오프는 설정할 수 있고, 비밀번호 관리자에서 복사한 항목은 암호화해 저장합니다.

<p align="center"><img src="docs/screenshots-20261217-ko/clipboard.png" alt="클립보드" width="760"></p>

### 7. 텍스트 템플릿

일반/메일 템플릿을 태그와 검색으로 정리하고, 항목별 또는 전체를 복사하거나 쓰던 앱에 삽입할 수 있습니다. 본문에 `{TODAY:yyyy/MM/dd}`, `{NOW:yyyy/MM/dd HH:mm}`, 키 없는 `{yyyy/MM/dd}` 등을 적으면 복사/삽입할 때 해당 날짜·시각으로 바뀝니다. 예전 상용구 탭 데이터는 템플릿을 처음 열 때 자동으로 가져옵니다.

<p align="center"><img src="docs/screenshots-20261217-ko/template.png" alt="텍스트템플릿" width="760"></p>

### 8. 날씨와 전철 정보 (일본 기준)

날씨는 기본 **Yahoo!天気**(실패 시 Open-Meteo, 선택 시 기상청)에서 현재·시간별·7일 예보를 표시합니다. 전철 정보는 JR西日本(近畿エリア)과 阪急 운행 정보를 표시하며 선택한 노선은 자동 새로고침하고 정상 운행이 아니게 되면 알려줍니다. 둘 다 공개 정보를 HTTP로 직접 가져오고 WebView2는 쓰지 않습니다. **날씨와 전철 정보는 일본 기준 기능입니다**(전철은 近畿 노선만).

<p align="center"><img src="docs/screenshots-20261217-ko/weather.png" alt="날씨와 전철 정보 (일본 기준)" width="760"></p>

<p align="center"><img src="docs/screenshots-20261217-ko/train.png" alt="Train" width="760"></p>

### 9. 빠른 설정과 상세 오디오

볼륨·출력 장치·마이크·밝기·Wi-Fi·Bluetooth 등을 포켓에서 조작합니다. 상세 사운드 화면에서는 역할별 기본 장치(콘솔/멀티미디어/통신), 앱별 출력 할당, 마이크 개인정보와 레벨, 테스트 음과 진단까지 다룹니다. Windows 빠른 설정으로 안 고쳐지는 Teams 스피커/마이크 문제를 위한 화면입니다.

<p align="center"><img src="docs/screenshots-20261217-ko/controls.png" alt="빠른 설정과 상세 오디오" width="760"></p>

### 10. 부전과 시계

색상 부전을 데스크톱에 붙이고 위치·크기·색·투명도를 다음 실행 때 복원합니다. 초침 있는 아날로그 시계는 둥근 데스크톱 시계로도 둘 수 있습니다.

<p align="center"><img src="docs/screenshots-20261217-ko/clock.png" alt="부전과 시계" width="760"></p>

<p align="center"><img src="docs/screenshots-20261217-ko/sticky.png" alt="부전" width="760"></p>

### 11. 캡처와 파일포켓

영역·창·전체 화면을 캡처해 히스토리 저장, 펜 그리기, 데스크톱 핀 고정이 됩니다. 파일포켓(파일 셸프)은 파일을 드롭해 맡겨 두고 다른 곳으로 드래그할 수 있으며, 파일 본체가 아닌 위치만 기록합니다.

<p align="center"><img src="docs/screenshots-20261217-ko/capture.png" alt="캡처와 파일포켓" width="760"></p>

### 12. 팀 모드 (선택)

기본은 개인 모드이고 팀 UI는 보이지 않습니다. **설정 → 팀**에서 켜고 파일서버 공유 폴더를 지정하면 즐겨찾기·메모·Todo·캘린더를 팀과 공유할 수 있습니다. 공유 폴더는 사용자 본인의 것이며 개발자 서버는 없습니다.

### 13. 초대 ScrollPocket에서 가져오기

**설정 → 데이터와 앱 정보 → 초대 백업 가져오기**에서 백업 zip, 폴더, 또는 `%APPDATA%\ScrollPocket` 실데이터를 선택합니다. 그 폴더가 있으면 첫 실행 때 가져올지 묻습니다. 가져오기 전 데이터는 `Backups\BeforeImport_<일시>`에 백업합니다.

<sub>데모 데이터로 촬영한 스크린샷입니다.</sub>

## 설치

**Windows 11**용입니다. [최신 릴리스](https://github.com/Samek86/ScrollPocket2/releases/latest)에서 `scrollpocket2.exe`를 받아 원하는 폴더에 두고 실행하세요. 관리자 권한은 필요 없습니다. 기본으로 로그인 시 자동 시작합니다(**설정 → Windows와 함께 시작**에서 끄기).

exe 옆에 빈 `portable.txt`를 두면 설정과 히스토리를 `data\`에 저장하는 포터블 모드가 됩니다. 업데이트는 exe 교체만으로 됩니다. 시작할 때 GitHub 최신 정식 버전을 최대 24시간에 한 번 확인하고, 새 버전이 있을 때만 알립니다. 승인하면 `scrollpocket2.exe.sha256`으로 검증한 뒤 exe를 교체하고 재시작합니다. **설정 → 데이터 및 정보**에서 자동 확인을 끄거나 수동으로 확인할 수 있습니다.

## 데이터와 개인정보

설정과 히스토리는 **`%APPDATA%\ScrollPocket2`**, 캐시는 `%LOCALAPPDATA%\ScrollPocket2`입니다. 계정·광고·추적기가 없고, 메모나 히스토리가 개발자에게 전송되지 않습니다.

앱 자체 통신은 업데이트 확인(GitHub Releases), 날씨(Yahoo!天気/Open-Meteo/기상청), 전철 정보(JR西日本·阪急), 공휴일(일본은 내각부, 한국·미국은 Nager.Date), 등록한 구독 캘린더, 팀 모드일 때의 공유 폴더 접근뿐입니다.

## 빌드

Windows에서 [Rust](https://rustup.rs/)(MSVC)와 Visual Studio C++ 빌드 도구를 준비하세요.

```powershell
git clone https://github.com/Samek86/ScrollPocket2
cd ScrollPocket2
cargo test
cargo build --release
```

## 라이선스

**GNU General Public License v3.0(GPL-3.0)**으로 배포됩니다. 전문은 [LICENSE](LICENSE)를 참조하세요. 이 프로젝트는 **Rover1218 님의 [PixelPerch](https://github.com/Rover1218/PixelPerch)**(MIT License)를 기반으로 하며, 그 표시는 [NOTICE](NOTICE)에 유지하고 있습니다.
