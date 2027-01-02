//! 큰 글을 조각으로 주고받는다(spec/02 6.3절 — 편집기는 크기에 상한을 두지 않는다). 한 번에 실으면 파일 크기의 몇 배 메모리가 화면과
//! 백엔드에 함께 잡히고, 웹 엔진의 글자 · 버퍼 하나의 한계에도 걸린다. 조각은 글자 가운데서 끊지 않은 UTF-8이라 원격에도 JSON 글자로
//! 그대로 나간다(spec/03 14.1절).

use std::hash::{DefaultHasher, Hasher};
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::compare::Content;
use crate::error::AppResult;

/// 조각 하나의 크기.
pub const PIECE: usize = 8 * 1024 * 1024;

/// 내용의 버전을 이어 셈한다. 조각을 어떻게 나눠도 같다.
#[derive(Debug, Default)]
pub struct Digest {
    hash: DefaultHasher,
    len: u64,
}

impl Digest {
    pub fn add(&mut self, bytes: &[u8]) {
        self.hash.write(bytes);
        self.len += bytes.len() as u64;
    }

    pub fn version(&self) -> String {
        format!("{:x}-{:016x}", self.len, self.hash.finish())
    }

    /// 파일 전체의 버전. 내용을 메모리에 다 올리지 않는다.
    pub fn of_file(file: &mut std::fs::File) -> std::io::Result<String> {
        let mut digest = Self::default();
        let mut buf = vec![0; 1024 * 1024];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                return Ok(digest.version());
            }
            digest.add(&buf[..n]);
        }
    }
}

/// 읽은 조각. `text`가 없으면 글이 아니다(NUL이 있거나 UTF-8이 아니다). `version`은 마지막 조각에만 있다.
pub struct Piece {
    pub text: Option<String>,
    pub version: Option<String>,
}

/// 조각으로 읽는 중인 파일. 연 때의 크기까지만 읽는다(계속 자라는 로그를 따라가지 않는다).
#[derive(Debug)]
pub struct Reading {
    file: std::fs::File,
    /// 읽었지만 아직 내보내지 않은 바이트(파일 앞부분, 조각 끝에 걸린 글자).
    held: Vec<u8>,
    left: u64,
    digest: Digest,
}

impl Reading {
    /// `head`: 이미 읽은 앞부분. `len`: 연 때의 파일 크기.
    pub fn new(file: std::fs::File, head: Vec<u8>, len: u64) -> Self {
        let mut digest = Digest::default();
        digest.add(&head);
        Self {
            file,
            left: len.saturating_sub(head.len() as u64),
            held: head,
            digest,
        }
    }

    pub fn next(&mut self) -> std::io::Result<Piece> {
        let mut bytes = std::mem::take(&mut self.held);
        let from = bytes.len();
        let want = self.left.min((PIECE - from.min(PIECE)) as u64);
        bytes.reserve_exact(want as usize);
        let got = (&mut self.file).take(want).read_to_end(&mut bytes)? as u64;
        self.digest.add(&bytes[from..]);
        self.left -= got;
        // 읽는 사이 짧아졌으면 거기까지다.
        let last = self.left == 0 || got < want;
        if !last
            && let Err(e) = std::str::from_utf8(&bytes)
            && e.error_len().is_none()
        {
            self.held = bytes.split_off(e.valid_up_to());
        }
        let text = if bytes.contains(&0) {
            None
        } else {
            String::from_utf8(bytes).ok()
        };
        Ok(Piece {
            text,
            version: last.then(|| self.digest.version()),
        })
    }
}

/// 조각으로 받는 중인 저장. 다 받을 때까지 이 기기의 임시 폴더에 쌓는다 — 원래 폴더에 쌓으면 그동안 감시와 git이 그 큰 파일을 보고, 앱이
/// 죽으면 숨은 파일이 거기 남는다.
pub struct Saving {
    path: PathBuf,
    file: std::fs::File,
    digest: Digest,
}

impl Drop for Saving {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Saving {
    pub fn begin() -> AppResult<Self> {
        let path =
            std::env::temp_dir().join(format!("ergane-save-{}", ergane_platform::random::hex(8)?));
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        Ok(Self {
            path,
            file,
            digest: Digest::default(),
        })
    }

    pub fn add(&mut self, text: &str) -> AppResult<()> {
        self.file.write_all(text.as_bytes())?;
        self.digest.add(text.as_bytes());
        Ok(())
    }

    pub fn version(&self) -> String {
        self.digest.version()
    }

    /// 받은 내용을 비교할 글로. 임시 파일은 놓을 때 지워진다.
    pub fn into_content(self) -> AppResult<Content> {
        if self.file.metadata()?.len() == 0 {
            return Ok(Content::Memory(Vec::new()));
        }
        // SAFETY: 우리만 아는 임시 파일이고 다 받은 뒤에는 고치지 않는다.
        Ok(Content::Disk(unsafe { memmap2::Mmap::map(&self.file)? }))
    }

    /// 받은 내용을 `to`에 쓴다.
    pub fn copy_to(&self, to: &mut std::fs::File) -> std::io::Result<()> {
        let mut from = std::fs::File::open(&self.path)?;
        let mut buf = vec![0; 1024 * 1024];
        loop {
            let n = from.read(&mut buf)?;
            if n == 0 {
                return Ok(());
            }
            to.write_all(&buf[..n])?;
        }
    }

    /// 받은 내용을 `to`에 새 파일로 복제한다(APFS는 내용을 다시 쓰지 않는다). 다른 볼륨이거나 복제를 못 하는 볼륨이면 `None`이고
    /// `to`를 만들지 않는다.
    pub fn clone_to(&self, to: &Path) -> Option<std::fs::File> {
        #[cfg(target_os = "macos")]
        {
            self.file.sync_all().ok()?;
            let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).ok();
            let (from, dest) = (c(&self.path)?, c(to)?);
            // SAFETY: 두 인자 모두 NUL로 끝나는 C 문자열이고 호출 동안 살아 있다. 받을 이름이 있으면 실패한다.
            if unsafe { libc::clonefile(from.as_ptr(), dest.as_ptr(), 0) } != 0 {
                return None;
            }
            let file = std::fs::OpenOptions::new().write(true).open(to);
            if file.is_err() {
                let _ = std::fs::remove_file(to);
            }
            file.ok()
        }
        #[cfg(not(target_os = "macos"))]
        None
    }
}
