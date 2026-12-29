//! `mobile_*` 명령(spec/02 6.3절, 계획 D10): iOS 시뮬레이터 · Android 에뮬레이터 화면을 모바일 탭에 보낸다. `lib.rs`는 고치지 않고 이
//! 모듈의 `handler`·`init`·`on_exit`만 채운다.
//!
//! - iOS: serve-sim의 화면 받기를 Rust로 옮긴 것(`ios_capture`)이 IOSurface를 JPEG로 줄여 보낸다. 기기 찾기·켜기·끄기·홈은 `xcrun simctl`,
//!   전원은 SimulatorKit HID(`ios_power`)다.
//! - Android: `adb`로 기기를 찾고 scrcpy 서버(v2.4)를 올려 H.264를 받는다. 웹뷰가 `VideoDecoder`로 푼다. 서버 파일은 처음 쓸 때 받는다.
//! - SDK·런타임이 없으면 기기 목록이 '설치 필요' 사유(`PlatformStatus.reason`)를 돌려준다. 대신 설치하지 않는다.
//! - Ergane는 화면 탭·입력 명령을 두지 않는다(spec/02 6.3). 에이전트가 `xcrun simctl`·`adb`로 조작한다.
//!
//! 스트림은 탭 하나에 하나다. `mobile_stream_start`가 바이너리 채널을 받아 `stream.rs`의 메시지 규격으로 흘리고, `mobile_stream_stop`이나
//! 같은 탭의 새 시작, 앱 종료가 멈춘다.

mod adb;
#[cfg(target_os = "macos")]
mod ios_capture;
#[cfg(target_os = "macos")]
mod ios_power;
mod process;
mod registry;
mod scrcpy;
mod simctl;
mod stream;
mod types;

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tauri::{AppHandle, Manager, Runtime};
use tokio::sync::watch;

use crate::error::{AppError, AppResult, IO, NOT_FOUND, TOOL_MISSING, UNAVAILABLE};
use crate::service::{Args, Client, Event, Sink as EventSink, out, unknown};
use registry::{Streams, Tasks};
use stream::Sink;
use types::{
    DeviceList, DeviceRef, Platform, PlatformStatus, REASON_SDK_MISSING, REASON_XCODE_MISSING,
};

/// 목록을 못 읽은 사유(도구는 있는데 실패).
const REASON_ERROR: &str = "error";

/// 앱이 끝날 때 스트림 작업의 정리(포트 제거·서버 종료)를 기다리는 시간.
const EXIT_CLEANUP: Duration = Duration::from_secs(3);

/// 앱 종료 때 앱이 켠 기기를 끄는 데 쓰는 시간.
const EXIT_SHUTDOWN: Duration = Duration::from_secs(5);

/// 새 시작이 같은 탭·같은 기기의 앞 스트림 정리를 기다리는 최대 시간.
const PREVIOUS_CLEANUP: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Mobile {
    streams: Arc<Streams>,
    tasks: Arc<Tasks>,
    booting: adb::Booting,
    /// 이 앱이 켠 기기. 앱을 끝낼 때 이것만 끈다(사용자가 켠 기기는 둔다, Orca의 시뮬레이터 켠 주체 기록과 같다).
    owned: Owned,
    /// scrcpy 서버 파일을 둘 앱 저장소 폴더.
    data_root: std::sync::OnceLock<std::path::PathBuf>,
}

/// 시뮬레이터 하나의 켜기 상태.
enum Ios {
    /// 켜는 호출이 아직 안 끝났다. 끝나면 우리가 켰는지(`true`)가 실린다 — 이미 켜져 있던(사용자의) 시뮬레이터는 `false`다.
    Booting(watch::Sender<Option<bool>>),
    /// 우리가 켰다.
    Ours,
}

#[derive(Default)]
struct OwnedInner {
    /// 앱을 끝내는 중이다. 그 뒤로는 새 기동을 받지 않는다.
    closing: bool,
    ios: std::collections::BTreeMap<String, Ios>,
    /// 앱이 띄운 에뮬레이터 인스턴스(우리 자식 프로세스와 시리얼). AVD 이름이 아니라 이 인스턴스가 소유 단위다.
    avds: Vec<Arc<adb::Instance>>,
}

