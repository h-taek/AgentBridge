use std::path::{Path, PathBuf};
use std::process::Command;

/// `RUNNER~1` 같은 짧은 이름을 풀어 둔다.
pub fn short_tmp() -> PathBuf {
    crate::path::native(&crate::path::real(&std::env::temp_dir()).expect("임시 폴더"))
}

pub fn symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    let at = link.parent().unwrap_or(Path::new("")).join(target);
    if at.is_dir() {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    }
}

/// 모든 계정(`S-1-1-0`)에 막는 항목을 더하거나 뺀다.
fn icacls(path: &Path, args: &[&str]) {
    let out = Command::new("icacls").arg(path).args(args).output();
    let out = out.expect("icacls");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Windows는 폴더를 지나가는 권한을 보지 않으므로 아래의 것에도 물려준다.
pub fn deny_read(path: &Path) {
    let rights = if path.is_dir() {
        "*S-1-1-0:(OI)(CI)(RX)"
    } else {
        "*S-1-1-0:(RX)"
    };
    icacls(path, &["/deny", rights]);
}

/// 폴더에서 지우는 것은 폴더(`DC`)와 지워질 것(`DE`) 가운데 하나만 허락해도 되므로 둘 다 막는다.
pub fn deny_write(path: &Path) {
    if path.is_dir() {
        icacls(path, &["/deny", "*S-1-1-0:(WD,AD,DC)"]);
        icacls(path, &["/deny", "*S-1-1-0:(OI)(CI)(NP)(IO)(DE)"]);
    } else {
        icacls(path, &["/deny", "*S-1-1-0:(WD,AD,WEA,WA,DE)"]);
    }
}

pub fn allow(path: &Path) {
    icacls(path, &["/remove:d", "*S-1-1-0"]);
}

pub struct Stalled(std::fs::File);

impl Stalled {
    /// Windows의 파이프는 폴더 안에 있을 수 없다. 이름 있는 파이프를 가리키는 심링크를 둔다.
    pub fn at(path: &Path) -> Stalled {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_INBOUND;
        use windows_sys::Win32::System::Pipes::CreateNamedPipeW;
        let name = crate::random::hex(8).expect("난수");
        let name = format!(r"\\.\pipe\ergane-test-{name}");
        let wide = crate::win::wide(&name);
        // SAFETY: 0으로 끝나는 이름을 넘기고, 성공한 손잡이 하나를 소유한다.
        let file = unsafe {
            let pipe = CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_INBOUND,
                0,
                1,
                0,
                65536,
                0,
                std::ptr::null(),
            );
            assert_ne!(pipe, INVALID_HANDLE_VALUE);
            OwnedHandle::from_raw_handle(pipe)
        };
        std::os::windows::fs::symlink_file(&name, path).expect("파이프를 가리키는 심링크");
        Stalled(file.into())
    }

    pub fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Pipes::PeekNamedPipe;
        let (none, mut ready) = (std::ptr::null_mut(), 0);
        // SAFETY: 살아 있는 손잡이와 이 함수의 자리를 넘긴다.
        let open = unsafe {
            PeekNamedPipe(
                self.0.as_raw_handle(),
                none,
                0,
                std::ptr::null_mut(),
                &mut ready,
                std::ptr::null_mut(),
            )
        };
        match (open, ready) {
            (0, _) => Ok(0),
            (_, 0) => Err(std::io::ErrorKind::WouldBlock.into()),
            _ => std::io::Read::read(&mut self.0, buf),
        }
    }
}

pub struct Frozen(#[allow(dead_code)] std::fs::File);

/// 쓰기와 지우기를 나누지 않고 연다. 폴더도 이렇게 열려 있으면 옮기거나 지우지 못한다.
pub fn freeze(path: &Path) -> Frozen {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ};
    let file = std::fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path);
    Frozen(file.expect("잡아 둘 파일"))
}

impl Drop for Frozen {
    fn drop(&mut self) {}
}

pub fn make_private(_path: &Path) {}

pub fn make_executable(_path: &Path) -> bool {
    false
}

/// 모든 사람 · 로그인한 사용자 · Users 묶음에 주는 항목이 없다.
pub fn is_private(path: &Path) -> bool {
    let script = "(Get-Acl -LiteralPath $env:ERGANE_TEST_PATH).GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]) | % { $_.IdentityReference.Value }";
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", script])
        .env("ERGANE_TEST_PATH", path)
        .output()
        .expect("powershell");
    let who = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(!who.trim().is_empty(), "접근 목록을 읽지 못했다");
    !who.lines()
        .any(|sid| matches!(sid.trim(), "S-1-1-0" | "S-1-5-11" | "S-1-5-32-545"))
}
