//! 실행 파일에 넣는 웹 자산. 짚기 스크립트는 `packages/ui`가 번들한 `dist/picker.js`다(build.rs가 넣는다).
//! 번들 전에 cargo만 돌리면 빈 글이다. 배포 빌드는 `scripts/build-core.mjs`가 먼저 번들한다.

/// 뷰어 페이지 안에서 도는 짚기 스크립트(`viewer`가 내보낸다).
pub const PICKER_JS: &str = include_str!(concat!(env!("OUT_DIR"), "/picker.js"));
