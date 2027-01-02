//! 시험이 하니스 · git 아닌 자식 프로그램 대신 띄우는 가짜 프로그램. 두 운영체제가 같이 쓴다.
//!
//! 할 일은 실행 파일 끝에 붙어 있거나(`testing::write_fake`) `--` 앞의 인자로 온다(`testing::fake`). 차례로 하고 0으로 끝난다.

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;

mod harness;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MARK: &[u8] = b"ERGANE-FAKE-STEPS";

fn attached() -> Option<Vec<String>> {
    use std::io::{Seek, SeekFrom};
    let mut file = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
    let tail = 8 + MARK.len() as i64;
    let end = file.seek(SeekFrom::End(-tail)).unwrap();
    let mut bytes = vec![];
    file.read_to_end(&mut bytes).unwrap();
    let (len, mark) = bytes.split_at(8);
    if mark != MARK {
        return None;
    }
    let len = u64::from_le_bytes(len.try_into().unwrap());
    file.seek(SeekFrom::Start(end - len)).unwrap();
    let mut text = vec![0; len as usize];
    file.read_exact(&mut text).unwrap();
    let text = String::from_utf8(text).unwrap();
    Some(text.split_terminator('\0').map(str::to_owned).collect())
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let steps = attached().unwrap_or_else(|| {
        let at = args.iter().position(|a| a == "--").unwrap_or(args.len());
        let steps = args.drain(..at).collect();
        args.drain(..args.len().min(1));
        steps
    });
    imp::prepare_console();
    for step in &steps {
        let words: Vec<&str> = step.split('\t').collect();
        run(words[0], &words[1..], &args);
    }
}

fn print(bytes: &[u8]) {
    let mut out = std::io::stdout();
    let _ = out.write_all(bytes).and_then(|()| out.flush());
}

fn fill(mut out: impl Write, bytes: &str) {
    let mut left: usize = bytes.parse().unwrap();
    let chunk = [b'x'; 8192];
    while left > 0 {
        let n = left.min(chunk.len());
        if out.write_all(&chunk[..n]).is_err() {
            return;
        }
        left -= n;
    }
    let _ = out.flush();
}

fn append(path: &str, text: &str) {
    let mut file = std::fs::File::options()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    file.write_all(format!("{text}\n").as_bytes()).unwrap();
}

/// 다 쓴 파일만 보이게 한다.
fn put(path: &Path, text: &str) {
    let part = path.with_extension("part");
    std::fs::write(&part, text).unwrap();
    std::fs::rename(part, path).unwrap();
}

fn stdin_text() -> String {
    let mut text = String::new();
    let _ = std::io::stdin().read_to_string(&mut text);
    text
}

fn sleep(ms: &str) {
    std::thread::sleep(Duration::from_millis(ms.parse().unwrap()));
}

fn run(name: &str, v: &[&str], args: &[String]) {
    match name {
        // 할 일이 같은 두 실행 파일의 내용을 다르게 한다.
        "tag" => {}
        "out" => print(format!("{}\n", v[0]).as_bytes()),
        "err" => eprintln!("{}", v[0]),
        "fill" => fill(std::io::stdout(), v[0]),
        "fill-err" => fill(std::io::stderr(), v[0]),
        "sleep" => sleep(v[0]),
        "exit" => std::process::exit(v[0].parse().unwrap()),
        "append" => append(v[0], v[1]),
        "save-args" => std::fs::write(v[0], args.join("\n") + "\n").unwrap(),
        "save-stdin" => std::fs::write(v[0], stdin_text()).unwrap(),
        // `hook --agent <하니스> --event <이벤트>`로 불린 것을 세션의 환경과 함께 적는다.
        "log-hook" => {
            let [ws, session] = ["ERGANE_WS_DIR", "ERGANE_WS_SESSION"]
                .map(|name| std::env::var(name).unwrap_or_default());
            let stdin = stdin_text();
            append(
                v[0],
                &format!("{ws}|{session}|{}|{}", args[4], stdin.trim_end()),
            );
        }
        // 이 기기의 포트에 붙어 상대가 끊을 때까지 있는다.
        "connect" => {
            let port: u16 = v[0].parse().unwrap();
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            let _ = stream.read(&mut [0]);
        }
        "pid" => put(Path::new(v[0]), &std::process::id().to_string()),
        "wait-for" => {
            while !Path::new(v[0]).exists() {
                sleep("20");
            }
        }
        // 끝내 달라는 알림을 받으면 적고, 끝나지 않는다.
        "ignore-stop" => imp::on_stop(v.first().copied(), None),
        // 창이 닫혔다는 알림을 받으면 적고 끝난다.
        "log-hangup" => imp::on_hangup(v[0]),
        "count" => count(),
        "stream" => stream(),
        "indexer" => indexer(Path::new(v[0]), args),
        "hermes-config" => hermes_config(args),
        "hermes-start" => {
            let home = PathBuf::from(std::env::var_os("HERMES_HOME").unwrap());
            // 이름 붙인 프로필에서는 켜 주지 않는다.
            if home.parent().is_some_and(|p| p.ends_with("profiles")) {
                std::process::exit(1);
            }
            std::fs::write(home.join("started"), "").unwrap();
        }
        "see-login" => see_login(Path::new(v[0])),
        "renew-login" => renew_login(Path::new(v[0])),
        "harness" => harness::turn(v[0], args),
        "delete-codex" => harness::delete_codex(args),
        "delete-agy" => harness::delete_agy(args),
        _ => panic!("모르는 할 일: {name}"),
    }
}

