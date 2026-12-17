//! Android: SDK 찾기, 기기 찾기, 에뮬레이터 켜기, 단추. Orca `android-sdk-discovery.ts`·`android-device-inventory.ts`·
//! `android-avd-boot.ts`와 같은 방식이다. SDK가 없으면 대신 설치하지 않고 '설치 필요' 안내만 한다.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use super::process::{self, SHORT};
use super::types::{DeviceInfo, DeviceState};
use crate::error::{AppError, AppResult, IO, NOT_FOUND};

/// 찾은 Android SDK 도구. `emulator`가 없으면 실제 기기만 쓸 수 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sdk {
    pub adb: PathBuf,
    pub emulator: Option<PathBuf>,
}

/// SDK 뿌리 후보: `ANDROID_HOME`, `ANDROID_SDK_ROOT`, macOS 기본 위치, Homebrew `android-commandlinetools`.
pub fn sdk_roots(env: &dyn Fn(&str) -> Option<String>, home: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for key in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(value) = env(key).filter(|v| !v.is_empty()) {
            roots.push(PathBuf::from(value));
        }
    }
    roots.push(home.join("Library/Android/sdk"));
    roots.push(PathBuf::from(
        "/opt/homebrew/share/android-commandlinetools",
    ));
    roots
}

/// 뿌리들 중 `adb`가 있는 것을 찾는다. 완전한 SDK(에뮬레이터 있음)를 먼저 고르고, 없으면 `adb`만 있는 첫 뿌리, 그것도 없으면
/// `PATH`의 `adb`다.
pub fn discover(
    roots: &[PathBuf],
    exists: &dyn Fn(&Path) -> bool,
    adb_on_path: Option<PathBuf>,
) -> Option<Sdk> {
    let with_adb: Vec<Sdk> = roots
        .iter()
        .map(|root| Sdk {
            adb: root.join("platform-tools/adb"),
            emulator: Some(root.join("emulator/emulator")),
        })
        .filter(|sdk| exists(&sdk.adb))
        .collect();
    if let Some(full) = with_adb
        .iter()
        .find(|sdk| sdk.emulator.as_deref().is_some_and(exists))
    {
        return Some(full.clone());
    }
    if let Some(first) = with_adb.into_iter().next() {
        return Some(Sdk {
            emulator: None,
            ..first
        });
    }
    adb_on_path.map(|adb| Sdk {
        adb,
        emulator: None,
    })
}

/// 지금 이 기기에서 쓸 SDK. 없으면 `None`이다('설치 필요').
pub async fn find_sdk() -> Option<Sdk> {
    let env = process::env().await;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let roots = sdk_roots(
        &|key| env.get(key).cloned().or_else(|| std::env::var(key).ok()),
        &home,
    );
    let on_path = process::which("adb").await.ok();
    discover(&roots, &|p| p.is_file(), on_path)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbDevice {
    pub serial: String,
    pub state: String,
    pub is_emulator: bool,
    pub model: Option<String>,
}

/// `adb devices -l` 출력.
pub fn parse_adb_devices(stdout: &str) -> Vec<AdbDevice> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("List of devices") && !l.starts_with('*'))
        .filter_map(|line| {
            let mut tokens = line.split_whitespace();
            let serial = tokens.next()?.to_string();
            let mut rest: Vec<&str> = tokens.collect();
            let state = if rest.first() == Some(&"no") && rest.get(1) == Some(&"permissions") {
                rest.drain(..2);
                "no permissions".to_string()
            } else {
                rest.first()?.to_string()
            };
            let model = rest
                .iter()
                .find_map(|t| t.strip_prefix("model:"))
                .map(str::to_string);
            let is_emulator = serial.starts_with("emulator-");
            Some(AdbDevice {
                serial,
                state,
                is_emulator,
                model,
            })
        })
        .collect()
}