/// 앱을 끝낼 때 꺼야 할 것.
struct Closing {
    /// 우리가 켠 것(끝낼 때 끈다).
    ios: Vec<String>,
    /// 켜는 호출이 아직 안 끝난 것. 결과를 기다려 우리가 켰으면 끈다.
    ios_booting: Vec<(String, watch::Receiver<Option<bool>>)>,
    avds: Vec<Arc<adb::Instance>>,
}

/// 이 앱이 켠 시뮬레이터(UDID)와 에뮬레이터 인스턴스. 앱을 끝낼 때 이것만 끈다(사용자가 켠 기기는 둔다).
#[derive(Default)]
struct Owned(std::sync::Mutex<OwnedInner>);

impl Owned {
    fn closing_error() -> AppError {
        AppError::new(UNAVAILABLE, "앱이 끝나는 중이라 기기를 켜지 않는다")
    }

    /// 새 기동을 받을 수 있는가(앱을 끝내는 중이 아닌가).
    fn ensure_open(&self) -> AppResult<()> {
        if self.0.lock().unwrap().closing {
            return Err(Self::closing_error());
        }
        Ok(())
    }

    /// 시뮬레이터를 켜기 시작한다. 결과가 정해지기 전에는 '켜는 중'으로만 둔다.
    fn ios_begin(&self, udid: &str) -> AppResult<()> {
        let mut inner = self.0.lock().unwrap();
        if inner.closing {
            return Err(Self::closing_error());
        }
        let (tx, _) = watch::channel(None);
        inner.ios.insert(udid.to_string(), Ios::Booting(tx));
        Ok(())
    }

    /// 켜는 호출이 끝났다. 우리가 켰으면 우리 것으로, 아니면 기록을 지운다.
    fn ios_done(&self, udid: &str, ours: bool) {
        let mut inner = self.0.lock().unwrap();
        if let Some(Ios::Booting(tx)) = inner.ios.get(udid) {
            tx.send_replace(Some(ours));
        }
        if ours {
            inner.ios.insert(udid.to_string(), Ios::Ours);
        } else {
            inner.ios.remove(udid);
        }
    }

    /// 에뮬레이터를 띄운 직후 알린다. 앱을 끝내는 중이면 받지 않는다(`false` — 부른 쪽이 방금 띄운 것을 끈다).
    fn avd_register(&self, instance: Arc<adb::Instance>) -> bool {
        let mut inner = self.0.lock().unwrap();
        if inner.closing {
            return false;
        }
        inner.avds.retain(|i| !Arc::ptr_eq(i, &instance));
        inner.avds.push(instance);
        true
    }

    /// 앱을 끝내기 시작한다: 새 기동을 막고 끌 것을 가져간다.
    fn close(&self) -> Closing {
        let mut inner = self.0.lock().unwrap();
        inner.closing = true;
        let mut ios = Vec::new();
        let mut ios_booting = Vec::new();
        inner.ios.retain(|udid, state| match state {
            Ios::Ours => {
                ios.push(udid.clone());
                false
            }
            Ios::Booting(tx) => {
                ios_booting.push((udid.clone(), tx.subscribe()));
                true
            }
        });
        Closing {
            ios,
            ios_booting,
            avds: std::mem::take(&mut inner.avds),
        }
    }
}

/// 시뮬레이터를 켠다. 켜는 호출이 끝나기 전에 앱이 켜는 중이라고 적는다(그사이 앱을 끝내면 결과를 기다려 우리가 켰으면 끈다). 이미 켜져 있었거나
/// (사용자의 것) 실패했으면 우리 것이 아니다.
async fn boot_simulator(
    owned: &Owned,
    udid: &str,
    boot: impl std::future::Future<Output = AppResult<bool>>,
) -> AppResult<()> {
    owned.ios_begin(udid)?;
    match boot.await {
        Ok(ours) => {
            owned.ios_done(udid, ours);
            Ok(())
        }
        Err(e) => {
            owned.ios_done(udid, false);
            Err(e)
        }
    }
}