/// 작업 폴더의 `n`을 하나 올리고 모니터 항목을 낸다.
fn count() {
    let n = std::fs::read_to_string("n").map_or(0, |s| s.trim().parse::<u32>().unwrap()) + 1;
    put(Path::new("n"), &n.to_string());
    print(format!(r#"{{"kind":"text","title":"t","text":"{n}"}}"#).as_bytes());
}

/// 앞부분(환경 · 색 줄 · 스크롤백 · 대체 화면 · 한글)을 쓰고 READY를 알린 뒤, 한 줄을 읽고 크기를 적고 기본 화면으로 돌아가 끝난다.
fn stream() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| "unset".into());
    let vars = ["TERM", "LANG", "COLORTERM", "AB_PLAN_VAR", "CARGO_PKG_NAME"].map(var);
    print(format!("env:{}\r\n", vars.join("|")).as_bytes());
    let cwd = ergane_platform::path::real(&std::env::current_dir().unwrap()).unwrap();
    print(format!("cwd:{}\r\n", cwd.display()).as_bytes());
    for i in 0..40 {
        print(format!("\x1b[3{}mline {i}\x1b[m\r\n", i % 7).as_bytes());
    }
    print(
        "prompt$ \x1b[?1049h\x1b[H\x1b[2J\x1b[7m TOP \x1b[m\x1b[4;1H한글😀 body\x1b[?2004h"
            .as_bytes(),
    );
    print(b"READY\r\n");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    let (rows, cols) = imp::size();
    print(format!("got:{} size:{rows} {cols}\r\n", line.trim_end()).as_bytes());
    print(b"\x1b[?1049lback on main\r\n");
}

/// 파일 둘을 읽는 색인. 건너뛰라고 하지 않은 파일에서 중단된다.
fn indexer(dir: &Path, args: &[String]) {
    append(dir.join("runs").to_str().unwrap(), "run");
    for file in ["one", "two"] {
        println!(r#"{{"begin":"{file}"}}"#);
        if !args.windows(2).any(|a| a == ["--skip", file]) {
            imp::crash();
        }
        println!(r#"{{"end":"{file}"}}"#);
    }
}

/// 키마다 파일 하나를 설정으로 쓴다: `… get <키>`, `… set <키> <값>`.
fn hermes_config(args: &[String]) {
    let home = PathBuf::from(std::env::var_os("HERMES_HOME").unwrap());
    let file = home.join(&args[4]);
    match args[3].as_str() {
        "get" => {
            if home.join("broken").exists() {
                eprintln!("Your settings file has a formatting error");
            }
            match std::fs::read(&file) {
                Ok(text) => print(&text),
                Err(_) => {
                    eprintln!("Config key not set: {}", args[4]);
                    std::process::exit(1);
                }
            }
        }
        "set" => std::fs::write(file, &args[5]).unwrap(),
        _ => {}
    }
}

/// 박스의 로그인 파일을 `dir`의 `seen`에 권한째 남긴다. 심링크였으면 `link`도 남긴다.
fn see_login(dir: &Path) {
    let login = PathBuf::from(std::env::var_os("CODEX_HOME").unwrap()).join("auth.json");
    for old in ["seen", "link"] {
        let _ = std::fs::remove_file(dir.join(old));
    }
    if login.is_symlink() {
        std::fs::write(dir.join("link"), "").unwrap();
    }
    if login.is_file() {
        std::fs::copy(&login, dir.join("seen.part")).unwrap();
        std::fs::rename(dir.join("seen.part"), dir.join("seen")).unwrap();
    }
}

/// `CODEX_HOME`이 `<home>/.codex`면 그 로그인을 `<home>/renewed.json`으로 바꾼다.
fn renew_login(home: &Path) {
    let codex = home.join(".codex");
    if std::env::var_os("CODEX_HOME").map(PathBuf::from) != Some(codex.clone()) {
        std::process::exit(1);
    }
    std::fs::copy(home.join("renewed.json"), codex.join("auth.json")).unwrap();
}
