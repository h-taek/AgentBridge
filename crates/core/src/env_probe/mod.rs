//! 로그인 셸(`$SHELL`, 없으면 zsh)에서 하니스 실행 파일 절대 경로와 환경을 얻는다. 자식 환경에서 `OPENAI_API_KEY`·`GEMINI_API_KEY`·`GOOGLE_API_KEY`·`GEMINI_SYSTEM_MD`를 뺀다(spec/03 3.1절).
//!
//! 주인: B2-5. B1은 등록 자리만 둔다.

use crate::registry::Registry;

pub fn register(_r: &mut Registry) {}