/// `emulator -list-avds` 출력. 로그 줄(`INFO |` 등)과 `No AVD`는 이름이 아니다.
pub fn parse_avd_list(stdout: &str) -> Vec<String> {
    const PREFIXES: [&str; 6] = ["INFO", "WARNING", "ERROR", "DEBUG", "VERBOSE", "PANIC"];
    stdout
        .lines()
        .map(str::trim)
        .filter(|l| {
            !l.is_empty()
                && !l.starts_with("No AVD")
                && !PREFIXES.iter().any(|p| {
                    l.strip_prefix(p)
                        .is_some_and(|rest| rest.starts_with(char::is_whitespace))
                })
        })
        .map(str::to_string)
        .collect()
}

/// `adb emu avd name` 출력은 이름 뒤에 `OK`가 붙는다.
pub fn first_non_status_line(stdout: &str) -> Option<String> {
    stdout
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && *l != "OK")
        .map(str::to_string)
}

/// 이 앱이 켠 지 얼마 안 돼 adb에 아직 안 보이는 AVD. 90초 안이면 '켜는 중'으로 본다.
const BOOTING_WINDOW: Duration = Duration::from_secs(90);

#[derive(Default)]
pub struct Booting(Mutex<HashMap<String, Instant>>);

impl Booting {
    pub fn mark(&self, avd: &str) {
        self.0
            .lock()
            .unwrap()
            .insert(avd.to_string(), Instant::now());
    }

    fn active(&self, avd: &str) -> bool {
        let mut map = self.0.lock().unwrap();
        map.retain(|_, at| at.elapsed() < BOOTING_WINDOW);
        map.contains_key(avd)
    }

    fn clear(&self, avd: &str) {
        self.0.lock().unwrap().remove(avd);
    }
}

async fn adb(sdk: &Sdk, args: &[&str]) -> AppResult<process::Out> {
    process::run(&sdk.adb, args, SHORT).await
}

pub async fn running_devices(sdk: &Sdk) -> AppResult<Vec<AdbDevice>> {
    Ok(parse_adb_devices(
        &adb(sdk, &["devices", "-l"]).await?.stdout,
    ))
}

async fn avd_name_of(sdk: &Sdk, serial: &str) -> Option<String> {
    let out = adb(sdk, &["-s", serial, "emu", "avd", "name"]).await.ok()?;
    if !out.success() {
        return None;
    }
    first_non_status_line(&out.stdout)
}

async fn avd_names(sdk: &Sdk) -> Vec<String> {
    let Some(emulator) = &sdk.emulator else {
        return Vec::new();
    };
    match process::run(emulator, &["-list-avds"], SHORT).await {
        Ok(out) => parse_avd_list(&out.stdout),
        Err(_) => Vec::new(),
    }
}

/// 기기 목록: 켜져 있는 것(adb)과 꺼져 있는 AVD. 켜져 있는 에뮬레이터는 AVD 이름으로 보인다.
pub async fn list(sdk: &Sdk, booting: &Booting) -> AppResult<Vec<DeviceInfo>> {
    let (running, avds) = tokio::join!(running_devices(sdk), avd_names(sdk));
    let running = running?;
    let mut devices = Vec::new();
    let mut seen_avds = Vec::new();
    for device in &running {
        // 실제 휴대폰은 보이지 않는다(spec 6.3: 모바일 탭의 범위는 에뮬레이터다). 보이면 자동 연결·다시 시작이 휴대폰에 닿는다.
        if !device.is_emulator {
            continue;
        }
        let state = match device.state.as_str() {
            "device" => DeviceState::Booted,
            "offline" | "connecting" => DeviceState::Booting,
            _ => continue,
        };
        let avd = avd_name_of(sdk, &device.serial).await;
        if let Some(avd) = &avd {
            if state == DeviceState::Booted {
                booting.clear(avd);
            }
            seen_avds.push(avd.clone());
        } else if state == DeviceState::Booting {
            continue;
        }
        let name = avd
            .or_else(|| device.model.clone())
            .unwrap_or_else(|| device.serial.clone());
        devices.push(DeviceInfo {
            id: device.serial.clone(),
            name,
            state,
            physical: false,
        });
    }
    for avd in avds {
        if seen_avds.contains(&avd) {
            continue;
        }
        let state = if booting.active(&avd) {
            DeviceState::Booting
        } else {
            DeviceState::Shutdown
        };
        devices.push(DeviceInfo {
            id: avd.clone(),
            name: avd,
            state,
            physical: false,
        });
    }
    Ok(devices)
}

