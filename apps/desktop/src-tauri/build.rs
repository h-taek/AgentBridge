use std::process::Command;

/// 같은 버전으로 만든 빌드를 가리는 커밋(설정 '진단' 페이지). git이 없으면 빈 글자다.
fn main() {
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    println!(
        "cargo:rustc-env=ERGANE_COMMIT={}",
        git(&["rev-parse", "--short", "HEAD"])
    );
    // 커밋하거나 브랜치를 옮길 때마다 바뀌는 파일이다.
    let head_log = git(&["rev-parse", "--git-path", "logs/HEAD"]);
    if !head_log.is_empty() {
        println!("cargo:rerun-if-changed={head_log}");
    }
    tauri_build::build()
}
