//! 받아 둔 업데이트 바꿔 넣기. 진짜 업데이터 플러그인의 서명 확인과 교체를 임시 폴더의 가짜 앱 묶음에 돌린다.
//! 시험용 서명 키는 `tauri signer generate`로 만들고 버렸다. `GOOD`은 내용이 `new`인 `Ergane.app`을 묶은 것이고 `GARBAGE`는 서명은
//! 맞지만 압축 묶음이 아닌 바이트다. 둘 다 `--app-version 9.9.9`로 서명했다.
//! 묶음은 macOS 것이라, 실제로 바뀌는 데까지 보는 것은 macOS에서만 돈다. Windows의 `install`은 이 프로세스를 끝낸다.

use std::fs;
use std::path::PathBuf;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use tauri::test::{mock_builder, mock_context, noop_assets};
use tauri_plugin_updater::{Updater, UpdaterExt};
use tokio::sync::watch;

use super::staged::Staged;
use crate::platform::update::running_from;

const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDZBQzNBMUM3QzRDNDFEQzYKUldUR0hjVEV4NkhEYXEvRXZWR3dxUS9rU2p2SG5KU3NCbzFYZkxKWjNsNlNCNkgwWGNkSHdVc0MK";
const GOOD: &str = "H4sIAAAAAAAA/+3OMQrCQBQE0BzFE7gJIXoAsRQLT7DIYreGJOL1XazEIoUEtXivmc808/fDJea0jn0fdtc8pTyN4RDPx1MoVbWMuth23TOL9yzal7v0Tdts2mpVL7Q/6zZOcSjz39j6Qzndf/0CAAAAAAAAAAAAH3gA6RjfewAoAAA=";
const GOOD_SIG: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUR0hjVEV4NkhEYWdkQ0xUemFYT3ZLRzNSZVZRVCtYUFdWd2FkY1FqeXpkWGNnUFpMOUxOREhZTEVzRjJQL3FvdlNjMmcrY240TWFpZTl5T2pqZEpHVEw5cUVOVytwM0FvPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4NjUxOTUyCWZpbGU6Z29vZC50YXIuZ3oJdmVyc2lvbjo5LjkuOQpGQmExb1BxZ0RvT09sUTRvNXN5MmExcHk2ODVqSzlLV0gvUVRkKzNDcmlCWmRNREVaRkYza0NyVG05TVp1eTErL0lHckM3NWF5VkR6Tjh2Um8zQ1lDdz09Cg==";
const GARBAGE: &[u8] = b"not an archive";
const GARBAGE_SIG: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUR0hjVEV4NkhEYXYrbGhOazlTZVBXU3A0YzZ4bWlmcWFHWUxlYUJETFd6RFA4L3pZTWFLbHRkV3VNYTZRamNVc1RFNm1qeFkvNjJNSmt2c1VNZkhSakZuYjlLaStGY1FvPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4NjUxOTUyCWZpbGU6Z2FyYmFnZS5iaW4JdmVyc2lvbjo5LjkuOQpUOWlWQTgzMEpvdytjY0FHdk5KL0tTM1h3R1BVVk95RkJlc0s0ZU91TFNPM1JxMXVsb3VhY0lzZ2I3dWU0SUdwOWdzcVhyMXNsc2RBSE94SjV4ZkRDQT09Cg==";

/// 가짜 앱의 버전(`mock_context`).
const CURRENT: &str = "0.1.0";

struct Installed {
    _dir: tempfile::TempDir,
    exe: PathBuf,
    staged: Staged,
    updater: Updater,
}

/// 내용이 `old`인 앱 묶음 하나와 빈 업데이트 폴더.
fn installed() -> Installed {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("Ergane.app/Contents/MacOS/app");
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, "old").unwrap();
    let mut context = mock_context(noop_assets());
    context.config_mut().plugins.0.insert(
        "updater".into(),
        json!({ "pubkey": PUBKEY, "endpoints": ["https://example.invalid/latest.json"] }),
    );
    let app = mock_builder()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .build(context)
        .unwrap();
    let updater = app.updater_builder().executable_path(&exe).build().unwrap();
    Installed {
        exe,
        staged: Staged::new(dir.path().join("updates")),
        updater,
        _dir: dir,
    }
}

fn announced(version: &str, signature: &str) -> Value {
    let file = json!({ "url": "https://example.invalid/bundle", "signature": signature });
    json!({
        "version": version,
        "platforms": { "darwin-aarch64": file, "windows-x86_64": file }
    })
}

fn good() -> Vec<u8> {
    STANDARD.decode(GOOD).unwrap()
}

impl Installed {
    fn stage(&self, version: &str, signature: &str, bundle: &[u8]) {
        self.staged
            .save(version, &announced(version, signature), bundle)
            .unwrap();
    }

    fn apply(&self) -> bool {
        self.staged.apply(CURRENT, &self.updater, || false)
    }