/// 앱이 켠 기기를 끈다. 시한 안에 못 끝난 것은 그대로 둔다. 끝내기 시작하면 새 기동은 거절되고, 켜는 중인 시뮬레이터는 결과를 기다린다.
async fn shut_down_owned(mobile: &Mobile) {
    let closing = mobile.owned.close();
    shut_down(closing, |udid: String| async move {
        ios_only(simctl::shutdown(&udid)).await
    })
    .await;
}

async fn shut_down<F, Fut>(closing: Closing, shutdown_ios: F)
where
    F: Fn(String) -> Fut,
    Fut: std::future::Future<Output = AppResult<()>>,
{
    let Closing {
        ios,
        ios_booting,
        avds,
    } = closing;
    if ios.is_empty() && ios_booting.is_empty() && avds.is_empty() {
        return;
    }
    let work = async {
        let simulators = async {
            for udid in &ios {
                if let Err(e) = shutdown_ios(udid.clone()).await {
                    tracing::warn!("시뮬레이터 {udid}를 끄지 못했다: {e}");
                }
            }
            for (udid, mut result) in ios_booting {
                // 켜는 호출이 끝나길 기다린다. 우리가 켠 경우에만 끈다(이미 켜져 있던 것은 사용자의 것이다).
                if result
                    .wait_for(Option::is_some)
                    .await
                    .is_ok_and(|r| *r == Some(true))
                    && let Err(e) = shutdown_ios(udid.clone()).await
                {
                    tracing::warn!("시뮬레이터 {udid}를 끄지 못했다: {e}");
                }
            }
        };
        let emulators = async {
            if avds.is_empty() {
                return;
            }
            if let Some(sdk) = adb::find_sdk().await {
                adb::kill_emulators(&sdk, &avds).await;
            } else {
                for instance in &avds {
                    instance.terminate().await;
                }
            }
        };
        tokio::join!(simulators, emulators);
    };
    if tokio::time::timeout(EXIT_SHUTDOWN, work).await.is_err() {
        tracing::warn!("앱이 켠 기기를 시한 안에 끄지 못했다");
    }
}

impl Mobile {
    pub fn for_app<R: Runtime>(app: &AppHandle<R>) -> AppResult<Mobile> {
        let data_dir = app
            .path()
            .data_dir()
            .map_err(|e| AppError::external(IO, e.to_string()))?;
        let mobile = Mobile::default();
        let _ = mobile
            .data_root
            .set(crate::app_store::default_root(&data_dir));
        Ok(mobile)
    }
}

/// 명령 하나를 돌린다(`service::run`이 부른다).
pub async fn run(
    streaming: &Streaming,
    command: &str,
    a: Args,
    sink: impl Fn() -> AppResult<EventSink>,
) -> AppResult<Value> {
    match command {
        "mobile_devices" => out(mobile_devices(&streaming.mobile).await),
        "mobile_boot" => out(mobile_boot(&streaming.mobile, a.get("device")?).await),
        "mobile_restart" => out(mobile_restart(a.get("device")?).await),
        "mobile_home" => out(mobile_home(a.get("device")?).await),
        "mobile_power" => out(mobile_power(a.get("device")?).await),
        "mobile_stream_start" => out(streaming.start(a.get("tabId")?, a.get("device")?, sink()?)),
        "mobile_stream_stop" => out(streaming.stop(a.get("tabId")?, a.get("id")?)),
        _ => Err(unknown(command)),
    }
}

/// 메인 웹뷰에 새 문서가 들어서기 시작했다(`lib.rs`의 페이지 로드 훅). 앞 문서가 시작한 스트림은 그 문서와 함께 쓸모가 없어졌으니 멈춘다.
/// 앞 문서가 그 뒤 늦게 보내는 시작 요청은 `mobile_stream_start`가 문서 세대로 거절한다.
pub fn on_page_load<R: Runtime>(
    webview: &tauri::Webview<R>,
    payload: &tauri::webview::PageLoadPayload<'_>,
) {
    if webview.label() == "main"
        && payload.event() == tauri::webview::PageLoadEvent::Started
        && let Some(client) = webview.try_state::<Client>()
    {
        client.mobile.stop_all();
    }
}

