/// 데스크톱 앱을 뒤에서 띄운다. 실패는 까닭의 이름이다(spec/02 6.12절 표).
pub async fn launch() -> Result<(), String> {
    let out = tokio::process::Command::new("/usr/bin/open")
        .args(["-g", "-b", "com.h-taek.ergane"])
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .output()
        .await;
    match out {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("Unable to find application") => {
            Err("app-missing".into())
        }
        _ => Err("app-launch".into()),
    }
}
