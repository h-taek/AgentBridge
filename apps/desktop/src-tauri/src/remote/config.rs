//! `~/.ssh/config`의 `Host` 이름 읽기와 끝에 더하기(spec/02 6.12절). 있던 내용은 고치지 않는다.

use std::io::Write;
use std::path::{Path, PathBuf};

use ergane_platform::fs::{private, private_dir};
use serde_json::json;

use crate::error::{AppError, AppResult, CONFLICT};

const INCLUDE_DEPTH: usize = 16;

/// 줄 하나를 낱말로 나눈다. 큰따옴표로 묶은 것은 한 낱말이고, 첫 낱말 뒤의 `=`도 빈칸으로 친다.
fn words(line: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let (mut cur, mut quoted, mut any) = (String::new(), false, false);
    for c in line.trim().chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if !quoted && (c.is_whitespace() || (c == '=' && out.len() < 2)) => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            '#' if !quoted && cur.is_empty() => break,
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 이름 하나를 `*` · `?` 무늬에 맞춘다.
fn matches(pattern: &[char], name: &[char]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some(('*', rest)) => (0..=name.len()).any(|i| matches(rest, &name[i..])),
        Some((p, rest)) => name
            .split_first()
            .is_some_and(|(n, left)| (*p == '?' || p == n) && matches(rest, left)),
    }
}

/// `Include`의 경로(무늬 포함)를 파일들로 푼다. 이름순이다.
fn expand(pattern: &str, ssh_dir: &Path) -> Vec<PathBuf> {
    let full = match pattern.strip_prefix("~/") {
        Some(rest) => ssh_dir.parent().unwrap_or(ssh_dir).join(rest),
        None => ssh_dir.join(pattern),
    };
    // 뿌리까지는 무늬가 없다(`/`, Windows는 `C:\`).
    let root = full.ancestors().last().unwrap_or(&full);
    let mut found = vec![root.to_path_buf()];
    for part in full.strip_prefix(root).unwrap_or(&full).components() {
        let part = part.as_os_str().to_string_lossy();
        if !part.contains(['*', '?']) {
            for p in &mut found {
                p.push(&*part);
            }
            continue;
        }
        let pat: Vec<char> = part.chars().collect();
        let mut next = vec![];
        for dir in &found {
            let Ok(rd) = std::fs::read_dir(dir) else {
                continue;
            };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let hidden = name.starts_with('.') && !part.starts_with('.');
                if !hidden && matches(&pat, &name.chars().collect::<Vec<_>>()) {
                    next.push(e.path());
                }
            }
        }
        next.sort();
        found = next;
    }
    found
}

fn collect(file: &Path, ssh_dir: &Path, depth: usize, out: &mut Vec<String>) {
    let Ok(text) = std::fs::read(file) else {
        return;
    };
    for line in String::from_utf8_lossy(&text).lines() {
        let w = words(line);
        let Some((key, rest)) = w.split_first() else {
            continue;
        };
        if key.eq_ignore_ascii_case("host") {
            for name in rest {
                if !name.contains(['*', '?', '!']) && !name.starts_with('-') && !out.contains(name)
                {
                    out.push(name.clone());
                }
            }
        } else if key.eq_ignore_ascii_case("include") && depth < INCLUDE_DEPTH {
            for f in rest.iter().flat_map(|p| expand(p, ssh_dir)) {
                collect(&f, ssh_dir, depth + 1, out);
            }
        }
    }
}

/// 적힌 순서의 `Host` 이름. 무늬가 든 이름은 뺀다.
pub fn hosts(config: &Path) -> Vec<String> {
    let mut out = vec![];
    collect(config, config.parent().unwrap_or(config), 0, &mut out);
    out
}

fn refuse(field: &str, code: &str, message: &str) -> AppError {
    AppError::invalid(message)
        .with_text(code, [])
        .with_data(json!({ "field": field }))
}