/// 앱이 끝날 때 한 번 부른다. 도는 스트림을 모두 멈추고, 각 작업이 adb 포트 연결을 지우고 서버를 죽이는 것을 잠깐 기다린다.
pub fn on_exit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(client) = app.try_state::<Client>() {
        let mobile = client.mobile.mobile.clone();
        mobile.streams.stop_all();
        if !tauri::async_runtime::block_on(mobile.tasks.wait_idle(EXIT_CLEANUP)) {
            tracing::warn!("모바일 스트림 정리가 제때 끝나지 않았다");
        }
        // 스트림이 쥔 포트 연결을 치운 뒤, 앱이 켠 기기를 끈다.
        tauri::async_runtime::block_on(shut_down_owned(&mobile));
    }
}

/// 스트림 메시지의 갈래. 밀렸을 때 무엇을 버려도 되는지 정하는 데 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    /// 상태 · 메타 · 설정. 버리지 않는다.
    Control,
    /// 앞 화면 없이 그려지는 화면(JPEG · 키 프레임).
    Whole,
    /// 앞 화면이 있어야 그려지는 화면.
    Delta,
}

pub fn frame_kind(message: &[u8]) -> Frame {
    match message.first() {
        Some(&stream::TAG_JPEG | &stream::TAG_KEY) => Frame::Whole,
        Some(&stream::TAG_DELTA) => Frame::Delta,
        _ => Frame::Control,
    }
}

struct StreamSink(EventSink);

