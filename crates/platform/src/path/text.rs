//! Windows 경로의 글자 규칙. 디스크를 보지 않는다. 화면의 `packages/ui/src/platform/path.ts`와 같은 규칙이고 `path-cases.json`이 어긋남을
//! 잡는다.

/// 절대 경로를 안쪽 모양으로. `\\?\`와 `\\.\` 접두사를 떼고 `/`로 쓰며 `.` · `..` · 겹친 구분자를 정리한다. 절대 경로가 아니면
/// `None`이다.
pub fn read(text: &str) -> Option<String> {
    let text = text.replace('\\', "/");
    let long = text
        .strip_prefix("//?/")
        .or_else(|| text.strip_prefix("//./"));
    let (root, rest) = match long {
        Some(rest) => match rest.get(..4) {
            Some(unc) if unc.eq_ignore_ascii_case("UNC/") => share(&rest[4..])?,
            _ => drive(rest)?,
        },
        None => match text.strip_prefix("//") {
            Some(rest) => share(rest)?,
            None => drive(&text)?,
        },
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name),
        }
    }
    Some(format!("{root}{}", parts.join("/")))
}

/// `c:/…` → (`C:/`, 나머지).
fn drive(text: &str) -> Option<(String, &str)> {
    let mut chars = text.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    let rest = chars.as_str().strip_prefix(':')?;
    // `C:이름`은 그 드라이브의 지금 폴더에서 잇는 상대 경로다.
    (rest.is_empty() || rest.starts_with('/'))
        .then(|| (format!("{}:/", letter.to_ascii_uppercase()), rest))
}

/// `서버/공유/…` → (`//서버/공유/`, 나머지).
fn share(text: &str) -> Option<(String, &str)> {
    let (server, rest) = text.split_once('/')?;
    let (share, rest) = rest.split_once('/').unwrap_or((rest, ""));
    (!server.is_empty() && !share.is_empty()).then(|| (format!("//{server}/{share}/"), rest))
}

#[cfg(test)]
mod tests {
    // 잡는 결함: 같은 윈도우 폴더가 글자가 달라(`c:\`, `\\?\C:\`) 두 워크스페이스가 된다. 화면과 백엔드가 같은 경로를 다르게 읽는다.
    #[test]
    fn windows_paths_read_as_the_shared_case_table() {
        let table = include_str!("../../../../packages/ui/test/fixtures/path-cases.json");
        let cases: Vec<serde_json::Value> = serde_json::from_str(table).unwrap();
        let mut seen = 0;
        for case in cases.iter().filter(|c| c["os"] == "windows") {
            let text = case["text"].as_str().unwrap();
            let want = case["read"].as_str();
            assert_eq!(super::read(text).as_deref(), want, "{text}");
            // 운영체제에서 받은 경로가 지나는 길과, 안쪽 모양에서 상위 폴더를 얻는 길.
            #[cfg(windows)]
            if let Some(want) = want {
                let path = crate::path::normal(text.as_ref());
                assert_eq!(path.to_str(), Some(want), "{text}");
                let parent = path.parent().and_then(std::path::Path::to_str);
                assert_eq!(parent, case["parent"].as_str(), "{text}");
            }
            seen += 1;
        }
        assert!(seen > 0);
    }
}
