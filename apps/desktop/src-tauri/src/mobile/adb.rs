//! Android: SDK 찾기, 기기 찾기, 에뮬레이터 켜기, 단추. Orca `android-sdk-discovery.ts`·`android-device-inventory.ts`·
//! `android-avd-boot.ts`와 같은 방식이다. SDK가 없으면 대신 설치하지 않고 '설치 필요' 안내만 한다.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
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
        let state = match device.state.as_str() {
            "device" => DeviceState::Booted,
            "offline" | "connecting" => DeviceState::Booting,
            _ => continue,
        };
        let avd = if device.is_emulator {
            avd_name_of(sdk, &device.serial).await
        } else {
            None
        };
        if let Some(avd) = &avd {
            if state == DeviceState::Booted {
                booting.clear(avd);
            }
            seen_avds.push(avd.clone());
        } else if device.is_emulator && state == DeviceState::Booting {
            continue;
        }
        let name = avd
            .or_else(|| device.model.clone())
            .unwrap_or_else(|| device.serial.clone());
        devices.push(DeviceInfo {
            id: device.serial.clone(),
            name,
            state,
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
        });
    }
    Ok(devices)
}

/// 기기 참조(시리얼 또는 AVD 이름)를 켜져 있는 기기의 시리얼로 푼다. 켜져 있지 않으면 `None`이다.
pub async fn resolve_serial(sdk: &Sdk, id: &str, name: Option<&str>) -> AppResult<Option<String>> {
    let running = running_devices(sdk).await?;
    if running
        .iter()
        .any(|d| d.serial == id && d.state == "device")
    {
        return Ok(Some(id.to_string()));
    }
    for device in running
        .iter()
        .filter(|d| d.is_emulator && d.state == "device")
    {
        if let Some(avd) = avd_name_of(sdk, &device.serial).await
            && (avd == id || Some(avd.as_str()) == name)
        {
            return Ok(Some(device.serial.clone()));
        }
    }
    Ok(None)
}

/// 꺼진 AVD를 뒤에서 켠다(창 없이 — Orca와 같다). 앱이 끝나도 에뮬레이터는 남는다. 4초 안에 실패로 끝나면 그 마지막 줄을 오류로 돌린다.
pub async fn boot_avd(sdk: &Sdk, avd: &str, booting: &Booting) -> AppResult<()> {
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
        .spawn()?;
    booting.mark(avd);
    let mut tail: Vec<String> = Vec::new();
    let stderr = child.stderr.take();
    let early = tokio::time::timeout(Duration::from_secs(4), async {
        if let Some(stderr) = stderr {
            let mut lines = BufReader::new(stderr).lines();
            // 에뮬레이터가 계속 도는 동안은 4초 시한이 끊는다. 로그만 모은다.
            let reader = async {
                while let Ok(Some(line)) = lines.next_line().await {
                    tail.push(line);
                    if tail.len() > 3 {
                        tail.remove(0);
                    }
                }
            };
            tokio::select! { () = reader => {}, status = child.wait() => return Some(status) }
        }
        Some(child.wait().await)
    })
    .await;
    match early {
        Ok(Some(Ok(status))) if !status.success() => {
            booting.clear(avd);
            Err(AppError::new(
                IO,
                if tail.is_empty() {
                    format!("에뮬레이터가 곧바로 끝났다 ({status})")
                } else {
                    tail.join("\n")
                },
            ))
        }
        Ok(Some(Err(e))) => Err(e.into()),
        _ => {
            // 계속 도는 에뮬레이터는 그대로 두고, 종료 신호만 받아 간다(좀비를 남기지 않는다).
            tokio::spawn(async move {
                let _ = child.wait().await;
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
}