impl Sink for StreamSink {
    fn send(&self, bytes: Vec<u8>) -> bool {
        (self.0)(Event::Bytes(bytes.into()))
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 기기 목록과 단추

#[cfg(target_os = "macos")]
async fn ios_status() -> PlatformStatus {
    match simctl::list().await {
        Ok(devices) => PlatformStatus::ok(devices),
        Err(e) if e.kind == TOOL_MISSING => PlatformStatus::unavailable(REASON_XCODE_MISSING),
        Err(e) => {
            tracing::warn!("시뮬레이터 목록을 읽지 못했다: {e}");
            PlatformStatus::unavailable(REASON_ERROR)
        }
    }
}

#[cfg(not(target_os = "macos"))]
async fn ios_status() -> PlatformStatus {
    PlatformStatus::unavailable(types::REASON_NOT_MACOS)
}

async fn android_status(mobile: &Mobile) -> PlatformStatus {
    let Some(sdk) = adb::find_sdk().await else {
        return PlatformStatus::unavailable(REASON_SDK_MISSING);
    };
    match adb::list(&sdk, &mobile.booting).await {
        Ok(devices) => PlatformStatus::ok(devices),
        Err(e) => {
            tracing::warn!("Android 기기 목록을 읽지 못했다: {e}");
            PlatformStatus::unavailable(REASON_ERROR)
        }
    }
}

/// iOS · Android 기기 목록. 플랫폼마다 '쓸 수 있는지'와 못 쓸 때의 사유를 함께 준다.
async fn mobile_devices(state: &Mobile) -> AppResult<DeviceList> {
    let (ios, android) = tokio::join!(ios_status(), android_status(state));
    Ok(DeviceList { ios, android })
}

async fn require_sdk() -> AppResult<adb::Sdk> {
    adb::find_sdk()
        .await
        .ok_or_else(|| AppError::tool_missing("adb"))
}

async fn running_serial(sdk: &adb::Sdk, device: &DeviceRef) -> AppResult<String> {
    adb::resolve_serial(sdk, &device.id, device.name.as_deref(), device.physical)
        .await?
        .ok_or_else(|| {
            AppError::new(UNAVAILABLE, "기기가 켜져 있지 않다").with_text("mobile.off", [])
        })
}

/// 꺼진 기기를 켠다. 켜는 데 시간이 걸리므로 켜기를 시작시킨 데서 돌아오고, 켜졌는지는 기기 목록의 상태로 본다.
async fn mobile_boot(state: &Mobile, device: DeviceRef) -> AppResult<()> {
    match device.platform {
        Platform::Ios => {
            // 우리가 켠 것만 앱 종료 때 끈다. 이미 켜져 있던 시뮬레이터는 사용자의 것이다.
            ios_only(boot_simulator(
                &state.owned,
                &device.id,
                simctl::boot(&device.id),
            ))
            .await
        }
        Platform::Android => {
            let sdk = require_sdk().await?;
            if adb::resolve_serial(&sdk, &device.id, device.name.as_deref(), device.physical)
                .await?
                .is_some()
            {
                return Ok(());
            }
            // 끝나는 중이면 거절한다. 띄운 직후 인스턴스를 알려, 부팅이 adb에 붙기 전에 앱을 끝내도 그 프로세스를 끌 수 있다.
            state.owned.ensure_open()?;
            adb::boot_avd(&sdk, &device.id, &state.booting, &|instance| {
                state.owned.avd_register(instance)
            })
            .await
        }
    }
}

async fn mobile_restart(device: DeviceRef) -> AppResult<()> {
    match device.platform {
        Platform::Ios => ios_only(simctl::restart(&device.id)).await,
        Platform::Android => {
            let sdk = require_sdk().await?;
            adb::reboot(&sdk, &running_serial(&sdk, &device).await?).await
        }
    }
}

async fn mobile_home(device: DeviceRef) -> AppResult<()> {
    match device.platform {
        Platform::Ios => ios_only(simctl::home(&device.id)).await,
        Platform::Android => {
            let sdk = require_sdk().await?;
            adb::keyevent(&sdk, &running_serial(&sdk, &device).await?, adb::KEY_HOME).await
        }
    }
}

async fn mobile_power(device: DeviceRef) -> AppResult<()> {
    match device.platform {
        Platform::Ios => power_ios(device.id).await,
        Platform::Android => {
            let sdk = require_sdk().await?;
            adb::keyevent(&sdk, &running_serial(&sdk, &device).await?, adb::KEY_POWER).await
        }
    }
}

#[cfg(target_os = "macos")]
async fn power_ios(udid: String) -> AppResult<()> {
    tokio::task::spawn_blocking(move || ios_power::press_power(&udid))
        .await
        .map_err(|e| AppError::external(IO, e.to_string()))?
        .map_err(|e| AppError::external(IO, e))
}

#[cfg(not(target_os = "macos"))]
async fn power_ios(_udid: String) -> AppResult<()> {
    Err(
        AppError::new(UNAVAILABLE, "iOS 시뮬레이터는 macOS에서만 쓴다")
            .with_text("mobile.mac-only", []),
    )
}

/// iOS 명령은 macOS에서만 한다.
async fn ios_only(work: impl std::future::Future<Output = AppResult<()>>) -> AppResult<()> {
    if cfg!(target_os = "macos") {
        work.await
    } else {
        Err(
            AppError::new(UNAVAILABLE, "iOS 시뮬레이터는 macOS에서만 쓴다")
                .with_text("mobile.mac-only", []),
        )
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 스트림

/// 붙은 쪽 하나의 스트림. 탭 이름 앞에 붙은 쪽의 이름을 붙여, 기기 · 정리 상태는 함께 보면서 서로의 탭은 건드리지 않는다.
#[derive(Clone)]
pub struct Streaming {
    mobile: Arc<Mobile>,
    prefix: String,
}

impl Streaming {
    pub fn new(mobile: Arc<Mobile>, client: &str) -> Streaming {
        Streaming {
            mobile,
            prefix: format!("{client}\0"),
        }
    }

    /// 붙은 쪽들이 함께 쓰는 기기 상태.
    pub fn shared(&self) -> Arc<Mobile> {
        self.mobile.clone()
    }

    pub fn stop_all(&self) {
        self.mobile.streams.stop_prefix(&self.prefix);
    }

    /// `id`는 `start`가 돌려준 번호다.
    pub fn stop(&self, tab_id: String, id: u64) -> AppResult<()> {
        self.mobile
            .streams
            .stop(&format!("{}{tab_id}", self.prefix), id);
        Ok(())
    }

    /// 스트림을 시작한다. 바로 스트림 번호를 돌려주고, 진행과 실패는 `sink`의 상태 메시지로 간다. 같은 탭의 앞 스트림은 먼저 멈추고
    /// 그 정리가 끝난 뒤에 시작한다(`registry`).
    pub fn start(&self, tab_id: String, device: DeviceRef, sink: EventSink) -> AppResult<u64> {
        let state = &self.mobile;
        let tab_id = format!("{}{tab_id}", self.prefix);
        let registry::Admission {
            id,
            mut stop,
            done,
            wait_for,
        } = state.streams.admit(&tab_id, &device.key());
        let data_root = state.data_root.get().cloned().unwrap_or_default();
        let sink: Arc<dyn Sink> = Arc::new(StreamSink(sink));
        let streams = state.streams.clone();
        let guard = state.tasks.enter();
        tauri::async_runtime::spawn(async move {
            let (_guard, _done) = (guard, done);
            // 같은 탭·같은 기기의 앞 스트림이 서버·포트 연결을 다 치운 뒤에 시작한다(시한을 두고, 멈추라고 하면 그만둔다).
            let result = start_when_ready(wait_for, &mut stop, |stop| {
                sink.send(stream::status("connecting", None));
                connect(&device, &data_root, sink.clone(), stop)
            })
            .await;
            let stopped = *stop.borrow();
            match result {
                Ok(()) if !stopped => {
                    sink.send(stream::status("ended", None));
                }
                // 멈추라고 해서 그만둔 것은 실패도 끝남도 아니라 알리지 않는다.
                Ok(()) => {}
                Err(e) if stopped || e.kind == stream::CANCELLED => {}
                Err(e) => {
                    sink.send(stream::status("error", Some(&e)));
                }
            }
            streams.forget(&tab_id, id);
        });
        Ok(id)
    }
}

/// 앞 스트림의 정리를 기다린 뒤 `connect`를 부른다. 기다리는 중에(또는 이미) 멈춤이 와 있으면 `connect`를 부르지 않고 취소로 끝낸다.
async fn start_when_ready<'a, F, Fut>(
    previous: Vec<watch::Receiver<bool>>,
    stop: &'a mut watch::Receiver<bool>,
    connect: F,
) -> AppResult<()>
where
    F: FnOnce(&'a mut watch::Receiver<bool>) -> Fut,
    Fut: std::future::Future<Output = AppResult<()>>,
{
    wait_for_previous(previous, stop).await;
    if *stop.borrow() {
        return Err(AppError::new(stream::CANCELLED, "중지됨"));
    }
    connect(stop).await
}

/// 앞 스트림의 정리가 끝나길 기다린다. `PREVIOUS_CLEANUP`까지만 기다리고, 그 사이 이 스트림이 멈추면 바로 돌아온다.
async fn wait_for_previous(previous: Vec<watch::Receiver<bool>>, stop: &mut watch::Receiver<bool>) {
    let all_done = async {
        for mut finished in previous {
            let _ = finished.wait_for(|done| *done).await;
        }
    };
    tokio::select! {
        _ = tokio::time::timeout(PREVIOUS_CLEANUP, all_done) => {}
        _ = stop.wait_for(|stopped| *stopped) => {}
    }
}

async fn connect(
    device: &DeviceRef,
    data_root: &std::path::Path,
    sink: Arc<dyn Sink>,
    stop: &mut watch::Receiver<bool>,
) -> AppResult<()> {
    match device.platform {
        Platform::Ios => stream::run_ios(&device.id, sink, stop).await,
        Platform::Android => {
            let sdk = require_sdk().await?;
            let Some(serial) =
                adb::resolve_serial(&sdk, &device.id, device.name.as_deref(), device.physical)
                    .await?
            else {
                return Err(
                    AppError::new(NOT_FOUND, "기기가 켜져 있지 않다").with_text("mobile.off", [])
                );
            };
            stream::start_android(
                &sdk.adb,
                &serial,
                scrcpy::SERVER_SHA256,
                scrcpy::ensure_jar(data_root.to_path_buf()),
                sink.as_ref(),
                stop,
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 시뮬레이터 소유가 켜는 호출이 끝난 뒤에야 생기거나(그사이 앱을 끝내면 놓친다), 이미 켜져 있던(사용자의) 시뮬레이터를
    // 결과가 정해지기 전에 우리 것으로 보고 끈다. 끝내는 중에는 새 기동을 받지 않는다.
    #[tokio::test]
    async fn a_simulator_is_ours_only_once_the_boot_call_says_so_and_closing_stops_new_boots() {
        let owned = Owned::default();
        let seen = boot_simulator(&owned, "U1", async {
            // 켜는 중에는 '우리 것'이 아니라 '켜는 중'이다.
            let closing = owned.close();
            assert!(closing.ios.is_empty());
            assert_eq!(closing.ios_booting.len(), 1);
            Ok(true)
        })
        .await;
        assert!(seen.is_ok());
        // 끝내기가 시작된 뒤에는 새 기동이 거절된다.
        let refused = boot_simulator(&owned, "U2", async { Ok(true) })
            .await
            .unwrap_err();
        assert_eq!(refused.kind, UNAVAILABLE);
        assert!(owned.ensure_open().is_err());
        assert!(!owned.avd_register(adb_instance_for_test().await));
    }

    async fn adb_instance_for_test() -> Arc<adb::Instance> {
        adb::test_instance("Pixel_8")
    }

    // 잡는 결함: 앱을 끝낼 때 켜는 중인 시뮬레이터의 결과를 기다리지 않아 이미 켜져 있던 시뮬레이터를 끄거나 우리가 켠 것을 놓친다.
    #[tokio::test]
    async fn closing_waits_for_simulators_still_booting_and_shuts_down_only_ours() {
        let owned = Arc::new(Owned::default());
        for udid in ["A", "B", "C"] {
            owned.ios_begin(udid).unwrap();
        }
        owned.ios_done("C", true); // 이미 우리가 켠 것
        let closing = owned.close();
        let finish = owned.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            finish.ios_done("A", true); // 우리가 켰다
            finish.ios_done("B", false); // 이미 켜져 있었다(사용자의 것)
        });
        let shut = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log = shut.clone();
        shut_down(closing, move |udid| {
            let log = log.clone();
            async move {
                log.lock().unwrap().push(udid);
                Ok(())
            }
        })
        .await;
        let mut got = shut.lock().unwrap().clone();
        got.sort();
        assert_eq!(got, ["A", "C"]);
    }

    // 잡는 결함: 새 시작이 앞 스트림의 정리(서버 종료·포트 제거)가 끝나기 전에 시작해 서로 겹친다. 기다리는 중 자기가 멈추면 바로 그만둔다.
    #[tokio::test]
    async fn a_new_start_waits_for_the_previous_cleanup_but_not_past_its_own_stop() {
        let streams = Streams::default();
        let old = streams.admit("tab", "ios|U1");
        streams.stop("tab", old.id);
        let mut new = streams.admit("tab", "ios|U1");
        let waiter = tokio::spawn(async move {
            wait_for_previous(std::mem::take(&mut new.wait_for), &mut new.stop).await;
            new
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!waiter.is_finished(), "정리가 끝나기 전에 시작했다");
        drop(old.done);
        let new = tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .unwrap()
            .unwrap();

        // 정리가 끝나지 않아도 자기가 멈추면 기다림을 그만둔다.
        let older = streams.admit("tab2", "ios|U2");
        streams.stop("tab2", older.id);
        let mut stuck = streams.admit("tab2", "ios|U2");
        let id = stuck.id;
        let waiter = tokio::spawn(async move {
            wait_for_previous(std::mem::take(&mut stuck.wait_for), &mut stuck.stop).await;
        });
        streams.stop("tab2", id);
        tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .unwrap()
            .unwrap();
        drop((new, older.done));
    }

    // 잡는 결함: 앞 스트림 정리를 기다리는 중에 멈춤이 와도 연결을 그대로 시작해, 이미 읽은 멈춤 신호를 다시 기다리는 연결 단계(iOS 캡처 등)가
    // 취소되지 않고 남는다.
    #[tokio::test]
    async fn a_stop_that_arrives_while_waiting_means_connect_is_never_called() {
        let streams = Streams::default();
        let old = streams.admit("tab", "ios|U1");
        streams.stop("tab", old.id);
        let mut new = streams.admit("tab", "ios|U1");
        let (id, wait_for) = (new.id, std::mem::take(&mut new.wait_for));
        let called = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = called.clone();
        let task = tokio::spawn(async move {
            let mut stop = new.stop;
            start_when_ready(wait_for, &mut stop, |_| async move {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            })
            .await
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        streams.stop("tab", id);
        let result = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.unwrap_err().kind, stream::CANCELLED);
        assert!(
            !called.load(std::sync::atomic::Ordering::SeqCst),
            "멈춘 스트림이 연결을 시작했다"
        );
        drop(old.done);
    }
}
