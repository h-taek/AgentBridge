//! 모바일 탭의 공용 형. 기기 하나는 `플랫폼 + id`다: iOS는 시뮬레이터 UDID, Android는 켜져 있으면 adb 시리얼, 꺼져 있으면 AVD 이름.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Ios,
    Android,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DeviceRef {
    pub platform: Platform,
    pub id: String,
    /// 사람이 보는 이름. Android는 시리얼이 바뀌어도 AVD 이름으로 같은 기기를 다시 찾는 데 쓴다.
    #[serde(default)]
    pub name: Option<String>,
    /// 실제 기기(adb 시리얼이 식별자)인지. 모르면(`None`) 시리얼로 먼저 찾고 AVD 이름으로 찾는다.
    #[serde(default)]
    pub physical: Option<bool>,
}

impl DeviceRef {
    /// 같은 기기를 가리키는 참조끼리 같은 글. 에뮬레이터는 AVD 이름, 그 밖은 id다.
    pub fn key(&self) -> String {
        let id = if self.physical == Some(true) {
            &self.id
        } else {
            self.name.as_deref().unwrap_or(&self.id)
        };
        format!("{:?}|{id}", self.platform)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceState {
    Booted,
    Booting,
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub state: DeviceState,
    /// 실제 기기(adb 시리얼이 식별자). 시뮬레이터·에뮬레이터는 거짓이다(UDID·AVD 이름이 식별자).
    pub physical: bool,
}

/// 한 플랫폼의 기기 목록. `available`이 거짓이면 `reason`이 '설치 필요' 안내의 종류다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlatformStatus {
    pub available: bool,
    pub reason: Option<String>,
    pub devices: Vec<DeviceInfo>,
}

impl PlatformStatus {
    pub fn ok(devices: Vec<DeviceInfo>) -> Self {
        Self {
            available: true,
            reason: None,
            devices,
        }
    }

    pub fn unavailable(reason: &str) -> Self {
        Self {
            available: false,
            reason: Some(reason.to_string()),
            devices: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeviceList {
    pub ios: PlatformStatus,
    pub android: PlatformStatus,
}

/// 안내 종류(`PlatformStatus::reason`).
#[cfg(not(target_os = "macos"))]
pub const REASON_NOT_MACOS: &str = "not-macos";
pub const REASON_XCODE_MISSING: &str = "xcode-missing";
pub const REASON_SDK_MISSING: &str = "sdk-missing";
