# @ergane/assets

브랜드 에셋 **단일 원본**. agent 로고·Ergane 마크·모델 색을 여기 한 곳에서만 관리한다.

- `logos/{claude,codex,agy,opencode,hermes}.svg` — agent 공식 로고 (멀티컬러 브랜드 아트).
- `brand/icon-source.svg` — 아이콘 원화 전체. 흰색·검은색·남색(`#263a6e`) 세 단색이다.
- `brand/icon-light.svg` — 밝은 바탕 메인 아이콘. 배경은 옅은 흰색 그라데이션이다. 1024 캔버스에 824 타일(사방 여백 100), 모서리는 macOS 27 시스템 아이콘에 맞춘 연속 곡률 214.
- `brand/icon-dark.svg` — 어두운 바탕 메인 아이콘. 인물 바깥 배경이 어두운 그라데이션이다. 여백과 모서리는 `icon-light.svg`와 같다.
- `brand/Ergane.icon` — macOS 앱 아이콘(Icon Composer 문서). `tauri.conf.json`이 직접 가리킨다. 옛 macOS용 `icons/icon.icns`와 마켓 아이콘은 `icon-light.svg`에서 뽑는다. 인물 층 하나에 밝은 · 어두운 배경을 나눠 두어 시스템 모드에 따라 바뀐다. 여백 · 모서리 · 테두리 빛은 시스템이 넣는다.
- `brand/icon-{light,dark}.png` — 위 두 SVG의 512px 래스터. README 로고가 쓴다(README는 마켓에도 실리고 마켓은 SVG를 받지 않는다).
- `brand/mark-mono.svg` — 활동 막대 마크 (currentColor 단색). 테마 색 하나로 칠해진다. 머리를 채우고 얼굴과 잎 관을 비운 그림이다.
- `brand/mark-{light,dark}.svg` — 같은 그림에 밝은 · 어두운 테마용 색을 넣은 것.
- `colors.json` — 모델 색 단일 정의 `{ claude, codex, agy, opencode, hermes }`.
- `colors.light.json` — 밝은 테마에서 다른 색을 쓰는 모델만 적는다.

## 소비 방식

- **extension (vsce)**: 런타임에 자기 폴더의 파일 경로를 찾으므로 `esbuild.mjs`가 빌드 때 `media/`로 복사·생성한다(xterm vendoring과 동일). `media/logos`·`media/mark-*.svg`·`media/dots`는 생성물이라 gitignore.

## 빼는 것 (포맷이 강제되는 래스터)

마켓 아이콘(`apps/extension/media/icon.png`)은 도구가 래스터를 고정 경로에서 요구해 SVG로 대체 불가 → 그 자리에 유지(마스터에서 파생).
