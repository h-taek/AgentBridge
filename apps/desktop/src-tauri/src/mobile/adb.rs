//! Android: SDK 찾기, 기기 찾기, 에뮬레이터 켜기, 단추. Orca `android-sdk-discovery.ts`·`android-device-inventory.ts`·
//! `android-avd-boot.ts`와 같은 방식이다. SDK가 없으면 대신 설치하지 않고 '설치 필요' 안내만 한다.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

use super::process::{self, SHORT};
use super::types::{DeviceInfo, DeviceState};
use crate::error::{AppError, AppResult, IO, NOT_FOUND, UNAVAILABLE};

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

/// 앱이 띄운 에뮬레이터 인스턴스 하나: 우리 자식 프로세스(새 프로세스 그룹)와 그것이 붙을 시리얼이다. 소유는 이 인스턴스에만 있다 — AVD 이름이
/// 아니라 우리가 띄운 프로세스에 묶여, 사용자가 이 인스턴스를 끄고 같은 AVD를 다시 켜도 그 새 인스턴스는 우리 것이 아니다.
///
/// 자식 핸들을 쥐고 있으니 프로세스를 거두기(`try_wait`) 전에는 그 번호가 다른 프로세스에 재사용되지 않는다. 신호는 같은 잠금 안에서 '아직 안
/// 거뒀는지'를 다시 확인하고 보낸다.
pub struct Instance {
    pub avd: String,
    /// 우리가 `-port`로 고른 시리얼(`emulator-<포트>`). 포트를 못 골랐으면 `None`이다.
    pub serial: Option<String>,
    pgid: i32,
    child: tokio::sync::Mutex<Child>,
}

impl Instance {
    fn new(avd: &str, serial: Option<String>, child: Child) -> Option<Self> {
        Some(Self {
            avd: avd.to_string(),
            serial,
            pgid: i32::try_from(child.id()?).ok()?,
            child: tokio::sync::Mutex::new(child),
        })
    }

    /// 프로세스가 끝났으면 거두고 그 상태를 돌려준다. 아직 돌면 `None`.
    pub async fn exit_status(&self) -> Option<std::process::ExitStatus> {
        self.child.lock().await.try_wait().ok().flatten()
    }

    /// 아직 돌고 있는가(거두기 전).
    pub async fn running(&self) -> bool {
        self.exit_status().await.is_none()
    }

    /// 아직 안 거둔 인스턴스의 그룹에만 신호를 보낸다. 거둔 뒤(번호가 재사용될 수 있다)에는 보내지 않고 `false`다.
    async fn signal(&self, signal: i32) -> bool {
        let mut child = self.child.lock().await;
        if child.try_wait().ok().flatten().is_some() {
            return false;
        }
        crate::procs::signal_group(self.pgid, signal);
        true
    }