/// 기기 참조(시리얼 또는 AVD 이름)를 켜져 있는 기기의 시리얼로 푼다. 켜져 있지 않으면 `None`이다.
pub async fn resolve_serial(
    sdk: &Sdk,
    id: &str,
    name: Option<&str>,
    physical: Option<bool>,
) -> AppResult<Option<String>> {
    // 실제 휴대폰은 다루지 않는다(spec 6.3). 예전에 저장된 실기기 참조도 찾지 않는다.
    if physical == Some(true) {
        return Ok(None);
    }
    let running = running_devices(sdk).await?;
    // 에뮬레이터는 AVD 이름이 식별자다. 시리얼(emulator-5554)은 포트 번호라 다시 켜면 다른 AVD의 것이 될 수 있어 믿지 않고, 이름을
    // 모르면 시리얼로 대신하지도 않는다. 꺼진 AVD를 고른 참조는 id가 곧 AVD 이름이다.
    let wanted = name.unwrap_or(id);
    for device in running
        .iter()
        .filter(|d| d.is_emulator && d.state == "device")
    {
        if let Some(avd) = avd_name_of(sdk, &device.serial).await
            && (avd == wanted || avd == id)
        {
            return Ok(Some(device.serial.clone()));
        }
    }
    Ok(None)
}

/// 앱이 띄운 에뮬레이터의 프로세스 번호(= 새 프로세스 그룹 번호). 0이면 아직 띄우기 전이거나 그 프로세스가 이미 끝났다(번호가 다른 프로세스에
/// 재사용될 수 있어 끝난 번호로는 아무것도 끄지 않는다).
pub type Pid = Arc<AtomicU32>;

/// 앱이 켠 AVD들을 끈다. adb에 붙은 것은 `adb emu kill`(상태를 저장하고 정상 종료한다), 아직 안 붙은 것(부팅 중)은 앱이 띄운 프로세스 그룹을
/// 직접 끈다. 사용자가 따로 켠 에뮬레이터는 목록에 없어 건드리지 않는다.
pub async fn kill_emulators(sdk: &Sdk, owned: &[(String, Pid)]) {
    for (avd, pid) in owned {
        if let Ok(Some(serial)) = resolve_serial(sdk, avd, Some(avd), Some(false)).await {
            if let Err(e) = adb(sdk, &["-s", &serial, "emu", "kill"]).await {
                tracing::warn!("에뮬레이터 {avd}를 끄지 못했다: {e}");
            }
            continue;
        }
        let pid = pid.load(Ordering::SeqCst);
        if pid != 0 {
            terminate_group(pid as i32).await;
        }
    }
}

