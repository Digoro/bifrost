<p align="center">
  <img src="docs/bifrost/logo.svg" alt="Bifrost" height="96">
</p>

<hr>

<p align="center"><b>Alt+Tab 확장</b> · 떠 있는 창만 골라, 미리 보고 바로 전환.</p>

Bifrost는 Windows의 Alt+Tab을 그대로 가져와 더 쓰기 편하게 바꾼 가벼운 창 전환기입니다. 최소화한 창은 빼고 지금 화면에 보이는 창만 보여 주고, 전환하는 중에 바로 검색하고 창을 닫거나 최소화할 수 있습니다. 창이 많아지면 미리보기를 줄이거나 아이콘·제목 목록으로 알아서 바꿔 화면에 맞춥니다.

Rust와 Win32 API만으로 만들어 실행 파일이 약 270KB이고, 설치 없이 `bifrost.exe` 하나로 동작합니다. 입력이 없을 때는 메시지를 기다리기만 합니다.

## 다운로드

[**최신 릴리즈에서 bifrost.exe 받기**](https://github.com/Digoro/bifrost/releases/latest) — 받은 파일을 실행하면 트레이에 상주합니다. 직접 빌드하려면 아래 [설치와 빌드](#설치와-빌드)를 참고하세요.

<p align="center">
  <img src="docs/screenshots/sw-thumbs-dark.png" alt="Bifrost 전환 화면 (다크, 실시간 미리보기)" width="860">
</p>

> 이미지는 샘플 창 목록을 앱의 실제 그리기 코드로 렌더링한 것입니다. 실제로 쓸 때 카드 안의 미리보기는 각 창의 **실시간 화면**입니다.

## 화면

세 가지 보기 방식을 지원하고 라이트·다크 테마를 모두 지원합니다.

| 실시간 미리보기 (라이트) | 앱 아이콘 | 제목만 보기 |
|---|---|---|
| <img width="400" src="docs/screenshots/sw-thumbs-light.png" alt="미리보기 라이트"> | <img width="400" src="docs/screenshots/sw-icons-dark.png" alt="아이콘 보기"> | <img width="400" src="docs/screenshots/sw-titles-dark.png" alt="제목만 보기"> |

설정 창은 변경 즉시 저장되고 바로 적용됩니다.

| 다크 | 라이트 |
|---|---|
| <img width="400" src="docs/screenshots/set-dark.png" alt="설정 다크"> | <img width="400" src="docs/screenshots/set-light.png" alt="설정 라이트"> |

## 주요 기능

| 기능 | 설명 |
|---|---|
| 실시간 미리보기 | DWM 썸네일로 각 창의 현재 모습을 보여 줍니다. 창 제목과 아이콘은 카드 위쪽에 둡니다. |
| 보기 방식 3종 | 미리보기 / 앱 아이콘 / 제목만. 설정 창에서 모양을 미리 보고 고릅니다. |
| 자동 축소 | 창이 많아지면 미리보기를 줄이고, 그래도 안 들어가면 아이콘, 그다음 제목 목록으로 전환합니다. 켜고 끌 수 있습니다. |
| 검색 | 전환 중에 글자를 입력하면 제목으로 필터링합니다. 한글 입력도 됩니다. |
| 창 닫기 | 전환 중 지정한 키(기본 Delete), 마우스 가운데 버튼, 카드 우상단의 ✕ 버튼으로 선택한 창을 닫습니다. |
| 창 최소화 | 전환 중 지정한 키(기본 Home) 또는 카드 우상단의 — 버튼으로 선택한 창을 최소화합니다. |
| 최소화 창 포함 | 기본은 제외입니다. 포함하면 흐리게 표시합니다. |
| 전체 보기 | 최소화 창을 제외하도록 설정했어도 `Alt` + `` ` ``(설정에서 변경·해제)를 누르면 최소화한 창과 다른 모니터의 창까지 모두 보여 줍니다. 전환 중에 다시 누를 때마다 켜고 끕니다. |
| 현재 모니터만 | 마우스가 있는 모니터의 창만 보여 줍니다. |
| 단축키 설정 | 전환 키 조합(Alt 또는 Ctrl + Tab, `, Space, Q, E), 전체 보기·닫기·최소화 키는 목록에서 고르거나 **직접 지정**(원하는 키를 눌러 등록)할 수 있습니다. |
| 테마 | 시스템 설정을 따르거나 라이트·다크를 직접 고릅니다. |
| 빠른 전환 | 90ms 안에 끝나는 짧은 Alt+Tab은 화면을 띄우지 않고 바로 전환합니다. |
| 자동 실행 | Windows 시작 시 자동으로 실행하는 옵션이 있습니다. |