    /// SIGTERM을 보내고 잠깐 기다린 뒤, 아직 안 거뒀으면 다시 확인하고 SIGKILL을 보낸다.
    pub async fn terminate(&self) {
        if !self.signal(libc::SIGTERM).await {
            return;
        }
        for _ in 0..40 {
            if !self.running().await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        self.signal(libc::SIGKILL).await;
    }

    /// 프로세스가 끝나길 최대 `limit`까지 기다린다. 끝났으면 `true`.
    async fn ended_within(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if !self.running().await {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}

/// 다른 모듈의 시험이 쓰는 가짜 인스턴스(바로 끝나는 프로세스).
#[cfg(test)]
pub fn test_instance(avd: &str) -> Arc<Instance> {
    let child = Command::new("true").process_group(0).spawn().unwrap();
    Arc::new(Instance::new(avd, None, child).unwrap())
}

/// 앱이 띄워 아직 도는 에뮬레이터를 끈다. adb에 붙은 것은 `adb emu kill`(상태를 저장하고 정상 종료한다), 못 끝나거나 아직 안 붙은 것(부팅
/// 중)은 앱이 띄운 프로세스 그룹을 직접 끈다. 이미 끝난 인스턴스(사용자가 끈 것)와 사용자가 따로 켠 에뮬레이터는 건드리지 않는다.
pub async fn kill_emulators(sdk: &Sdk, owned: &[Arc<Instance>]) {
    for instance in owned {
        if !instance.running().await {
            continue;
        }
        if let Some(serial) = &instance.serial {
            if let Err(e) = adb(sdk, &["-s", serial, "emu", "kill"]).await {
                tracing::warn!("에뮬레이터 {}를 끄지 못했다: {e}", instance.avd);
            }
            if instance.ended_within(Duration::from_secs(2)).await {
                continue;
            }
        }
        instance.terminate().await;
    }
}

/// 에뮬레이터가 쓸 포트 쌍(콘솔 `n`·adb `n+1`)을 고른다: 5554부터 짝수로, adb에 이미 보이는 시리얼과 지금 쓰는 포트는 피한다.
async fn free_emulator_port(running: &[AdbDevice]) -> Option<u16> {
    for port in (5554..=5584u16).step_by(2) {
        if running
            .iter()
            .any(|d| d.serial == format!("emulator-{port}"))
        {
            continue;
        }
        let console = tokio::net::TcpListener::bind(("127.0.0.1", port)).await;
        let adb_port = tokio::net::TcpListener::bind(("127.0.0.1", port + 1)).await;
        if console.is_ok() && adb_port.is_ok() {
            return Some(port);
        }
    }
    None
}

/// 꺼진 AVD를 뒤에서 켠다(창 없이 — Orca와 같다). 앱이 끝나도 에뮬레이터는 남는다. 4초 안에 실패로 끝나면 그 마지막 줄을 오류로 돌린다.
/// 띄운 직후(첫 대기 전에) `register`로 인스턴스를 알린다. `register`가 `false`면(앱이 끝나는 중) 방금 띄운 인스턴스를 스스로 끄고 거절한다.
pub async fn boot_avd(
    sdk: &Sdk,
    avd: &str,
    booting: &Booting,
    register: &(dyn Fn(Arc<Instance>) -> bool + Sync),
) -> AppResult<()> {
    boot_avd_within(sdk, avd, booting, register, Duration::from_secs(4)).await
}

/// `boot_avd`의 시한을 정할 수 있는 꼴(시험이 짧게 준다).
async fn boot_avd_within(
    sdk: &Sdk,
    avd: &str,
    booting: &Booting,
    register: &(dyn Fn(Arc<Instance>) -> bool + Sync),
    early_window: Duration,
) -> AppResult<()> {
    let Some(emulator) = &sdk.emulator else {
        return Err(AppError::tool_missing("emulator"));
    };
    if !avd_names(sdk).await.iter().any(|n| n == avd) {
        return Err(
            AppError::new(NOT_FOUND, format!("AVD {avd}을(를) 찾을 수 없다"))
                .with_text("mobile.no-avd", [("name", avd.to_string())]),
        );
    }
    let env = process::env().await;
    let running = running_devices(sdk).await.unwrap_or_default();
    let port = free_emulator_port(&running).await;
    let mut command = Command::new(emulator);
    command
        .env_clear()
        .envs(env.iter())
        .args(["-avd", avd, "-no-window"]);
    if let Some(port) = port {
        command.args(["-port", &port.to_string()]);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        // 새 프로세스 그룹: 런처가 띄운 qemu까지 그룹째 끌 수 있다.
        .process_group(0)
        .spawn()?;
    let stderr = child.stderr.take();
    let Some(instance) = Instance::new(avd, port.map(|p| format!("emulator-{p}")), child) else {
        return Err(AppError::new(IO, "에뮬레이터 프로세스 번호를 알 수 없다"));
    };
    let instance = Arc::new(instance);
    if !register(instance.clone()) {
        instance.terminate().await;
        return Err(AppError::new(
            UNAVAILABLE,
            "앱이 끝나는 중이라 기기를 켜지 않는다",
        ));
    }
    booting.mark(avd);
    // 끝난 프로세스를 거둔다(좀비를 남기지 않는다). 아직 거두기 전에는 번호가 재사용되지 않으니 신호가 안전하다.
    let reaper = instance.clone();
    tokio::spawn(async move {
        while reaper.running().await {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    });
    // stderr는 에뮬레이터가 끝날 때까지 끝까지 읽어 버린다. 읽는 쪽을 닫으면 늦게 로그를 쓰는 에뮬레이터가 SIGPIPE로 죽는다.
    // 첫 시한 안에 실패했을 때 사유로 쓰도록 끝 몇 줄만 쥔다.
    let tail = Arc::new(Mutex::new(Vec::<String>::new()));
    let drain = stderr.map(|stderr| {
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
    let deadline = Instant::now() + early_window;
    let status = loop {
        if let Some(status) = instance.exit_status().await {
            break Some(status);
        }
        if Instant::now() >= deadline {
            break None;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    match status {
        Some(status) if !status.success() => {
            booting.clear(avd);
            if let Some(drain) = drain {
                // 닫힌 파이프의 마지막 줄이 모이도록 잠깐 기다린다.
                let _ = tokio::time::timeout(Duration::from_millis(500), drain).await;
            }
            let tail = tail.lock().unwrap().join("\n");
            Err(if tail.is_empty() {
                AppError::new(IO, format!("에뮬레이터가 곧바로 끝났다 ({status})"))
                    .with_text("mobile.emulator-exited", [("status", status.to_string())])
            } else {
                AppError::external(IO, tail)
            })
        }
        // 깨끗이 끝났거나(런처가 넘긴 경우) 계속 돈다. 끝난 인스턴스는 더 우리 소유가 아니다.
        _ => Ok(()),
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

    /// `script`를 새 프로세스 그룹으로 띄워 인스턴스로 만든다(가짜 에뮬레이터 런처).
    fn instance(avd: &str, serial: Option<&str>, script: &str) -> Arc<Instance> {
        let child = Command::new("sh")
            .args(["-c", script])
            .process_group(0)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Arc::new(Instance::new(avd, serial.map(str::to_string), child).unwrap())
    }

    /// 가짜 adb: `emulator-5556`에 같은 AVD(Pixel_8)를 사용자가 다시 켰다. `emu kill`은 `kills` 파일에 적고, `killable`이면 시리얼 5554의 프로세스를 끈다.
    fn fake_adb(dir: &Path, kills: &Path, pidfile: &Path, killable: bool) -> Sdk {
        let adb = script(
            dir,
            "adb",
            &format!(
                r#"case "$1" in
  devices) printf 'List of devices attached\nemulator-5556 device product:x model:b\n' ;;
  -s) if [ "$3" = emu ] && [ "$4" = avd ]; then echo Pixel_8; echo OK; fi
      if [ "$3" = emu ] && [ "$4" = kill ]; then echo "$2" >> {kills}; if [ "{killable}" = true ] && [ "$2" = emulator-5554 ]; then kill $(cat {pid}); fi; fi ;;
esac"#,
                kills = kills.display(),
                pid = pidfile.display(),
                killable = killable
            ),
        );
        Sdk {
            adb,
            emulator: None,
        }
    }

    // 잡는 결함: 앱이 켠 인스턴스를 사용자가 끄고 같은 AVD를 다시 켰는데, AVD 이름으로 찾아 앱 종료 때 사용자의 인스턴스를 끈다.
    // 소유는 우리가 띄운 인스턴스(자식 프로세스)에 묶여, 그것이 끝났으면 풀린다.
    #[tokio::test]
    async fn an_instance_the_user_stopped_and_relaunched_is_not_ours_any_more() {
        let dir = tempfile::tempdir().unwrap();
        let (kills, pidfile) = (dir.path().join("kills"), dir.path().join("pid"));
        let sdk = fake_adb(dir.path(), &kills, &pidfile, false);
        let ended = instance("Pixel_8", Some("emulator-5554"), "exit 0");
        assert!(ended.ended_within(Duration::from_secs(2)).await);

        kill_emulators(&sdk, &[ended]).await;

        assert!(!kills.exists(), "사용자의 인스턴스를 껐다");
    }

    // 잡는 결함: 소유 인스턴스를 끌 때 다른 시리얼에 `emu kill`을 보내거나, adb가 못 끈 인스턴스를 그대로 둔다. 앱이 켠 인스턴스는 자기 시리얼로만 끄고,
    // 안 꺼지면 그룹을 직접 끈다.
    #[tokio::test]
    async fn an_owned_instance_is_killed_by_its_own_serial_then_by_its_group() {
        let dir = tempfile::tempdir().unwrap();
        let (kills, pidfile) = (dir.path().join("kills"), dir.path().join("pid"));
        let launch = format!("echo $$ > {}; exec sleep 30", pidfile.display());

        let sdk = fake_adb(dir.path(), &kills, &pidfile, true);
        let owned = instance("Pixel_8", Some("emulator-5554"), &launch);
        tokio::time::sleep(Duration::from_millis(300)).await;
        kill_emulators(&sdk, std::slice::from_ref(&owned)).await;
        assert_eq!(
            std::fs::read_to_string(&kills).unwrap().trim(),
            "emulator-5554"
        );
        assert!(!owned.running().await);

        // adb가 끄지 못하는(아직 안 붙은) 인스턴스는 그룹을 직접 끈다.
        std::fs::remove_file(&kills).unwrap();
        let sdk = fake_adb(dir.path(), &kills, &pidfile, false);
        let stuck = instance("Pixel_8", Some("emulator-5554"), "sleep 30 & wait");
        kill_emulators(&sdk, std::slice::from_ref(&stuck)).await;
        assert!(!stuck.running().await);
    }

    // 잡는 결함: 에뮬레이터가 adb에 붙기 전(부팅 중, 시리얼 없음)에 앱을 끝내면 앱이 띄운 창 없는 에뮬레이터가 남는다. 런처가 띄운 자식까지 그룹째 끈다.
    #[tokio::test]
    async fn an_instance_not_attached_yet_is_ended_with_its_children() {
        let dir = tempfile::tempdir().unwrap();
        let adb = script(dir.path(), "adb", r#"echo 'List of devices attached'"#);
        let sdk = Sdk {
            adb,
            emulator: None,
        };
        let pidfile = dir.path().join("grandchild");
        let launcher = instance(
            "Pixel_8",
            None,
            &format!("sleep 30 & echo $! > {}; wait", pidfile.display()),
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        let grandchild: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(unsafe { libc::kill(grandchild, 0) } == 0);

        kill_emulators(&sdk, std::slice::from_ref(&launcher)).await;

        assert!(!launcher.running().await);
        for _ in 0..40 {
            if unsafe { libc::kill(grandchild, 0) } != 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("그룹의 자식이 남았다");
    }

    // 잡는 결함: 이미 거둔(끝난) 인스턴스의 번호로 신호를 보내 번호를 재사용한 다른 프로세스를 끈다. 거두기 전에 SIGTERM을 무시하는 인스턴스는
    // SIGKILL 전에 다시 확인하고 끝까지 끈다.
    #[tokio::test]
    async fn signals_go_only_to_a_not_yet_reaped_instance_and_escalate_to_kill() {
        let ended = instance("Pixel_8", None, "exit 0");
        assert!(ended.ended_within(Duration::from_secs(2)).await);
        assert!(
            !ended.signal(libc::SIGTERM).await,
            "거둔 인스턴스에 신호를 보냈다"
        );

        let stubborn = instance(
            "Pixel_8",
            None,
            "trap '' TERM; while true; do sleep 1; done",
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
        stubborn.terminate().await;
        assert!(stubborn.ended_within(Duration::from_secs(2)).await);
    }

    // 잡는 결함: 소유 기록이 첫 대기가 끝난 뒤에야 생겨 그 사이 앱을 끝내면 띄운 에뮬레이터를 놓친다(띄운 직후 알려야 한다). 앱이 끝나는 중이라
    // 알림이 거절되면 방금 띄운 에뮬레이터를 스스로 끄고 거절해야 종료 뒤 에뮬레이터가 뜨지 않는다. 포트는 우리가 골라 시리얼을 안다.
    #[tokio::test]
    async fn a_launched_emulator_is_registered_at_once_and_ended_when_registration_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let argfile = dir.path().join("args");
        let emulator = script(
            dir.path(),
            "emulator",
            &format!(
                r#"if [ "$1" = "-list-avds" ]; then echo Pixel_8; exit 0; fi
echo "$@" > {}
exec sleep 30"#,
                argfile.display()
            ),
        );
        let sdk = Sdk {
            adb: dir.path().join("adb"),
            emulator: Some(emulator),
        };
        let seen: Arc<Mutex<Option<Arc<Instance>>>> = Arc::default();
        let handle = {
            let (sdk, seen) = (
                Sdk {
                    adb: sdk.adb.clone(),
                    emulator: sdk.emulator.clone(),
                },
                seen.clone(),
            );
            tokio::spawn(async move {
                boot_avd_within(
                    &sdk,
                    "Pixel_8",
                    &Booting::default(),
                    &|i| {
                        *seen.lock().unwrap() = Some(i);
                        true
                    },
                    Duration::from_millis(1500),
                )
                .await
            })
        };
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!handle.is_finished(), "첫 대기가 아직 끝나지 않았다");
        let instance = seen
            .lock()
            .unwrap()
            .clone()
            .expect("첫 대기 안에 인스턴스가 알려져야 한다");
        assert!(instance.running().await);
        assert!(
            instance
                .serial
                .as_deref()
                .is_some_and(|s| s.starts_with("emulator-55"))
        );
        assert!(std::fs::read_to_string(&argfile).unwrap().contains("-port"));
        handle.await.unwrap().unwrap();
        instance.terminate().await;
        assert!(instance.ended_within(Duration::from_secs(2)).await);

        // 앱이 끝나는 중: 알림이 거절되면 방금 띄운 것을 끄고 거절한다.
        let refused: Mutex<Option<Arc<Instance>>> = Mutex::new(None);
        let err = boot_avd_within(
            &sdk,
            "Pixel_8",
            &Booting::default(),
            &|i| {
                *refused.lock().unwrap() = Some(i);
                false
            },
            Duration::from_millis(300),
        )
        .await
        .unwrap_err();
        assert_eq!(err.kind, crate::error::UNAVAILABLE);
        let instance = refused.lock().unwrap().clone().unwrap();
        assert!(!instance.running().await, "거절된 에뮬레이터가 남았다");
    }

    // 잡는 결함: 포트를 이미 adb에 보이는 에뮬레이터와 겹치게 골라 새 에뮬레이터가 못 뜨거나 시리얼을 잘못 안다.
    #[tokio::test]
    async fn the_chosen_port_avoids_serials_adb_already_shows() {
        let running = vec![AdbDevice {
            serial: "emulator-5554".into(),
            state: "device".into(),
            is_emulator: true,
            model: None,
        }];
        let port = free_emulator_port(&running).await.unwrap();
        assert!(
            port != 5554 && port % 2 == 0 && (5554..=5584).contains(&port),
            "{port}"
        );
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
            &|_| true,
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