/// 프로세스 그룹에 SIGTERM을 보내고 잠깐 기다린 뒤, 남았으면 SIGKILL을 보낸다.
async fn terminate_group(pgid: i32) {
    use crate::procs::signal_group;
    signal_group(pgid, libc::SIGTERM);
    for _ in 0..40 {
        if unsafe { libc::kill(-pgid, 0) } != 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    signal_group(pgid, libc::SIGKILL);
}

/// 꺼진 AVD를 뒤에서 켠다(창 없이 — Orca와 같다). 앱이 끝나도 에뮬레이터는 남는다. 4초 안에 실패로 끝나면 그 마지막 줄을 오류로 돌린다.
/// 띄우는 순간 `pid`에 프로세스 번호를 적는다(앱을 끝낼 때 부팅 중인 에뮬레이터를 직접 끄려고). 그 프로세스가 끝나면 0으로 되돌린다.
pub async fn boot_avd(sdk: &Sdk, avd: &str, booting: &Booting, pid: &Pid) -> AppResult<()> {
    boot_avd_within(sdk, avd, booting, pid, Duration::from_secs(4)).await
}

/// `boot_avd`의 시한을 정할 수 있는 꼴(시험이 짧게 준다).
async fn boot_avd_within(
    sdk: &Sdk,
    avd: &str,
    booting: &Booting,
    pid: &Pid,
    early_window: Duration,
) -> AppResult<()> {
    let Some(emulator) = &sdk.emulator else {
        return Err(AppError::tool_missing("emulator"));
    };
    if !avd_names(sdk).await.iter().any(|n| n == avd) {
        return Err(AppError::new(
            NOT_FOUND,
            format!("AVD {avd}을(를) 찾을 수 없다"),
        ));
    }
    let env = process::env().await;
    let mut child = Command::new(emulator)
        .env_clear()
        .envs(env.iter())
        .args(["-avd", avd, "-no-window"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        // 새 프로세스 그룹: 런처가 띄운 qemu까지 그룹째 끌 수 있다.
        .process_group(0)
        .spawn()?;
    pid.store(child.id().unwrap_or(0), Ordering::SeqCst);
    booting.mark(avd);
    // stderr는 에뮬레이터가 끝날 때까지 끝까지 읽어 버린다. 읽는 쪽을 닫으면 늦게 로그를 쓰는 에뮬레이터가 SIGPIPE로 죽는다.
    // 첫 시한 안에 실패했을 때 사유로 쓰도록 끝 몇 줄만 쥔다.
    let tail = Arc::new(Mutex::new(Vec::<String>::new()));
    let drain = child.stderr.take().map(|stderr| {
        let tail = tail.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let mut tail = tail.lock().unwrap();
                        tail.push(String::from_utf8_lossy(&line).trim_end().to_string());
                        if tail.len() > 3 {
                            tail.remove(0);
                        }
                    }
                }
            }
        })
    });
    let waited = tokio::time::timeout(early_window, child.wait()).await;
    if waited.is_ok() {
        pid.store(0, Ordering::SeqCst);
    }
    match waited {
        Ok(Ok(status)) if !status.success() => {
            booting.clear(avd);
            if let Some(drain) = drain {
                // 닫힌 파이프의 마지막 줄이 모이도록 잠깐 기다린다.
                let _ = tokio::time::timeout(Duration::from_millis(500), drain).await;
            }
            let tail = tail.lock().unwrap().join("\n");
            Err(AppError::new(
                IO,
                if tail.is_empty() {
                    format!("에뮬레이터가 곧바로 끝났다 ({status})")
                } else {
                    tail
                },
            ))
        }
        Ok(Err(e)) => Err(e.into()),
        // 깨끗이 끝났다(런처가 실제 에뮬레이터에 넘긴 경우). stderr 읽기는 계속 돈다.
        Ok(Ok(_)) => Ok(()),
        // 계속 도는 에뮬레이터는 그대로 두고, 종료 신호만 받아 간다(좀비를 남기지 않는다).
        Err(_) => {
            let pid = pid.clone();
            tokio::spawn(async move {
                let _ = child.wait().await;
                pid.store(0, Ordering::SeqCst);
            });
            Ok(())
        }
    }
}

/// 홈(`KEYCODE_HOME`=3)·전원(`KEYCODE_POWER`=26).
pub async fn keyevent(sdk: &Sdk, serial: &str, code: u32) -> AppResult<()> {
    let code = code.to_string();
    adb(sdk, &["-s", serial, "shell", "input", "keyevent", &code])
        .await?
        .ok("adb keyevent")
        .map(|_| ())
}

pub const KEY_HOME: u32 = 3;
pub const KEY_POWER: u32 = 26;

