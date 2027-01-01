//! 시험이 쓰는 운영체제 일과 가짜 프로그램. `testing` 기능을 켠 시험 빌드에만 들어간다.

use std::path::{Path, PathBuf};

use crate::env::Program;

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;

/// 시험 홈을 둘 짧은 임시 폴더. macOS의 기본 임시 폴더는 소켓 경로 길이 한도(104바이트)를 넘긴다.
pub fn short_tmp() -> PathBuf {
    imp::short_tmp()
}

/// `target`을 가리키는 심링크 `link`를 만든다. Windows에서는 관리자 권한이나 개발자 모드가 있어야 한다.
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> std::io::Result<()> {
    imp::symlink(target.as_ref(), link.as_ref())
}

/// 읽지 못하게 한다. 폴더면 안도 보지 못한다.
pub fn deny_read(path: impl AsRef<Path>) {
    imp::deny_read(path.as_ref());
}

/// 쓰지 못하게 한다. 폴더면 안에 만들거나 지우지 못한다.
pub fn deny_write(path: impl AsRef<Path>) {
    imp::deny_write(path.as_ref());
}

/// `deny_read` · `deny_write`를 푼다.
pub fn allow(path: impl AsRef<Path>) {
    imp::allow(path.as_ref());
}

/// 이 값을 버릴 때까지 아무도 `path`를 바꾸거나 옮기거나 지우지 못한다.
pub fn freeze(path: impl AsRef<Path>) -> impl Drop + Send {
    imp::freeze(path.as_ref())
}

/// 다른 프로그램이 열면 그 자리에서 멈추는 빈 파일.
pub struct Gate(imp::Gate);

impl Gate {
    pub fn at(path: impl AsRef<Path>) -> Gate {
        Gate(imp::Gate::at(path.as_ref()))
    }

    /// 누가 열 때까지 이 스레드를 멈춘다. 받은 값을 버리면 연 쪽이 이어 간다.
    pub fn opened(self) -> impl Send + 'static {
        self.0.opened()
    }
}

/// 이 계정만 읽고 쓰게 한다. Windows는 사용자 폴더가 물려주는 접근 목록이 이미 그렇다.
pub fn make_private(path: impl AsRef<Path>) {
    imp::make_private(path.as_ref());
}

/// 지우기 까다로운 읽기 전용으로 만든다. macOS는 폴더의 권한이고 Windows는 파일의 속성이다.
pub fn mark_read_only(dir: impl AsRef<Path>) {
    imp::mark_read_only(dir.as_ref());
}

/// 실행 권한을 준다. 파일에 그런 권한이 없는 Windows는 거짓이다.
pub fn make_executable(path: impl AsRef<Path>) -> bool {
    imp::make_executable(path.as_ref())
}

/// 다른 계정이 읽거나 쓸 수 없는가.
pub fn is_private(path: impl AsRef<Path>) -> bool {
    imp::is_private(path.as_ref())
}

/// 가짜 프로그램이 차례로 할 일. 첫 칸이 이름이고 나머지가 값이다(`crates/core/tests/fake/fake.rs`).
pub type Steps<'a> = &'a [&'a [&'a str]];

/// 가짜 프로그램에 붙인 할 일의 끝 표지. 그 앞 8바이트가 할 일의 길이다.
pub const FAKE_MARK: &[u8] = b"ERGANE-FAKE-STEPS";

/// 할 일 하나를 글로. 칸은 탭으로 나눈다.
fn line(step: &[&str]) -> String {
    assert!(!step.iter().any(|s| s.contains('\t')), "탭은 칸을 나눈다");
    step.join("\t")
}

/// `ergane-core`의 시험과 함께 빌드된 가짜 프로그램.
pub fn fake_exe() -> PathBuf {
    let exe = std::env::current_exe().expect("시험 실행 파일");
    let name = format!("ergane-fake{}", std::env::consts::EXE_SUFFIX);
    // 시험 실행 파일은 그 아래의 폴더에 있다.
    exe.ancestors()
        .map(|dir| dir.join(&name))
        .find(|file| file.is_file())
        .expect("가짜 프로그램이 없다. `cargo test -p ergane-core`는 함께 빌드한다(`--lib`만 주면 빌드하지 않는다)")
}

/// `steps`를 하는 프로그램. 뒤에 붙는 인자는 가짜 프로그램이 받은 인자다.
pub fn fake(steps: Steps) -> Program {
    let lead = steps.iter().map(|s| line(s)).chain(["--".to_owned()]);
    Program {
        exe: fake_exe(),
        lead: lead.collect(),
    }
}

/// `path`에 `steps`를 하는 실행 파일을 둔다. 경로만 받는 자리에 쓴다.
pub fn write_fake(path: impl AsRef<Path>, steps: Steps) {
    use std::io::Write;
    let path = path.as_ref();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).expect("가짜 프로그램의 폴더");
    }
    let text = steps.iter().map(|s| line(s) + "\0").collect::<String>();
    // 쓰는 중인 실행 파일은 띄울 수 없다. 옆에 다 쓰고 옮긴다.
    let part = path.with_extension("part");
    std::fs::copy(fake_exe(), &part).expect("가짜 프로그램 복사");
    let mut file = std::fs::File::options()
        .append(true)
        .open(&part)
        .expect("가짜 프로그램 열기");
    for bytes in [
        text.as_bytes(),
        &(text.len() as u64).to_le_bytes(),
        FAKE_MARK,
    ] {
        file.write_all(bytes).expect("할 일 붙이기");
    }
    drop(file);
    crate::fs::replace(&part, path).expect("가짜 프로그램 옮기기");
}
