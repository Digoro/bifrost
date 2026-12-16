# 브랜드 가이드: Bifrost · Gorae · Wally

세 도구는 같은 규칙으로 그려진 한 패밀리입니다. 로고나 아이콘을 새로 만들거나 고칠 때는 아래 규칙을 지키세요.

## 마크 규칙
- 틀(타일, 원) 없이 투명 배경. 점, 눈, 장식 요소를 추가하지 않는다.
- 굵기가 같은 둥근 선 하나로만 그린다. 100x100 기준 선 굵기 14, `stroke-linecap/linejoin: round`.
- 색은 가로 그라데이션(왼쪽 진함 → 오른쪽 옅음). SVG 안 gradient는 userSpaceOnUse, x1=4, x2=96.

| 도구 | 설명 | 그라데이션 |
|---|---|---|
| Bifrost | Alt+Tab 확장 | #2530F5 → #9AA3FF |
| Gorae | Docker 엔진 대체 | #0FC2A8 → #7BE8D6 |
| Wally | 작업 관리자 | #FF3D63 → #FF9AAE |

## 글꼴
- 워드마크(로고 글자): **Outfit SemiBold (600)**, 자간 -1.5%, 색 #10272E. 세 도구 모두 같은 크기 비율.
- 화면 제목: Outfit SemiBold, 자간 -1.5%. 한글 제목은 Outfit에 한글이 없으므로 아래 본문 글꼴의 Bold를 쓴다.
- 본문과 UI: 영문과 숫자는 Outfit이 아니라 본문 글꼴을 그대로 쓴다. 한글 본문은 **Noto Sans KR**(400/700) 또는 **Pretendard**.
- 라이선스: Outfit, Noto Sans KR, Pretendard 모두 SIL Open Font License 1.1이라 사내 도구와 상업용으로 사용 가능하다.
- 앱에 내장: `npm i @fontsource/outfit @fontsource/noto-sans-kr` 후 `import '@fontsource/outfit/600.css'` 처럼 필요한 굵기만 불러온다(CDN을 쓰지 말고 번들한다).
- `logo.svg`는 글자를 윤곽선으로 변환해 두었으므로 글꼴 설치 없이 그대로 렌더링된다. 로고 글자를 텍스트로 다시 쓰지 말고 이 파일을 쓴다.

## 파일
- `mark.svg`: 마크 단독(512 기준 벡터). 앱 아이콘과 트레이 아이콘의 원본.
- `logo.svg`: 마크 + 워드마크 가로형. README, 소개 화면, 설치 화면용.
- `icon-{16..512}.png`, `app.ico`: 투명 배경 래스터. ico에는 16/24/32/48/64/128/256 포함.
- `tauri-icons/`: Tauri가 요구하는 이름(32x32.png, 128x128.png, 128x128@2x.png, icon.png, icon.ico).

## 사용 시 주의
- 마크를 늘이거나 색을 바꾸지 말 것. 작은 크기(16px)에서는 마크만 쓰고 워드마크는 쓰지 않는다.
- 어두운 배경에서는 워드마크 색 #10272E 대신 흰색을 쓴다. 마크는 그대로 쓴다.
- Gorae 마크는 잠정안이다. 확정되면 mark.svg만 교체한다.