## 사용법

실행하면 트레이에 아이콘이 생기고 바로 Alt+Tab을 가로챕니다. 트레이 아이콘을 더블클릭하면 설정이, 우클릭하면 메뉴(설정, 종료)가 열립니다.

| 동작 | 키 / 입력 |
|---|---|
| 전환 화면 열기, 다음 창 | `Alt` + `Tab` |
| 최소화 창까지 전체 보기 | `Alt` + `` ` `` (설정에서 변경). 전환 화면이 열린 상태에서는 누를 때마다 전체 목록 켜기 / 끄기 |
| 이전 창 | `Alt` + `Shift` + `Tab`, `←` `↑` |
| 다음 창 | `→` `↓` |
| 선택한 창으로 전환 | `Alt`를 뗍니다 (또는 카드를 클릭) |
| 취소 | `Esc` |
| 선택한 창 닫기 | `Delete` (설정에서 변경), 카드 우상단 ✕ 버튼, 카드를 마우스 가운데 버튼으로 클릭 |
| 선택한 창 최소화 | `Home` (설정에서 변경), 카드 우상단 — 버튼 |
| 검색 시작 | 글자·숫자 키 또는 `/` |
| 검색 중 이동 / 확정 / 취소 | `↑` `↓` `Tab` / `Enter` / `Esc` |

검색을 시작하면 `Alt`를 떼도 전환 화면이 유지되고, 이후에는 평소처럼 입력하면 됩니다. 입력이 한글 모드일 때는 첫 키가 검색 모드로 들어가는 데에만 쓰이므로 한 번 더 입력해 주세요.

## 설정

설정 창의 변경 내용은 `%APPDATA%\bifrost\settings.ini`에 저장됩니다. 파일을 직접 고쳐도 됩니다.

```ini
view=thumbnails          # thumbnails | icons | titles
auto_scale=true
include_minimized=false
monitor_only=false
theme=system             # system | light | dark
trigger_modifier=alt     # alt | ctrl
trigger_key=Tab          # Tab ` Space Q E, 그 밖에 A-Z, 0-9, F1-F12도 직접 적으면 동작
close_key=Delete         # Delete W X End Insert, 그 밖에 A-Z, 0-9, F1-F12, Backspace, 0x75 같은 가상 키 코드
minimize_key=Home        # 닫기 키와 같은 형식 (Home M N PageDown PageUp ...)
all_key=`                # 전체 보기 키. 같은 형식이고, 끄려면 사용 안 함
```

실행 옵션

| 옵션 | 설명 |
|---|---|
| `--settings` | 시작하면서 설정 창을 엽니다. |
| `--render-settings 파일.bmp [--light]` | 설정 창을 파일로 그립니다 (문서 캡처용). |
| `--render-switcher 파일.bmp [--light] [--view thumbs\|icons\|titles]` | 샘플 목록으로 전환 화면을 파일로 그립니다 (문서 캡처용). |

## 설치와 빌드

릴리스 빌드 결과물은 단일 실행 파일입니다. 설치 과정 없이 `bifrost.exe`를 실행하면 됩니다.

```powershell
cargo build --release
# target\release\bifrost.exe
```

빌드 요구 사항

- 최신 stable Rust와 MSVC 툴체인 (개발은 Rust 1.100에서 했습니다)
- Windows SDK (`rc.exe`): 아이콘과 매니페스트를 exe에 넣는 데 `embed-resource`가 사용합니다.
- 실행 환경: Windows 10 이상. 제목 표시줄 색 연동과 둥근 모서리는 Windows 11에서 더 잘 보입니다.

의존성은 `windows-sys` 하나이고(빌드 전용으로 `embed-resource`), 릴리스 프로필은 `opt-level = "z"`, LTO, `panic = "abort"`, 심볼 제거를 사용합니다.
