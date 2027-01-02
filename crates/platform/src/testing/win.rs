use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_IO_PENDING};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, SE_BACKUP_NAME, SE_RESTORE_NAME,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ,
};
use windows_sys::Win32::System::IO::{DeviceIoControl, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Ioctl::FSCTL_REQUEST_BATCH_OPLOCK;
use windows_sys::Win32::System::Threading::{CreateEventW, GetCurrentProcess, OpenProcessToken};

/// `RUNNER~1` 같은 짧은 이름을 풀어 둔다.
pub fn short_tmp() -> PathBuf {
    crate::path::native(&crate::path::real(&std::env::temp_dir()).expect("임시 폴더"))
}

pub fn symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    // `/`가 든 상대 링크는 풀리지 않는다.
    let target = &crate::path::native(target);
    let at = link.parent().unwrap_or(Path::new("")).join(target);
    if at.is_dir() {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    }
}

/// 모든 계정(`S-1-1-0`)에 막는 항목을 더하거나 뺀다.
fn icacls(path: &Path, args: &[&str]) {
    obey_access_lists();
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

pub struct Gate {
    file: std::fs::File,
    /// 커널이 쓰는 동안 자리가 바뀌면 안 된다.
    wait: Box<OVERLAPPED>,
}

// SAFETY: 이 값만 쥔 손잡이와 자리라 어느 스레드에서 써도 된다.
unsafe impl Send for Gate {}

impl Gate {
    /// 이 프로그램만 쓰는 파일로 표시(oplock)해 두면, 다른 프로그램이 열 때 알림이 오고 우리가 닫을 때까지 그 열기가 멈춘다.
    pub fn at(path: &Path) -> Gate {
        std::fs::write(path, "").expect("빈 파일");
        let file = std::fs::File::options()
            .read(true)
            .custom_flags(FILE_FLAG_OVERLAPPED)
            .open(path)
            .expect("파일 열기");
        let mut wait: Box<OVERLAPPED> = Box::default();
        let none = std::ptr::null_mut();
        // SAFETY: 살아 있는 손잡이와, 이 값이 사는 동안 옮겨지지 않는 자리를 넘긴다.
        unsafe {
            wait.hEvent = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            let asked = DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_REQUEST_BATCH_OPLOCK,
                std::ptr::null(),
                0,
                none,
                0,
                none.cast(),
                &mut *wait,
            );
            let e = std::io::Error::last_os_error();
            assert!(
                asked == 0 && e.raw_os_error() == Some(ERROR_IO_PENDING as i32),
                "{e}"
            );
        }
        Gate { file, wait }
    }

    pub fn opened(self) -> Gate {
        let mut bytes = 0;
        // SAFETY: `at`에서 건 기다림이 아직 이 자리에 있다.
        let broken =
            unsafe { GetOverlappedResult(self.file.as_raw_handle(), &*self.wait, &mut bytes, 1) };
        assert_ne!(broken, 0, "{}", std::io::Error::last_os_error());
        self
    }
}

/// 백업 · 복원 권한이 켜져 있으면(관리자의 SSH 세션) 접근 목록이 무시된다. 이 프로세스에서 끈다.
fn obey_access_lists() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let mut token = std::ptr::null_mut();
        // SAFETY: 이 프로세스의 토큰을 열어 두 권한을 끄고 닫는다. 없는 권한은 건너뛴다.
        unsafe {
            let access = TOKEN_ADJUST_PRIVILEGES;
            assert_ne!(OpenProcessToken(GetCurrentProcess(), access, &mut token), 0);
            for name in [SE_BACKUP_NAME, SE_RESTORE_NAME] {
                let mut off = TOKEN_PRIVILEGES {
                    PrivilegeCount: 1,
                    ..Default::default()
                };
                LookupPrivilegeValueW(std::ptr::null(), name, &mut off.Privileges[0].Luid);
                let (none, size) = (std::ptr::null_mut(), std::ptr::null_mut());
                AdjustTokenPrivileges(token, 0, &off, 0, none, size);
            }
            CloseHandle(token);
        }
    });
}

pub fn mark_read_only(dir: &Path) {
    for entry in std::fs::read_dir(dir).expect("폴더") {
        let path = entry.expect("파일").path();
        let mut permissions = path.metadata().expect("파일 정보").permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(path, permissions).expect("읽기 전용");
    }
}

pub struct Frozen(#[allow(dead_code)] std::fs::File);

/// 쓰기와 지우기를 나누지 않고 연다. 폴더도 이렇게 열려 있으면 옮기거나 지우지 못한다.
pub fn freeze(path: &Path) -> Frozen {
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
        // PowerShell 7에서 시작한 시험(GitHub Actions)이면 7의 모듈을 먼저 찾아 Get-Acl을 싣지 못한다.
        .env_remove("PSModulePath")
        .output()
        .expect("powershell");
    let who = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(!who.trim().is_empty(), "접근 목록을 읽지 못했다");
    !who.lines()
        .any(|sid| matches!(sid.trim(), "S-1-1-0" | "S-1-5-11" | "S-1-5-32-545"))
}