/// 다시 시작: 기기를 다시 부팅한다. 에뮬레이터 프로세스는 그대로 두고 안의 Android만 다시 뜬다.
pub async fn reboot(sdk: &Sdk, serial: &str) -> AppResult<()> {
    adb(sdk, &["-s", serial, "reboot"])
        .await?
        .ok("adb reboot")
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fs(files: &'static [&'static str]) -> impl Fn(&Path) -> bool {
        move |p| files.iter().any(|f| Path::new(f) == p)
    }

    // 잡는 결함: adb만 있는 뿌리가 먼저 와도 에뮬레이터가 있는 완전한 SDK를 놓친다(AVD를 못 켠다).
    #[test]
    fn prefers_full_sdk_over_adb_only_root() {
        let roots = vec![PathBuf::from("/a"), PathBuf::from("/b")];
        let exists = fs(&[
            "/a/platform-tools/adb",
            "/b/platform-tools/adb",
            "/b/emulator/emulator",
        ]);
        let sdk = discover(&roots, &exists, None).unwrap();
        assert_eq!(sdk.adb, PathBuf::from("/b/platform-tools/adb"));
        assert_eq!(sdk.emulator, Some(PathBuf::from("/b/emulator/emulator")));
    }

    // 잡는 결함: 에뮬레이터 없는 뿌리가 에뮬레이터 경로를 그대로 들고 가 존재하지 않는 파일을 실행한다.
    #[test]
    fn adb_only_root_has_no_emulator_and_missing_sdk_is_none() {
        let roots = vec![PathBuf::from("/a")];
        let sdk = discover(&roots, &fs(&["/a/platform-tools/adb"]), None).unwrap();
        assert_eq!(sdk.emulator, None);
        assert_eq!(discover(&roots, &fs(&[]), None), None);
        let on_path = discover(&roots, &fs(&[]), Some(PathBuf::from("/usr/bin/adb"))).unwrap();
        assert_eq!(on_path.adb, PathBuf::from("/usr/bin/adb"));
    }

    // 잡는 결함: 환경 변수가 기본 위치보다 뒤로 밀리거나 빈 값이 뿌리로 들어간다.
    #[test]
    fn roots_put_env_first_then_defaults() {
        let env = |k: &str| match k {
            "ANDROID_HOME" => Some("/h".to_string()),
            "ANDROID_SDK_ROOT" => Some(String::new()),
            _ => None,
        };
        let roots = sdk_roots(&env, Path::new("/Users/u"));
        assert_eq!(
            roots,
            [
                PathBuf::from("/h"),
                PathBuf::from("/Users/u/Library/Android/sdk"),
                PathBuf::from("/opt/homebrew/share/android-commandlinetools"),
            ]
        );
    }

    // 잡는 결함: `no permissions`(토큰 둘)와 `model:` 속성 때문에 상태·이름이 밀려 읽힌다.
    #[test]
    fn parses_adb_devices_l() {
        let out = "List of devices attached\nemulator-5554          device product:sdk model:Pixel_8 device:emu\nR58M no permissions usb:1 model:SM_G\n* daemon started\n";
        let devices = parse_adb_devices(out);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].serial, "emulator-5554");
        assert!(devices[0].is_emulator);
        assert_eq!(devices[0].model.as_deref(), Some("Pixel_8"));
        assert_eq!(devices[1].state, "no permissions");
        assert_eq!(devices[1].model.as_deref(), Some("SM_G"));
    }

    // 잡는 결함: 에뮬레이터 로그 줄이 AVD 이름으로 목록에 뜬다. 이름이 `INFO`로 시작해도 로그가 아니면 남는다.
    #[test]
    fn avd_list_drops_log_lines_but_keeps_lookalike_names() {
        let out = "INFO    | Storing crashdata\nPixel_8\nPixelWARNINGTest\nNo AVD found\n";
        assert_eq!(parse_avd_list(out), ["Pixel_8", "PixelWARNINGTest"]);
        assert_eq!(
            first_non_status_line("Pixel_8\nOK\n").as_deref(),
            Some("Pixel_8")
        );
    }

    use std::os::unix::fs::PermissionsExt;

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// 에뮬레이터 둘이 떠 있는 가짜 adb: 5554는 Pixel_9, 5556은 Pixel_8.
    fn two_emulators(dir: &Path) -> Sdk {
        let adb = script(
            dir,
            "adb",
            r#"case "$1" in
  devices) printf 'List of devices attached\nemulator-5554 device product:x model:a\nemulator-5556 device product:x model:b\nR58M device product:y model:SM_G\n' ;;
  -s) if [ "$3" = emu ]; then case "$2" in emulator-5554) echo Pixel_9; echo OK ;; emulator-5556) echo Pixel_8; echo OK ;; esac; fi ;;
