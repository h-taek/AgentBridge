//! iOS 시뮬레이터: 기기 찾기·켜기·끄기·홈. 모두 `xcrun simctl`이다(Orca `simctl-simulator-devices.ts`와 같은 방식).

use serde_json::Value;

use super::process::{self, LONG, SHORT};
use super::types::{DeviceInfo, DeviceState};
use crate::error::{AppError, AppResult};

/// 홈 단추: SpringBoard를 앞으로 올린다(serve-sim과 같다. Xcode 26 이후 HID 홈 누르기는 버려진다).
const SPRINGBOARD: &str = "com.apple.springboard";

/// `simctl list -j devices` 출력에서 쓸 수 있는 iOS 기기를 모은다. 새 런타임이 앞, 같은 런타임 안은 이름순이다.
pub fn parse_devices(json: &str) -> AppResult<Vec<DeviceInfo>> {
    let root: Value = serde_json::from_str(if json.trim().is_empty() { "{}" } else { json })?;
    let Some(runtimes) = root.get("devices").and_then(Value::as_object) else {
        return Ok(Vec::new());
    };
    let mut groups: Vec<(Vec<u32>, Vec<DeviceInfo>)> = Vec::new();
    for (runtime, devices) in runtimes {
        let Some(version) = ios_version(runtime) else {
            continue;
        };
        let mut list: Vec<DeviceInfo> = devices
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d.get("isAvailable").and_then(Value::as_bool) == Some(true))
            .filter_map(|d| {
                let id = d.get("udid")?.as_str()?.to_string();
                let name = d
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_string();
                let state = match d.get("state").and_then(Value::as_str) {
                    Some("Booted") => DeviceState::Booted,
                    Some("Booting") => DeviceState::Booting,
                    _ => DeviceState::Shutdown,
                };
                Some(DeviceInfo {
                    id,
                    name,
                    state,
                    physical: false,
                })
            })
            .collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        groups.push((version, list));
    }
    groups.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(groups.into_iter().flat_map(|(_, list)| list).collect())
}

/// `com.apple.CoreSimulator.SimRuntime.iOS-27-3` → `[27, 3]`. iOS 런타임이 아니면 `None`(watchOS·tvOS 등을 거른다).
fn ios_version(runtime: &str) -> Option<Vec<u32>> {
    let tail = runtime.rsplit('.').next()?.strip_prefix("iOS-")?;
    tail.split('-').map(|n| n.parse().ok()).collect()
}

async fn xcrun() -> AppResult<std::path::PathBuf> {
    process::which("xcrun").await
}

/// `simctl`을 못 쓰는 오류(Xcode 없음)인가.
fn is_toolchain_missing(out: &process::Out) -> bool {
    let text = format!("{}{}", out.stderr, out.stdout).to_lowercase();
    text.contains("unable to find utility")
        || text.contains("not a developer tool")
        || text.contains("xcode-select")
}

/// 기기 목록. Xcode가 없으면 `tool-missing` 오류다.
pub async fn list() -> AppResult<Vec<DeviceInfo>> {
    let xcrun = xcrun().await?;
    let out = process::run(&xcrun, &["simctl", "list", "-j", "devices"], SHORT).await?;
    if !out.success() {
        if is_toolchain_missing(&out) {
            return Err(AppError::tool_missing("simctl"));
        }
        return out.ok("simctl list").map(|_| Vec::new());
    }
    parse_devices(&out.stdout)
}

/// 이미 그 상태라는 오류인가(켜져 있는데 켜기, 꺼져 있는데 끄기).
fn already_in_state(out: &process::Out) -> bool {
    let text = format!("{}{}", out.stderr, out.stdout).to_lowercase();
    text.contains("current state: booted") || text.contains("current state: shutdown")
}

/// 시뮬레이터를 켠다. 우리가 켰으면 `true`, 이미 켜져 있었으면(사용자가 켠 것) `false`다.
pub async fn boot(udid: &str) -> AppResult<bool> {
    let xcrun = xcrun().await?;
    boot_outcome(process::run(&xcrun, &["simctl", "boot", udid], LONG).await?)
}

fn boot_outcome(out: process::Out) -> AppResult<bool> {
    if already_in_state(&out) {
        return Ok(false);
    }
    out.ok("simctl boot").map(|_| true)
}

pub async fn shutdown(udid: &str) -> AppResult<()> {
    let xcrun = xcrun().await?;
    let out = process::run(&xcrun, &["simctl", "shutdown", udid], LONG).await?;
    if already_in_state(&out) {
        return Ok(());
    }
    out.ok("simctl shutdown").map(|_| ())
}

/// 다시 시작: 끄고 켠다.
pub async fn restart(udid: &str) -> AppResult<()> {
    shutdown(udid).await?;
    boot(udid).await.map(|_| ())
}

pub async fn home(udid: &str) -> AppResult<()> {
    let xcrun = xcrun().await?;
    process::run(&xcrun, &["simctl", "launch", udid, SPRINGBOARD], SHORT)
        .await?
        .ok("simctl launch")
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "devices": {
        "com.apple.CoreSimulator.SimRuntime.iOS-26-5": [
          {"udid":"A","name":"iPhone 17","state":"Shutdown","isAvailable":true},
          {"udid":"B","name":"iPhone 16","state":"Shutdown","isAvailable":false}
        ],
        "com.apple.CoreSimulator.SimRuntime.iOS-27-3": [
          {"udid":"C","name":"iPhone 18 Pro","state":"Booted","isAvailable":true},
          {"udid":"D","name":"iPad Pro","state":"Booting","isAvailable":true}
        ],
        "com.apple.CoreSimulator.SimRuntime.watchOS-12-0": [
          {"udid":"W","name":"Apple Watch","state":"Shutdown","isAvailable":true}
        ]
      }
    }"#;

    fn out(code: i32, stderr: &str) -> process::Out {
        process::Out {
            stdout: String::new(),
            stderr: stderr.to_string(),
            code,
        }
    }

    // 잡는 결함: 사용자가 이미 켜 둔 시뮬레이터를 앱이 켠 것으로 적어, 앱을 끝낼 때 사용자의 시뮬레이터를 끈다.
    #[test]
    fn only_a_simulator_this_call_booted_counts_as_ours() {
        assert!(boot_outcome(out(0, "")).unwrap());
        let already = out(149, "Unable to boot device in current state: Booted");
        assert!(!boot_outcome(already).unwrap());
        assert!(boot_outcome(out(1, "no such device")).is_err());
    }

    // 잡는 결함: 못 쓰는(isAvailable false) 기기나 watchOS 기기가 목록에 섞이거나, 오래된 런타임이 새 런타임 앞에 온다.
    #[test]
    fn lists_available_ios_devices_newest_runtime_first() {
        let devices = parse_devices(SAMPLE).unwrap();
        let ids: Vec<&str> = devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["D", "C", "A"]);
        assert_eq!(devices[1].state, DeviceState::Booted);
        assert_eq!(devices[0].state, DeviceState::Booting);
    }
}
