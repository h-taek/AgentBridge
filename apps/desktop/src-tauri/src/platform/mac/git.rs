//! git 객체를 작업 파일과 견줄 모양으로 꺼내기.

/// `sha`의 내용을 내는 git 인자.
pub fn blob(sha: &str, _path: &str) -> [String; 3] {
    ["cat-file".into(), "blob".into(), sha.into()]
}
