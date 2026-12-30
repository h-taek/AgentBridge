//! 받아 둔 업데이트 묶음과 켤 때 바꿔 넣기(spec/02 6.11절, spec/03 14절).
//!
//! `<앱 데이터 폴더>/updates/`(이 계정만 여는 폴더)에 묶음(`bundle.tar.gz`)과 확인 주소의 답(`release.json`)을 둔다. 둘 다 임시 파일에 쓰고
//! 바꿔 넣으며, `release.json`이 있어야 받아 둔 것으로 본다. 바꾸기를 시작하기 전에 `tried`에 버전을 적는다. 그 버전의 앱이 뜨지 않았으면
//! (실패했거나 도중에 꺼졌으면) 스스로는 다시 받지도 바꾸지도 않는다. '업데이트 확인' 단추가 이 표시를 지운다.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tauri_plugin_updater::Updater;

const BUNDLE: &str = "bundle.tar.gz";
const RELEASE: &str = "release.json";
const TRIED: &str = "tried";

pub struct Staged {
    dir: PathBuf,
}

impl Staged {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn save(&self, version: &str, release: &Value, bundle: &[u8]) -> io::Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700))?;
        // 새 묶음을 쓰는 동안 옛 답이 남아 짝이 어긋나지 않게 먼저 지운다.
        remove(&self.dir.join(RELEASE))?;
        self.write(BUNDLE, bundle)?;
        let announced = json!({ "version": version, "release": release });
        self.write(RELEASE, announced.to_string().as_bytes())
    }

    fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let tmp = self.dir.join(format!("{name}.tmp-{}", std::process::id()));
        let written = (|| {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            fs::rename(&tmp, self.dir.join(name))
        })();
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written
    }

    fn announced(&self) -> Option<(String, Value)> {
        let mut value: Value =
            serde_json::from_slice(&fs::read(self.dir.join(RELEASE)).ok()?).ok()?;
        let version = value.get("version")?.as_str()?.to_string();
        Some((version, value.get_mut("release")?.take()))
    }

    /// 받아 둔 버전. 묶음과 답이 모두 있어야 있다.
    pub fn version(&self) -> Option<String> {
        let (version, _) = self.announced()?;
        self.dir.join(BUNDLE).is_file().then_some(version)
    }

    /// 받아 둔 것을 버린다(`tried`는 남긴다). 쓰다 남은 임시 파일도 지운다.
    pub fn discard(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            if entry.file_name() != TRIED
                && let Err(e) = remove(&entry.path())
            {
                tracing::warn!("받아 둔 업데이트를 지우지 못했다: {e}");
            }
        }
    }

    /// 바꾸기를 시작했던 버전.
    pub fn tried(&self) -> Option<String> {
        fs::read_to_string(self.dir.join(TRIED)).ok()
    }

    pub fn forget_tried(&self) {
        let _ = remove(&self.dir.join(TRIED));
    }

    /// 받아 둔 것이 있고 지금 버전보다 새것이면 앱 묶음을 바꾼다. 바꿨으면 참이고 호출한 쪽이 새 앱을 띄운다. 그 밖에는 있던 버전으로
    /// 연다: 새것이 아니거나 깨졌거나 앞서 실패한 것은 버리고, 같은 앱이 켜져 있으면(`busy`) 그대로 둔다.
    pub fn apply(&self, current: &str, updater: &Updater, busy: impl FnOnce() -> bool) -> bool {
        if self.tried().as_deref() == Some(current) {
            self.forget_tried();
        }
        let Some((_, release)) = self.announced() else {
            self.discard();
            return false;
        };
        let update = match updater.restore_update(release) {
            Ok(Some(update)) if self.tried().as_ref() != Some(&update.version) => update,
            Ok(_) => {
                self.discard();
                return false;
            }
            Err(e) => {
                tracing::warn!("받아 둔 업데이트를 읽지 못했다: {e}");
                self.discard();
                return false;
            }
        };
        if busy() {
            tracing::info!("같은 앱이 켜져 있어 업데이트를 다음에 바꾼다");
            return false;
        }
        // 확인하는 바이트와 설치하는 바이트가 같게 한 번만 읽는다. `install`도 같은 바이트의 서명을 본다.
        let bundle = match fs::read(self.dir.join(BUNDLE)) {
            Ok(bundle) if update.verify(&bundle).is_ok() => bundle,
            _ => {
                tracing::warn!("받아 둔 업데이트 {}가 깨져 버린다", update.version);
                self.discard();
                return false;
            }
        };
        // 표시를 남기지 못하면 바꾸지 않는다. 실패가 켤 때마다 되풀이되지 않게 하는 것이 이 표시다.
        if let Err(e) = self.write(TRIED, update.version.as_bytes()) {
            tracing::warn!("업데이트를 바꾸지 않는다: {e}");
            return false;
        }
        let installed = update.install(&bundle);
        self.discard();
        match installed {
            Ok(()) => {
                tracing::info!("업데이트 {}로 바꿨다", update.version);
                true
            }
            Err(e) => {
                tracing::warn!("업데이트 {}로 바꾸지 못했다: {e}", update.version);
                false
            }
        }
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// `dir` 바로 아래의 실행 파일로 도는 다른 프로세스(`own`이 아닌 것)가 있는가. 다른 계정의 것도 본다.
#[cfg(target_os = "macos")]
pub fn running_from(dir: &Path, own: u32) -> bool {
    let Ok(dir) = dir.canonicalize() else {
        return false;
    };
    // SAFETY: 크기 0의 빈 버퍼는 프로세스 수만 묻는다.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let mut pids = vec![0i32; count.max(0) as usize + 64];
    let size = std::mem::size_of_val(&pids[..]) as i32;
    // SAFETY: `pids`는 `size` 바이트를 가진다.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    pids.iter()
        .take(count.max(0) as usize)
        .filter(|&&pid| pid > 0 && pid as u32 != own)
        .any(|&pid| {
            // SAFETY: `buf`는 알려 준 길이만큼 있다.
            let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
            let path = Path::new(std::ffi::OsStr::from_bytes(&buf[..len.max(0) as usize]));
            path.parent() == Some(dir.as_path())
        })
}

#[cfg(target_os = "macos")]
use std::os::unix::ffi::OsStrExt;

#[cfg(not(target_os = "macos"))]
pub fn running_from(_dir: &Path, _own: u32) -> bool {
    false
}