    fn app(&self) -> String {
        fs::read_to_string(&self.exe).unwrap()
    }
}

// 잡는 결함: 받아 둔 새 버전이 켤 때 바뀌지 않거나, 바꾼 뒤에도 남아 다음에 또 바꾼다. 받아 둔 자리를 다른 계정이 연다.
#[cfg(unix)]
#[test]
fn a_staged_newer_version_replaces_the_app_once() {
    use std::os::unix::fs::PermissionsExt;

    let t = installed();
    t.stage("9.9.9", GOOD_SIG, &good());
    let mode = fs::metadata(t._dir.path().join("updates"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);

    assert!(t.apply());
    assert_eq!(t.app(), "new");
    assert_eq!(t.staged.version(), None);
}

// 잡는 결함: 바꾸기에 실패했거나 바꾸는 도중에 꺼진 버전을 켤 때마다 다시 바꾸려 해 앱이 같은 실패를 되풀이한다.
#[test]
fn a_version_that_did_not_come_up_is_not_applied_again() {
    let t = installed();
    t.stage("9.9.9", GARBAGE_SIG, GARBAGE);
    assert!(!t.apply());
    assert_eq!(t.app(), "old");
    assert_eq!(t.staged.tried().as_deref(), Some("9.9.9"));

    // 표시가 남은 채 같은 버전이 다시 놓이면(바꾸는 도중에 꺼진 경우와 같다) 바꾸지 않고 버린다.
    t.stage("9.9.9", GOOD_SIG, &good());
    assert!(!t.apply());
    assert_eq!(t.app(), "old");
    assert_eq!(t.staged.version(), None);

    // '업데이트 확인' 단추는 표시를 지우고 다시 받는다.
    #[cfg(unix)]
    {
        t.staged.forget_tried();
        t.stage("9.9.9", GOOD_SIG, &good());
        assert!(t.apply());
    }
}

// 잡는 결함: 지금 앱보다 새것이 아닌 것(손으로 새 앱을 깐 경우)이나 받다 만 것이 남아 켤 때마다 다시 보거나, 깨진 것이 설치된다.
// 깨진 것을 실패한 버전으로 적어 다시 받지 못하게 한다.
#[test]
fn a_staged_bundle_that_is_old_or_damaged_is_dropped() {
    let t = installed();
    let bundle = good();
    for (version, bundle) in [
        (CURRENT, &bundle[..]),
        ("9.9.9", &bundle[..bundle.len() / 2]),
    ] {
        t.stage(version, GOOD_SIG, bundle);
        assert!(!t.apply(), "{version}");
        assert_eq!(t.app(), "old");
        assert_eq!(t.staged.version(), None);
        assert_eq!(t.staged.tried(), None);
    }
}

// 잡는 결함: 같은 앱이 켜져 있는데 바꿔 그 앱의 묶음이 디스크에서 사라진다. 또는 켜진 앱을 못 알아보거나 자기 자신을 켜진 앱으로 센다.
#[test]
fn the_app_is_left_alone_while_another_instance_runs() {
    let t = installed();
    t.stage("9.9.9", GOOD_SIG, &good());
    assert!(!t.staged.apply(CURRENT, &t.updater, || true));
    assert_eq!(t.app(), "old");
    assert_eq!(t.staged.version().as_deref(), Some("9.9.9"));

    // 표준 입력을 닫을 때까지 도는 프로그램을 이 시험만 쓰는 폴더에서 띄운다.
    let sort = if cfg!(windows) {
        r"C:\Windows\System32\sort.exe"
    } else {
        "/usr/bin/sort"
    };
    let dir = tempfile::tempdir().unwrap();
    let exe = dir
        .path()
        .join(format!("app{}", std::env::consts::EXE_SUFFIX));
    fs::copy(sort, &exe).unwrap();
    assert!(!running_from(dir.path(), 0));
    let mut app = std::process::Command::new(&exe)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let seen = (
        running_from(dir.path(), 0),
        running_from(dir.path(), app.id()),
    );
    drop(app.stdin.take());
    app.wait().unwrap();
    assert_eq!(seen, (true, false));
}

// 잡는 결함: '자동 업데이트'를 꺼도 받아 둔 것이 다음에 켤 때 적용된다. 또는 꺼 둔 채 켤 때 화면이 알리는 '끔'이 단추로 받아 둔
// 것을 지운다.
#[test]
fn turning_automatic_updates_off_drops_the_staged_bundle() {
    let t = installed();
    t.stage("9.9.9", GOOD_SIG, &good());
    let (auto, _) = watch::channel(false);

    super::switch(&auto, Some(&t.staged), false);
    assert_eq!(t.staged.version().as_deref(), Some("9.9.9"));
    super::switch(&auto, Some(&t.staged), true);
    super::switch(&auto, Some(&t.staged), false);
    assert_eq!(t.staged.version(), None);
}
