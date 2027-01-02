//! git 객체를 작업 파일과 견줄 모양으로 꺼내기.

/// `sha`의 내용을 내는 git 인자. 작업 파일을 꺼낼 때처럼 줄바꿈을 바꾼다(`core.autocrlf`, `.gitattributes`).
pub fn blob(sha: &str, path: &str) -> [String; 4] {
    let path = format!("--path={path}");
    ["cat-file".into(), "--filters".into(), path, sha.into()]
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    // 잡는 결함: 줄바꿈을 CRLF로 바꿔 꺼내는 저장소(Git for Windows의 기본값)에서 고치지 않은 파일의 모든 줄이 바뀐 것으로 보인다.
    #[test]
    fn an_untouched_crlf_file_reads_the_same_from_git() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .current_dir(dir.path())
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
            out.stdout
        };
        git(&["init", "-q"]);
        git(&["config", "core.autocrlf", "true"]);
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "one\r\ntwo\r\n").unwrap();
        git(&["add", "a.txt"]);
        let sha = String::from_utf8(git(&["rev-parse", ":a.txt"])).unwrap();
        let args = super::blob(sha.trim(), "a.txt");
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        assert_eq!(git(&args), std::fs::read(&file).unwrap());
    }
}