esac"#,
        );
        Sdk {
            adb,
            emulator: None,
        }
    }

    // 잡는 결함: 저장해 둔 시리얼(emulator-5554, 포트 기반)이 지금은 다른 AVD(Pixel_9)의 것인데 이름보다 먼저 믿어 엉뚱한 에뮬레이터에 붙는다.
    #[tokio::test]
    async fn an_emulator_is_found_by_avd_name_not_by_a_reused_serial() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = two_emulators(dir.path());
        let found = resolve_serial(&sdk, "emulator-5554", Some("Pixel_8"), None)
            .await
            .unwrap();
        assert_eq!(found.as_deref(), Some("emulator-5556"));
        // 그 AVD가 떠 있지 않으면 같은 시리얼의 다른 에뮬레이터로 대신하지 않는다.
        let none = resolve_serial(&sdk, "emulator-5554", Some("Pixel_Gone"), None)
            .await
            .unwrap();
        assert_eq!(none, None);
        // 실제 휴대폰(R58M)은 시리얼로도 찾지 않는다.
        let phone = resolve_serial(&sdk, "R58M", Some("SM_G"), None)
            .await
            .unwrap();
        assert_eq!(phone, None);
    }

    // 잡는 결함: USB 디버깅이 승인된 실제 휴대폰이 기기 목록에 들어가 모바일 탭이 그 휴대폰에 자동 연결되고 '다시 시작'이 재부팅한다.
    #[tokio::test]
    async fn the_device_list_has_emulators_only() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = two_emulators(dir.path());
        let devices = list(&sdk, &Booting::default()).await.unwrap();
        let names: Vec<&str> = devices.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["Pixel_9", "Pixel_8"]);
        assert!(devices.iter().all(|d| !d.physical));
    }

    // 잡는 결함: 앱을 끝낼 때 앱이 켠 에뮬레이터를 끄지 않아 창 없이 RAM·CPU를 쓰며 남거나, 사용자가 따로 켠 에뮬레이터까지 끈다.
    #[tokio::test]
    async fn killing_owned_emulators_leaves_other_emulators_and_stopped_ones_alone() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("kills");
        let adb = script(
            dir.path(),
            "adb",
            &format!(
                r#"case "$1" in
  devices) printf 'List of devices attached\nemulator-5554 device product:x model:a\nemulator-5556 device product:x model:b\n' ;;
  -s) if [ "$3" = emu ] && [ "$4" = avd ]; then case "$2" in emulator-5554) echo Pixel_9; echo OK ;; emulator-5556) echo Pixel_8; echo OK ;; esac; fi
      if [ "$3" = emu ] && [ "$4" = kill ]; then echo "$2" >> {}; fi ;;