/// 호스트를 파일 끝에 더한다. `address`는 `사용자@호스트`(사용자는 생략 가능)다.
pub fn add(
    config: &Path,
    name: &str,
    address: &str,
    port: Option<u16>,
    key: Option<&str>,
) -> AppResult<()> {
    let bad = |s: &str| {
        s.is_empty()
            || s.starts_with('-')
            || s.chars()
                .any(|c| c.is_whitespace() || c.is_control() || "*?!\"'#,=\\".contains(c))
    };
    if bad(name) {
        return Err(refuse(
            "name",
            "remote.bad-name",
            "이름에 쓸 수 없는 글자가 있다",
        ));
    }
    let (user, host) = match address.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, address),
    };
    if bad(host) || user.is_some_and(bad) {
        return Err(refuse(
            "address",
            "remote.bad-address",
            "주소가 올바르지 않다",
        ));
    }
    let key = key.map(str::trim).filter(|k| !k.is_empty());
    if key.is_some_and(|k| k.chars().any(|c| c.is_control() || c == '"')) {
        return Err(refuse(
            "key",
            "remote.bad-key",
            "키 파일 경로가 올바르지 않다",
        ));
    }
    if hosts(config).iter().any(|h| h == name) {
        return Err(AppError::new(CONFLICT, "같은 이름의 호스트가 있다")
            .with_text("remote.duplicate-host", [])
            .with_data(json!({ "field": "name" })));
    }

    let mut block = String::new();
    let before = std::fs::read(config).unwrap_or_default();
    if !before.is_empty() {
        block.push_str(if before.ends_with(b"\n") {
            "\n"
        } else {
            "\n\n"
        });
    }
    block.push_str(&format!("Host {name}\n  HostName {host}\n"));
    if let Some(u) = user {
        block.push_str(&format!("  User {u}\n"));
    }
    if let Some(p) = port.filter(|p| *p != 22) {
        block.push_str(&format!("  Port {p}\n"));
    }
    if let Some(k) = key {
        block.push_str(&format!("  IdentityFile \"{k}\"\n"));
    }
    if let Some(dir) = config.parent().filter(|dir| !dir.is_dir()) {
        private_dir(dir)?;
    }
    private(std::fs::OpenOptions::new().append(true).create(true))
        .open(config)?
        .write_all(block.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 호스트 추가가 있던 SSH 설정을 망가뜨리거나, `Include`로 이미 있는 이름을 겹쳐 적거나, 값에 다른 옵션을 끼워 넣는다.
    #[test]
    fn adding_a_host_only_appends_and_refuses_clashes_and_smuggled_options() {
        let dir = tempfile::tempdir().unwrap();
        let ssh = dir.path().join(".ssh");
        std::fs::create_dir_all(ssh.join("conf.d")).unwrap();
        std::fs::write(ssh.join("conf.d/work"), "host=studio\n").unwrap();
        let config = ssh.join("config");
        let old = "Include conf.d/*\nHost * !x\n  User me\nHost a \"b\" # 메모\n  Port 1";
        std::fs::write(&config, old).unwrap();
        assert_eq!(hosts(&config), ["studio", "a", "b"]);

        let e = add(&config, "studio", "10.0.0.1", None, None).unwrap_err();
        assert_eq!(e.kind, CONFLICT);
        for (name, address, key) in [
            ("m*", "h", None),
            ("m", "-oProxyCommand=x", None),
            ("m", "h\n  ProxyCommand x", None),
            ("m", "h", Some("k\n  ProxyCommand x")),
        ] {
            assert!(
                add(&config, name, address, None, key).is_err(),
                "{name} {address}"
            );
        }
        assert_eq!(std::fs::read_to_string(&config).unwrap(), old);

        add(
            &config,
            "mini",
            "me@10.0.0.2",
            Some(2222),
            Some("~/my keys/id"),
        )
        .unwrap();
        let want = "\n\nHost mini\n  HostName 10.0.0.2\n  User me\n  Port 2222\n  IdentityFile \"~/my keys/id\"\n";
        assert_eq!(
            std::fs::read_to_string(&config).unwrap(),
            format!("{old}{want}")
        );
        assert_eq!(hosts(&config), ["studio", "a", "b", "mini"]);
    }
}