esac"#,
                log.display()
            ),
        );
        let sdk = Sdk {
            adb,
            emulator: None,
        };
        // Pixel_8은 앱이 켰고, Pixel_Off는 앱이 켰지만 지금은 꺼져 있다. Pixel_9는 사용자가 켠 것이라 목록에 없다.
        kill_emulators(
            &sdk,
            &[
                ("Pixel_8".to_string(), Pid::default()),
                ("Pixel_Off".to_string(), Pid::default()),
            ],
        )
        .await;
        assert_eq!(
            std::fs::read_to_string(&log).unwrap().trim(),
            "emulator-5556"
        );
    }

    // 잡는 결함: 에뮬레이터가 adb에 붙기 전(부팅 중)에 앱을 끝내면 앱이 띄운 창 없는 에뮬레이터가 그대로 남는다.
    // 끝난 프로세스의 번호(0)로는 아무것도 끄지 않는다.
    #[tokio::test]
    async fn an_emulator_still_booting_is_ended_by_its_process_group() {
        let dir = tempfile::tempdir().unwrap();
        // adb에는 아무 기기도 안 붙어 있다. 에뮬레이터 런처는 자식(qemu 구실)을 하나 띄운다.
        let adb = script(dir.path(), "adb", r#"echo 'List of devices attached'"#);
        let sdk = Sdk {
            adb,
            emulator: None,
        };
        let child_pid_file = dir.path().join("grandchild");
        let mut launcher = Command::new("sh")
            .args([
                "-c",
                &format!("sleep 30 & echo $! > {}; wait", child_pid_file.display()),
            ])
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = Pid::default();
        pid.store(launcher.id().unwrap(), Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let grandchild: i32 = std::fs::read_to_string(&child_pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(unsafe { libc::kill(grandchild, 0) } == 0);

        kill_emulators(&sdk, &[("Pixel_8".to_string(), pid)]).await;

        assert!(launcher.wait().await.is_ok());
        for _ in 0..40 {
            if unsafe { libc::kill(grandchild, 0) } != 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            unsafe { libc::kill(grandchild, 0) } != 0,
            "그룹의 자식이 남았다"
        );

        // 이미 끝난 프로세스(번호 0)는 건드리지 않는다.
        kill_emulators(&sdk, &[("Pixel_8".to_string(), Pid::default())]).await;
    }

    // 잡는 결함: 소유 기록이 4초 첫 대기가 끝난 뒤에야 생겨, 그 사이 앱을 끝내면 띄운 에뮬레이터를 기록 없이 놓친다. 띄우는 순간 번호가 적혀야 하고,
    // 프로세스가 끝나면 0으로 돌아와 재사용된 번호를 끄지 않는다.
    #[tokio::test]
    async fn the_process_number_is_recorded_when_spawned_and_cleared_when_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let emulator = script(
            dir.path(),
            "emulator",
            r#"if [ "$1" = "-list-avds" ]; then echo Pixel_8; exit 0; fi
sleep 2"#,
        );
        let sdk = Sdk {
            adb: dir.path().join("adb"),
            emulator: Some(emulator),
        };
        let pid = Pid::default();
        let booting = Booting::default();
        let task = {
            let pid = pid.clone();
            tokio::spawn(async move {
                boot_avd_within(&sdk, "Pixel_8", &booting, &pid, Duration::from_millis(1200)).await
            })
        };
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!task.is_finished(), "첫 대기가 아직 끝나지 않았다");
        assert_ne!(
            pid.load(Ordering::SeqCst),
            0,
            "첫 대기 안에 번호가 적혀야 한다"
        );
        task.await.unwrap().unwrap();
        for _ in 0..100 {
            if pid.load(Ordering::SeqCst) == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("끝난 프로세스의 번호가 남았다");
    }

    // 잡는 결함: AVD 이름을 모르는 참조가 시리얼만으로 떠 있는 아무 에뮬레이터에나 붙는다(포트 번호는 다른 AVD의 것일 수 있다).
    #[tokio::test]
    async fn an_emulator_reference_without_a_name_does_not_fall_back_to_the_serial() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = two_emulators(dir.path());
        assert_eq!(
            resolve_serial(&sdk, "emulator-5554", None, None)
                .await
                .unwrap(),
            None
        );
        // 예전에 저장된 실기기 참조는 이름이 떠 있는 에뮬레이터와 같아도 찾지 않는다.
        for (id, name) in [
            ("R58M", "Pixel_8"),
            ("Gone", "Pixel_8"),
            ("emulator-5556", "Pixel_8"),
        ] {
            assert_eq!(
                resolve_serial(&sdk, id, Some(name), Some(true))
                    .await
                    .unwrap(),
                None,
                "{id}"
            );
        }
        assert_eq!(
            resolve_serial(&sdk, "R58M", Some("R58M"), Some(false))
                .await
                .unwrap(),
            None
        );
    }

    // 잡는 결함: 켠 지 4초 뒤 stderr 파이프를 닫아, 에뮬레이터가 늦게 로그를 쓰다 SIGPIPE로 죽는다.
    #[tokio::test]
    async fn emulator_keeps_running_after_the_early_window_even_when_it_logs_later() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("survived");
        let emulator = script(
            dir.path(),
            "emulator",
            &format!(
                r#"if [ "$1" = "-list-avds" ]; then echo Pixel_8; exit 0; fi
sleep 0.6
echo "late log line" >&2
echo ok > {}
sleep 0.2"#,
                marker.display()
            ),
        );
        let sdk = Sdk {
            adb: dir.path().join("adb"),
            emulator: Some(emulator),
        };
        boot_avd_within(
            &sdk,
            "Pixel_8",
            &Booting::default(),
            &Pid::default(),
            Duration::from_millis(150),
        )
        .await
        .unwrap();
        for _ in 0..40 {
            if marker.exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("에뮬레이터가 늦은 로그를 쓰다 죽었다");
    }
}
