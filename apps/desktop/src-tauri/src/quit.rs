//! 앱 종료 확인 훅(spec/02 2.2절 '창 닫기 확인'). 뒤 배치는 `lib.rs`를 고치지 않고 이 계약만 쓴다.
//!
//! 프런트는 로드된 뒤 `quit_generation()`으로 자기 문서의 세대를 받아 `quit_set_guard(true, generation)`를 부른다.
//! 그 뒤로 앱 메뉴의 Quit(⌘Q), Dock의 종료, 메인 창의 닫기는 멈춰 세우고 메인 웹뷰에 이벤트
//! `quit:requested { id, reason }`(`reason`은 `"quit"` 또는 `"window-close"`)을 보낸다.
//!
//! - 프런트는 이벤트를 받자마자 `quit_ack(id) -> bool`을 부른다. 마감은 그 대기를 처음 보낸 때부터 2초([`ACK_LIMIT`])의
//!   절대 시각이다. 마감 안에 ack가 없으면(웹뷰가 죽었거나 멈춤) 대기를 지우고 가드를 꺼서 다음 요청은 그대로 끝난다.
//!   마감이 지난 ack는 `false`다 — 대기는 이미 없으니 프런트는 확인 창을 띄우지 않고 가드만 다시 건다.
//!   ack된 뒤에는 시한이 없다(확인 창은 얼마든 열려 있어도 된다).
//! - 끝내기로 하면 `quit_continue(id)`(메인 창을 없애 앱을 끝낸다), 취소하면 `quit_cancel(id)`(대기만 지우고 가드는 그대로)를
//!   부른다. id가 지금 대기 중인 요청의 것이 아니면 둘 다 무시한다.
//! - 확인 창이 떠 있는 동안 종료가 다시 요청되면 새 대기를 만들지 않고 같은 id로 이벤트를 다시 보낸다. ack 없이 마감이 지난
//!   대기에 다시 요청이 오면 그 대기를 버리고 막지 않는다.
//! - 메인 웹뷰에 새 문서가 들어서면(페이지 로드 `Started`, macOS에서는 커밋 시점) 세대가 오르고 가드와 대기가 지워진다.
//!   낡은 문서의 `quit_set_guard`(세대가 다름, `false`)와 낡은 id의 응답은 무시한다. 프런트는 문서 `load` 뒤 세대를 다시 읽어
//!   달라졌으면 가드를 다시 건다(커밋 처리보다 앞서 받은 세대일 수 있다).
//! - 가드가 꺼져 있거나, 이벤트를 받을 메인 웹뷰가 없거나 보내지 못하면 막지 않고 끝낸다.
//!
//! 시스템 종료 요청(재시동·로그아웃·Dock 종료)은 취소로 답하지 않고 '나중에 답함'으로 답해 두었다가, 끝내기·취소·ack 시한 초과·
//! 문서 재로드로 대기가 끝날 때 AppKit에 한 번 답한다(끝내기만 '끝낸다').
//!
//! 종료 요청이 들어오는 길은 넷이다. 메인 창 닫기(`CloseRequested`), 마지막 창이 사라진 뒤의 `ExitRequested`,
//! 앱 메뉴의 Quit, AppKit `terminate:`(Dock의 종료·Apple Event quit). 메뉴의 Quit는 `terminate:`로 직행하므로 기본 메뉴의
//! Quit를 같은 확인 흐름으로 가는 항목(`app_menu`)으로 바꿔 둔다. `terminate:`는 tao의 앱 대리자에 없는
//! `applicationShouldTerminate:`를 더해(`install_should_terminate`) 받는다. 코드로 낸 종료(`AppHandle::exit`)는 막지 않는다.
//! 가드·세대·대기는 한 `Mutex` 안의 한 구조체라 재로드·취소·설정이 겹쳐도 서로 어긋나지 않는다.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::menu::{Menu, MenuEvent, MenuItem, MenuItemKind};
use tauri::webview::{PageLoadEvent, PageLoadPayload};
use tauri::{
    AppHandle, Emitter, ExitRequestApi, Manager, Runtime, State, Webview, Window, WindowEvent,
    ipc::Invoke,
};

use crate::error::AppResult;

pub const REQUESTED_EVENT: &str = "quit:requested";
/// 이벤트를 보낸 뒤 프런트의 `quit_ack`를 기다리는 시간.
pub const ACK_LIMIT: Duration = Duration::from_secs(2);
const MAIN: &str = "main";
const QUIT_MENU_ID: &str = "quit-request";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    Quit,
    WindowClose,
}

#[derive(Clone, Copy, Serialize)]
struct Requested {
    id: u64,
    reason: Source,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pending {
    id: u64,
    acked: bool,
    /// 처음 보낸 때 + ack 시한. ack·재요청·타이머가 모두 이 시각으로 판정한다.
    deadline: Instant,
}

#[derive(Default)]
struct Inner {
    guard: bool,
    /// 메인 웹뷰 문서의 세대. 로드가 시작될 때마다 오른다.
    generation: u64,
    pending: Option<Pending>,
    /// `quit_continue`로 끝내기로 한 뒤에는 더 막지 않는다.
    confirmed: bool,
    next_id: u64,
    /// 이 종료는 재시작이다(`request_restart`). 대기가 앱을 끄지 않고 끝나면(취소·ack 시한 초과·늦은 ack·문서 재로드) 내린다.
    restart: bool,
    /// 지금 대기가 시스템 종료 요청(재시동·로그아웃·Dock 종료, AppKit `applicationShouldTerminate:`)에 '나중에 답함'으로
    /// 답해 둔 것이라 AppKit에 답을 한 번 보내야 한다. 대기와 같이 생기고 같이 지워진다.
    system_reply_owed: bool,
}

/// AppKit에 종료 요청의 답(`true`면 끝낸다)을 보낸다. macOS에서만 걸린다.
type Reply = Box<dyn Fn(bool) + Send + Sync>;

#[derive(Default)]
pub struct Quit {
    state: Mutex<Inner>,
    reply: OnceLock<Reply>,
}

/// 요청을 받았을 때의 판정.
#[derive(Debug, PartialEq, Eq)]
enum Decision {
    /// 막지 않고 그대로 끝낸다.
    Proceed,
    /// 막고 이 id로 이벤트를 (다시) 보낸다. `fresh`는 새로 만든 대기라는 뜻이다.
    Hold { id: u64, fresh: bool },
}

impl Quit {
    /// `programmatic`은 코드로 낸 종료(`AppHandle::exit`)다. 새 대기의 마감은 `now + ack_limit`이다.
    fn request(&self, programmatic: bool, now: Instant, ack_limit: Duration) -> Decision {
        let (decision, owed) = self.request_locked(programmatic, now, ack_limit);
        self.answer(owed, false);
        decision
    }

    fn request_locked(
        &self,
        programmatic: bool,
        now: Instant,
        ack_limit: Duration,
    ) -> (Decision, bool) {
        let mut s = self.state.lock().unwrap();
        if !s.guard || s.confirmed || programmatic {
            return (Decision::Proceed, false);
        }
        if let Some(pending) = s.pending {
            if !pending.acked && now >= pending.deadline {
                // 마감이 지났는데 타이머가 아직 못 돌았다. 아무도 답하지 않는 대기에 다시 걸지 않는다.
                s.pending = None;
                s.guard = false;
                return (Decision::Proceed, std::mem::take(&mut s.system_reply_owed));
            }
            return (
                Decision::Hold {
                    id: pending.id,
                    fresh: false,
                },
                false,
            );
        }
        s.next_id += 1;
        let id = s.next_id;
        s.pending = Some(Pending {
            id,
            acked: false,
            deadline: now + ack_limit,
        });
        (Decision::Hold { id, fresh: true }, false)
    }

    /// 이 대기가 시스템 종료 요청의 것이라고 적는다. 대기가 이미 사라졌으면 `false`다(답할 길이 없으니 막지 않는다).
    fn mark_system(&self, id: u64) -> bool {
        let mut s = self.state.lock().unwrap();
        if s.pending.is_some_and(|p| p.id == id) {
            s.system_reply_owed = true;
            return true;
        }
        false
    }

    /// 시스템 종료 요청에 답할 빚이 있으면 `allow`로 답한다. 락을 놓은 뒤 부른다.
    fn answer(&self, owed: bool, allow: bool) {
        if owed && let Some(reply) = self.reply.get() {
            reply(allow);
        }
    }

    /// 이벤트를 보내지 못해 이 요청은 막지 않는다.
    fn abandon(&self, id: u64) {
        let mut s = self.state.lock().unwrap();
        if s.pending.is_some_and(|p| p.id == id) {
            s.pending = None;
            s.system_reply_owed = false;
        }
    }

    /// 타이머가 부른다. 그 id의 대기가 ack 없이 마감을 넘겼으면 대기를 지우고 가드를 끈다.
    fn expire(&self, id: u64, now: Instant) -> bool {
        let mut s = self.state.lock().unwrap();
        if s.pending
            .is_some_and(|p| p.id == id && !p.acked && now >= p.deadline)
        {
            s.pending = None;
            s.guard = false;
            s.restart = false;
            let owed = std::mem::take(&mut s.system_reply_owed);
            drop(s);
            self.answer(owed, false);
            return true;
        }
        false
    }

    /// 마감 안의 ack만 받는다(`true`). 마감이 지났으면 대기를 지우고 가드를 끈다(`false`).
    fn ack(&self, id: u64, now: Instant) -> bool {
        let mut s = self.state.lock().unwrap();
        let Some(pending) = s.pending.filter(|p| p.id == id) else {
            return false;
        };
        if !pending.acked && now >= pending.deadline {
            s.pending = None;
            s.guard = false;
            s.restart = false;
            let owed = std::mem::take(&mut s.system_reply_owed);
            drop(s);
            self.answer(owed, false);
            return false;
        }
        s.pending = Some(Pending {
            acked: true,
            ..pending
        });
        true
    }

    /// 취소. 지금 대기 중인 요청의 id일 때만 듣고, 가드는 그대로 둔다.
    fn cancel(&self, id: u64) -> bool {
        let mut s = self.state.lock().unwrap();
        if s.pending.is_some_and(|p| p.id == id) {
            s.pending = None;
            s.restart = false;
            let owed = std::mem::take(&mut s.system_reply_owed);
            drop(s);
            self.answer(owed, false);
            return true;
        }
        false
    }

    /// 끝내기. 지금 대기 중인 요청의 id일 때만 듣는다. 듣고 나면 대기가 시스템 종료 요청의 것이었는지(`Some(true)`)를 돌려주고,
    /// 호출한 쪽이 그 요청에는 AppKit에 답을(`Quit::answer`), 아니면 창을 없애 앱을 끝낸다.
    fn confirm(&self, id: u64) -> Option<bool> {
        let mut s = self.state.lock().unwrap();
        if s.pending.is_some_and(|p| p.id == id) {
            s.pending = None;
            s.confirmed = true;
            return Some(std::mem::take(&mut s.system_reply_owed));
        }
        None
    }

    /// 낡은 문서(세대가 다름)의 호출은 무시한다.
    fn set_guard(&self, enabled: bool, generation: u64) -> bool {
        let mut s = self.state.lock().unwrap();
        if s.generation != generation {
            return false;
        }
        s.guard = enabled;
        true
    }

    fn generation(&self) -> u64 {
        self.state.lock().unwrap().generation
    }

    /// 이 세대가 지금 메인 문서의 것인가. 다시 로드되기 전 문서(낡은 문서)의 늦은 요청을 거르는 데 쓴다.
    pub fn is_current(&self, generation: u64) -> bool {
        self.generation() == generation
    }

    /// 메인 웹뷰가 (다시) 로드되기 시작했다. 앞 문서가 켠 가드와 걸어 둔 대기는 더 이상 믿을 수 없다.
    fn page_loading(&self) {
        let mut s = self.state.lock().unwrap();
        s.generation += 1;
        s.guard = false;
        s.pending = None;
        s.restart = false;
        let owed = std::mem::take(&mut s.system_reply_owed);
        drop(s);
        self.answer(owed, false);
    }
}

/// 요청을 보낸 문서가 지금 메인 문서인가. 다시 로드되기 전 문서가 늦게 보낸 요청(웹뷰·스트림 시작 등)은 거절한다.
pub fn ensure_current_document<R: Runtime>(app: &AppHandle<R>, generation: u64) -> AppResult<()> {
    match app.try_state::<Quit>() {
        // 화면이 '세대가 낡았다'는 거절만 알아보고 다시 읽어 되풀이하도록 표시를 단다.
        Some(quit) if !quit.is_current(generation) => Err(crate::error::AppError::new(
            crate::error::CONFLICT,
            "앞 문서의 요청이다",
        )
        .with_data(serde_json::json!({ "staleDocument": true }))),
        _ => Ok(()),
    }
}

#[tauri::command]
async fn quit_generation(quit: State<'_, Quit>) -> AppResult<u64> {
    Ok(quit.generation())
}

#[tauri::command]
async fn quit_set_guard(quit: State<'_, Quit>, enabled: bool, generation: u64) -> AppResult<bool> {
    Ok(quit.set_guard(enabled, generation))
}

#[tauri::command]
async fn quit_ack(quit: State<'_, Quit>, id: u64) -> AppResult<bool> {
    Ok(quit.ack(id, Instant::now()))
}

#[tauri::command]
async fn quit_cancel(quit: State<'_, Quit>, id: u64) -> AppResult<()> {
    quit.cancel(id);
    Ok(())
}

#[tauri::command]
async fn quit_continue<R: Runtime>(
    app: AppHandle<R>,
    quit: State<'_, Quit>,
    id: u64,
) -> AppResult<()> {
    continue_quit(&app, &quit, id);
    Ok(())
}

/// 끝내기로 한 요청이면 메인 창을 없앤다(시스템 종료 요청이면 AppKit에 '끝내도 좋다'고 답한다). 마지막 창이 사라지면 런타임이 `ExitRequested`를 내고, 이미 확인했으므로
/// 그대로 끝난다(`RunEvent::Exit`에서 모듈 정리). 메인 창이 없으면 바로 끝낸다.
fn continue_quit<R: Runtime>(app: &AppHandle<R>, quit: &Quit, id: u64) -> bool {
    let Some(owed) = quit.confirm(id) else {
        return false;
    };
    if owed {
        // 시스템 종료 요청(재시동·로그아웃·Dock 종료)이다. AppKit이 답을 기다리니 창을 없애지 않고 그 답으로 끝낸다.
        quit.answer(true, true);
        return true;
    }
    let destroyed = app.get_window(MAIN).is_some_and(|w| w.destroy().is_ok());
    if !destroyed {
        app.exit(0);
    }
    true
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        quit_generation,
        quit_set_guard,
        quit_ack,
        quit_cancel,
        quit_continue
    ]
}

pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Quit::default());
    #[cfg(target_os = "macos")]
    install_should_terminate(app);
    Ok(())
}

pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

/// 멈춰 세우고 프런트에 알린다. 멈췄으면 `true`다(호출한 쪽이 종료·닫기를 막는다).
/// 새 대기는 `ack_limit` 안에 ack가 없으면 풀린다. `system`은 AppKit의 종료 요청이라, 멈추면 호출한 쪽이 '나중에 답함'으로
/// 답하고 이 대기가 끝날 때 `Quit::answer`로 실제 답을 보낸다.
fn hold_and_notify<R: Runtime>(
    app: &AppHandle<R>,
    source: Source,
    programmatic: bool,
    system: bool,
    ack_limit: Duration,
) -> bool {
    let Some(quit) = app.try_state::<Quit>() else {
        return false;
    };
    let Decision::Hold { id, fresh } = quit.request(programmatic, Instant::now(), ack_limit) else {
        return false;
    };
    // 이벤트를 받을 메인 웹뷰가 없거나 보내지 못하면 아무도 답할 수 없으니 막지 않는다.
    // 자식 웹뷰가 붙은 창에서는 get_webview_window가 None이라 웹뷰로 찾는다(계획 4.4절 끝).
    let payload = Requested { id, reason: source };
    if app.get_webview(MAIN).is_none() || app.emit_to(MAIN, REQUESTED_EVENT, payload).is_err() {
        quit.abandon(id);
        return false;
    }
    if system && !quit.mark_system(id) {
        return false;
    }
    if fresh {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(ack_limit).await;
            if let Some(quit) = app.try_state::<Quit>()
                && quit.expire(id, Instant::now())
            {
                tracing::warn!("종료 확인 이벤트에 ack가 없어 막기를 풀었다");
            }
        });
    }
    true
}

/// `lib.rs`의 `RunEvent::ExitRequested`가 부른다.
pub fn on_exit_requested<R: Runtime>(app: &AppHandle<R>, api: &ExitRequestApi, code: Option<i32>) {
    if hold_and_notify(app, Source::Quit, code.is_some(), false, ACK_LIMIT) {
        api.prevent_exit();
    }
}

/// `lib.rs`의 창 이벤트가 부른다. 메인 창의 닫기만 본다.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event
        && window.label() == MAIN
        && hold_and_notify(
            window.app_handle(),
            Source::WindowClose,
            false,
            false,
            ACK_LIMIT,
        )
    {
        api.prevent_close();
    }
}

/// `lib.rs`의 페이지 로드 훅이 부른다. 메인 웹뷰가 로드되기 시작하면 앞 문서가 켠 가드를 푼다.
pub fn on_page_load<R: Runtime>(webview: &Webview<R>, payload: &PageLoadPayload<'_>) {
    if webview.label() == MAIN
        && payload.event() == PageLoadEvent::Started
        && let Some(quit) = webview.try_state::<Quit>()
    {
        quit.page_loading();
    }
}

/// `applicationShouldTerminate:`가 부른다. 확인 흐름으로 멈췄으면 `true`(AppKit에 '나중에 답함'을 돌려주고, 답은 대기가 끝날 때 보낸다).
fn on_should_terminate<R: Runtime>(app: &AppHandle<R>) -> bool {
    hold_and_notify(app, Source::Quit, false, true, ACK_LIMIT)
}

/// Dock의 종료·Apple Event quit·`terminate:`는 tao가 받지 않아 확인 없이 끝난다(research 13 7절). tao의 앱 대리자 클래스에
/// `applicationShouldTerminate:`를 걸어 같은 확인 흐름으로 보낸다. 앱을 만들 때(setup, 메인 스레드) 한 번 부른다.
#[cfg(target_os = "macos")]
fn install_should_terminate<R: Runtime>(app: &AppHandle<R>) {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    let handle = app.clone();
    if let Some(quit) = app.try_state::<Quit>() {
        let reply_app = app.clone();
        // AppKit의 답은 메인 스레드에서 보낸다. 대기가 끝나는 곳(명령·타이머)은 메인 스레드가 아니다.
        let _ = quit.reply.set(Box::new(move |allow| {
            let _ = reply_app.run_on_main_thread(move || unsafe { should_terminate::reply(allow) });
        }));
    }
    if !should_terminate::set_check(Box::new(move || on_should_terminate(&handle))) {
        tracing::warn!("Dock 종료 확인을 이미 걸었다");
        return;
    }
    unsafe {
        let Some(ns_app) = AnyClass::get(c"NSApplication") else {
            tracing::warn!("NSApplication이 없어 Dock 종료를 확인 흐름에 걸지 못했다");
            return;
        };
        let ns_app: *mut AnyObject = msg_send![ns_app, sharedApplication];
        let delegate: *mut AnyObject = msg_send![ns_app, delegate];
        if delegate.is_null() {
            tracing::warn!("앱 대리자가 없어 Dock 종료를 확인 흐름에 걸지 못했다");
            return;
        }
        let class = objc2::ffi::object_getClass(delegate) as *mut AnyClass;
        if let Err(e) = should_terminate::hook_class(class) {
            tracing::warn!("Dock 종료를 확인 흐름에 걸지 못했다: {e}");
        }
    }
}

/// `applicationShouldTerminate:` 걸기. 클래스(또는 상위 클래스)에 이미 구현이 있으면 버리지 않고, 확인 흐름이 막지 않을 때
/// 그 구현의 답을 돌려준다. 확인 흐름이 막으면 취소가 아니라 '나중에 답함'(`NSTerminateLater`)을 돌려주고, 대기가 끝나면
/// `reply`로 답한다 — 취소로 답하면 재시동·로그아웃이 그 앱 때문에 매번 한 번씩 실패한다.
#[cfg(target_os = "macos")]
mod should_terminate {
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{ffi, sel};
    use std::sync::{Mutex, OnceLock};

    pub type Check = Box<dyn Fn() -> bool + Send + Sync>;
    type Handler = unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize;

    static CHECK: OnceLock<Check> = OnceLock::new();
    /// 건 클래스마다 원래 구현(없으면 None). 클래스 주소로 찾는다.
    static PREVIOUS: Mutex<Vec<(usize, Option<Imp>)>> = Mutex::new(Vec::new());
    // NSApplicationTerminateReply
    pub const TERMINATE_NOW: usize = 1;
    pub const TERMINATE_LATER: usize = 2;

    /// 확인 흐름(멈췄으면 true). 한 번만 걸 수 있다.
    pub fn set_check(check: Check) -> bool {
        CHECK.set(check).is_ok()
    }

    /// 나중에 답하기로 한 종료 요청에 답한다(메인 스레드). 끝내도 좋다는 답은 원래 대리자 구현이 있으면 그 답을 거친다: 취소면
    /// 취소로, '나중에 답함'이면 그 구현이 답하도록 두고, 그 밖이면(또는 구현이 없으면) 끝낸다.
    ///
    /// # Safety
    /// 메인 스레드에서 부른다.
    pub unsafe fn reply(allow: bool) {
        use objc2::msg_send;
        use objc2::runtime::Bool;
        let Some(ns_app) = AnyClass::get(c"NSApplication") else {
            return;
        };
        let ns_app: *mut AnyObject = unsafe { msg_send![ns_app, sharedApplication] };
        let mut answer = allow;
        if allow {
            let delegate: *mut AnyObject = unsafe { msg_send![ns_app, delegate] };
            if !delegate.is_null()
                && let Some(prev) = unsafe { previous_for(&*delegate) }
            {
                let prev = unsafe { std::mem::transmute::<Imp, Handler>(prev) };
                let previous =
                    unsafe { prev(&*delegate, sel!(applicationShouldTerminate:), ns_app) };
                if previous == TERMINATE_LATER {
                    return;
                }
                answer = previous != 0;
            }
        }
        let _: () =
            unsafe { msg_send![ns_app, replyToApplicationShouldTerminate: Bool::new(answer)] };
    }

    /// 받는 객체의 클래스에서 위로 올라가며 건 클래스의 원래 구현을 찾는다.
    unsafe fn previous_for(this: &AnyObject) -> Option<Imp> {
        let table = PREVIOUS.lock().unwrap_or_else(|e| e.into_inner());
        let mut class = unsafe { ffi::object_getClass(this) };
        while !class.is_null() {
            if let Some((_, prev)) = table.iter().find(|(c, _)| *c == class as usize) {
                return *prev;
            }
            class = unsafe { ffi::class_getSuperclass(class) };
        }
        None
    }

    unsafe extern "C-unwind" fn hook(this: &AnyObject, cmd: Sel, sender: *mut AnyObject) -> usize {
        if CHECK.get().is_some_and(|check| check()) {
            return TERMINATE_LATER;
        }
        match unsafe { previous_for(this) } {
            Some(prev) => {
                let prev = unsafe { std::mem::transmute::<Imp, Handler>(prev) };
                unsafe { prev(this, cmd, sender) }
            }
            None => TERMINATE_NOW,
        }
    }

    /// `class`에 건다. 그 클래스에 직접 있는 구현은 바꿔 끼우고, 상위 클래스에서 물려받은 구현은 아래에 더한 구현이 부른다.
    ///
    /// # Safety
    /// `class`는 살아 있는 Objective-C 클래스여야 하고, 메인 스레드에서 부른다.
    pub unsafe fn hook_class(class: *mut AnyClass) -> Result<(), &'static str> {
        let sel = sel!(applicationShouldTerminate:);
        let imp = unsafe { std::mem::transmute::<Handler, Imp>(hook) };
        let method = unsafe { ffi::class_getInstanceMethod(class, sel) };
        let inherited = if method.is_null() {
            None
        } else {
            unsafe { ffi::method_getImplementation(method) }
        };
        if inherited.is_some_and(|p| p as usize == imp as usize) {
            return Err("이미 걸었다");
        }
        let mut table = PREVIOUS.lock().unwrap_or_else(|e| e.into_inner());
        table.retain(|(c, _)| *c != class as usize);
        table.push((class as usize, inherited));
        drop(table);
        // NSUInteger 반환, self·_cmd·sender.
        if unsafe { ffi::class_addMethod(class, sel, imp, c"Q@:@".as_ptr()) }.as_bool() {
            return Ok(());
        }
        // 이 클래스에 직접 있다: 바꿔 끼우고 돌려받은 원래 구현을 쥔다.
        let own = unsafe { ffi::method_setImplementation(method, imp) };
        let mut table = PREVIOUS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = table.iter_mut().find(|(c, _)| *c == class as usize) {
            entry.1 = own;
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn check_is_set() -> bool {
        CHECK.get().is_some()
    }
}

/// 기본 메뉴에서 Quit 항목(AppKit `terminate:`로 직행)을 확인 흐름으로 가는 항목으로 바꾸고, 창 닫기(⌘W) 항목을 뺀 앱 메뉴.
pub fn app_menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let menu = Menu::default(app)?;
    for item in menu.items()? {
        let MenuItemKind::Submenu(submenu) = item else {
            continue;
        };
        for entry in submenu.items()? {
            // 창 닫기(⌘W)는 메뉴가 먼저 받아 창을 닫으므로 뺀다. ⌘W는 화면의 '탭 닫기'다(spec/02 6.8절).
            if let MenuItemKind::Predefined(predefined) = &entry
                && predefined.text()?.starts_with("Close Window")
            {
                submenu.remove(&entry)?;
                continue;
            }
            if let MenuItemKind::Predefined(predefined) = &entry
                && predefined.text()?.starts_with("Quit")
            {
                let label = predefined.text()?;
                submenu.remove(&entry)?;
                submenu.append(&MenuItem::with_id(
                    app,
                    QUIT_MENU_ID,
                    label,
                    true,
                    Some("CmdOrCtrl+Q"),
                )?)?;
            }
        }
    }
    Ok(menu)
}

/// 앱 종료를 요청한다. 가드가 켜져 있으면 확인 흐름으로, 꺼져 있으면 바로 끝낸다.
fn request_quit<R: Runtime>(app: &AppHandle<R>) {
    if !hold_and_notify(app, Source::Quit, false, false, ACK_LIMIT) {
        app.exit(0);
    }
}

/// `lib.rs`의 메뉴 이벤트가 부른다.
pub fn on_menu_event<R: Runtime>(app: &AppHandle<R>, event: MenuEvent) {
    if event.id() == QUIT_MENU_ID {
        request_quit(app);
    }
}

/// 재시작을 요청한다(spec/02 6.11절). 앱을 끌 때와 같은 확인을 거치고, 끝나면 `lib.rs`가 `RunEvent::Exit`에서
/// [`restart_requested`]를 보고 다시 띄운다.
pub fn request_restart<R: Runtime>(app: &AppHandle<R>) {
    if let Some(quit) = app.try_state::<Quit>() {
        quit.state.lock().unwrap().restart = true;
    }
    request_quit(app);
}

/// 이 종료가 재시작인가.
pub fn restart_requested<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<Quit>()
        .is_some_and(|quit| quit.state.lock().unwrap().restart)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Arc;
    use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};
    use tauri::{Listener, RunEvent, WebviewWindowBuilder};

    /// 잡는 결함: 앱 대리자 클래스가 상위 클래스에서 `applicationShouldTerminate:`를 물려받았을 때 그 답(나중에 끝냄 등)을 버리고
    /// 바로 끝낸다. 클래스에 직접 구현이 있으면 걸지 못해 Dock 종료가 확인 없이 끝난다.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_dock_quit_hook_keeps_the_delegate_answer_and_defers_when_held() {
        use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, Sel};
        use objc2::{msg_send, sel};
        use std::sync::atomic::{AtomicBool, Ordering};

        static HOLD: AtomicBool = AtomicBool::new(false);
        const BASE_ANSWER: usize = should_terminate::TERMINATE_NOW;
        extern "C-unwind" fn answer(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
            BASE_ANSWER
        }
        assert!(!should_terminate::check_is_set());
        assert!(should_terminate::set_check(Box::new(
            || HOLD.load(Ordering::SeqCst)
        )));

        let object = AnyClass::get(c"NSObject").unwrap();
        let with_answer = |name: &std::ffi::CStr| {
            let mut b = ClassBuilder::new(name, object).unwrap();
            unsafe {
                b.add_method(
                    sel!(applicationShouldTerminate:),
                    answer as extern "C-unwind" fn(_, _, _) -> _,
                )
            };
            b.register()
        };
        let base = with_answer(c"AgentBridgeQuitTestBase");
        let inherits = ClassBuilder::new(c"AgentBridgeQuitTestInherits", base)
            .unwrap()
            .register();
        let own = with_answer(c"AgentBridgeQuitTestOwn");
        for class in [inherits, own] {
            unsafe { should_terminate::hook_class(class as *const AnyClass as *mut AnyClass) }
                .unwrap();
        }
        let ask = |class: &AnyClass| -> usize {
            unsafe {
                let obj: *mut AnyObject = msg_send![class, new];
                let answer: usize =
                    msg_send![obj, applicationShouldTerminate: std::ptr::null_mut::<AnyObject>()];
                let _: () = msg_send![obj, release];
                answer
            }
        };

        assert_eq!(ask(inherits), BASE_ANSWER);
        assert_eq!(ask(own), BASE_ANSWER);
        assert_eq!(ask(base), BASE_ANSWER);
        HOLD.store(true, Ordering::SeqCst);
        // 막았을 때는 취소가 아니라 '나중에 답함'이다(재시동·로그아웃이 취소되지 않게).
        assert_eq!(ask(inherits), should_terminate::TERMINATE_LATER);
        assert_eq!(ask(own), should_terminate::TERMINATE_LATER);
        assert_eq!(ask(base), BASE_ANSWER);
    }

    fn app_with(main_window: bool) -> tauri::App<MockRuntime> {
        let app = mock_builder()
            .manage(Quit::default())
            .build(mock_context(noop_assets()))
            .unwrap();
        if main_window {
            WebviewWindowBuilder::new(&app, MAIN, Default::default())
                .build()
                .unwrap();
        }
        app
    }

    /// 가드를 켠 앱과 그 앱이 받은 `quit:requested`(id) 목록.
    fn guarded(app: &tauri::App<MockRuntime>) -> Arc<Mutex<Vec<u64>>> {
        let quit = app.state::<Quit>();
        assert!(quit.set_guard(true, quit.generation()));
        let seen = Arc::new(Mutex::new(vec![]));
        let sink = Arc::clone(&seen);
        app.listen_any(REQUESTED_EVENT, move |event| {
            let payload: serde_json::Value = serde_json::from_str(event.payload()).unwrap();
            sink.lock().unwrap().push(payload["id"].as_u64().unwrap());
        });
        seen
    }

    const LIMIT: Duration = Duration::from_millis(80);

    fn wait_past_limit() {
        std::thread::sleep(LIMIT * 4);
    }

    fn request(app: &tauri::App<MockRuntime>) -> bool {
        hold_and_notify(app.handle(), Source::Quit, false, false, LIMIT)
    }

    fn guard_on(quit: &Quit) -> bool {
        quit.state.lock().unwrap().guard
    }

    fn pending_id(quit: &Quit) -> Option<u64> {
        quit.state.lock().unwrap().pending.map(|p| p.id)
    }

    // 잡는 결함: 다시 로드되기 전 문서가 늦게 보낸 요청(웹뷰 만들기·스트림 시작)이 새 문서의 화면 위에 자원을 만든다.
    #[test]
    fn a_request_from_the_previous_document_is_refused() {
        let app = app_with(false);
        let quit = app.state::<Quit>();
        let old = quit.generation();
        assert!(ensure_current_document(app.handle(), old).is_ok());
        quit.page_loading();
        let refused = ensure_current_document(app.handle(), old).unwrap_err();
        assert_eq!(refused.kind, crate::error::CONFLICT);
        // 화면이 이 거절만 알아보고 세대를 다시 읽는다.
        assert_eq!(
            refused.data,
            Some(serde_json::json!({ "staleDocument": true }))
        );
        assert!(ensure_current_document(app.handle(), old + 1).is_ok());
    }

    // 잡는 결함: 가드가 꺼진(프런트가 안 뜬) 때나 코드로 낸 종료까지 붙잡혀 앱이 끝나지 않는다.
    #[test]
    fn only_user_requests_are_held_while_the_guard_is_on() {
        let quit = Quit::default();
        let now = Instant::now();
        assert_eq!(quit.request(false, now, LIMIT), Decision::Proceed);
        quit.set_guard(true, 0);
        assert_eq!(quit.request(true, now, LIMIT), Decision::Proceed);
        assert_eq!(
            quit.request(false, now, LIMIT),
            Decision::Hold { id: 1, fresh: true }
        );
    }

    // 잡는 결함: 확인 창이 떠 있는 동안 종료를 또 요청하면 대기 번호가 덮어써져 앞 요청의 응답이 뒤 대기를 지운다.
    #[test]
    fn a_second_request_resends_the_same_id_instead_of_a_new_pending() {
        let app = app_with(true);
        let seen = guarded(&app);

        assert!(request(&app));
        assert!(request(&app));

        assert_eq!(*seen.lock().unwrap(), [1, 1]);
        // 대기는 하나뿐이라 한 번의 취소로 풀린다.
        let quit = app.state::<Quit>();
        assert!(quit.cancel(1));
        assert_eq!(
            quit.request(false, Instant::now(), LIMIT),
            Decision::Hold { id: 2, fresh: true }
        );
    }

    // 잡는 결함: 정상 확인 창을 오래 열어 두면 가드가 꺼져 다음 종료가 확인 없이 지나간다.
    #[test]
    fn an_acked_request_keeps_the_guard_however_long_the_dialog_stays_open() {
        let app = app_with(true);
        let seen = guarded(&app);

        assert!(request(&app));
        assert!(app.state::<Quit>().ack(1, Instant::now()));
        wait_past_limit();

        assert!(request(&app));
        assert_eq!(*seen.lock().unwrap(), [1, 1]);
        assert!(guard_on(&app.state::<Quit>()));
    }

    // 잡는 결함: 웹뷰가 죽거나 멈춰 ack가 없는데도 계속 막아 앱을 끝낼 수 없다.
    #[test]
    fn an_unacked_request_releases_the_guard_so_the_next_one_proceeds() {
        let app = app_with(true);
        guarded(&app);

        assert!(request(&app));
        wait_past_limit();

        assert!(!guard_on(&app.state::<Quit>()));
        assert!(!request(&app));
    }

    // 잡는 결함: 타이머가 아직 돌지 못한 사이(바쁜 런타임) 마감 지난 대기에 재요청이 오면 같은 id로 다시 막아,
    // 답할 문서가 없는 채로 종료가 계속 붙잡힌다.
    #[test]
    fn a_rerequest_after_the_deadline_without_ack_proceeds() {
        let quit = Quit::default();
        quit.set_guard(true, 0);
        let t0 = Instant::now();
        assert_eq!(
            quit.request(false, t0, LIMIT),
            Decision::Hold { id: 1, fresh: true }
        );

        assert_eq!(quit.request(false, t0 + LIMIT, LIMIT), Decision::Proceed);
        assert_eq!(pending_id(&quit), None);
        assert!(!guard_on(&quit));
    }

    // 잡는 결함: 마감 뒤에 온 ack가 대기를 살려 둬, 그 사이 풀렸어야 할 막기가 남거나 확인 창의 답이 엇갈린다.
    #[test]
    fn a_late_ack_is_refused_and_releases_the_guard() {
        let quit = Quit::default();
        quit.set_guard(true, 0);
        let t0 = Instant::now();
        quit.request(false, t0, LIMIT);

        assert!(!quit.ack(1, t0 + LIMIT));
        assert_eq!(pending_id(&quit), None);
        assert!(!guard_on(&quit));
        // 늦은 ack 뒤 늦게 온 타이머도 아무것도 바꾸지 않는다.
        assert!(!quit.expire(1, t0 + LIMIT * 2));
    }

    // 잡는 결함: 취소된 앞 요청의 타이머가 뒤늦게 돌아 그 뒤에 만든 새 대기를 지우고 가드를 끈다.
    #[test]
    fn a_stale_timer_does_not_clear_a_newer_pending() {
        let quit = Quit::default();
        quit.set_guard(true, 0);
        let t0 = Instant::now();
        quit.request(false, t0, LIMIT);
        assert!(quit.cancel(1));
        let t1 = t0 + LIMIT / 2;
        assert_eq!(
            quit.request(false, t1, LIMIT),
            Decision::Hold { id: 2, fresh: true }
        );

        // 1번 대기의 타이머는 t0 + LIMIT에 돈다. 2번 대기의 마감(t1 + LIMIT)은 아직이다.
        assert!(!quit.expire(1, t0 + LIMIT));
        assert_eq!(pending_id(&quit), Some(2));
        assert!(guard_on(&quit));
        assert!(quit.ack(2, t0 + LIMIT));
    }

    // 잡는 결함: 이미 끝난 요청의 응답(낡은 id)이 지금 대기를 지우거나 앱을 끝낸다.
    #[test]
    fn answers_for_an_old_id_are_ignored() {
        let quit = Quit::default();
        quit.set_guard(true, 0);
        let now = Instant::now();
        assert_eq!(
            quit.request(false, now, LIMIT),
            Decision::Hold { id: 1, fresh: true }
        );
        assert!(quit.cancel(1));
        assert_eq!(
            quit.request(false, now, LIMIT),
            Decision::Hold { id: 2, fresh: true }
        );

        assert!(!quit.cancel(1));
        assert!(quit.confirm(1).is_none());
        assert!(!quit.ack(1, now));

        assert_eq!(pending_id(&quit), Some(2));
        assert!(!quit.state.lock().unwrap().pending.unwrap().acked);
        assert!(quit.confirm(2).is_some());
        // 끝내기로 한 뒤에는 더 막지 않는다.
        assert_eq!(quit.request(false, now, LIMIT), Decision::Proceed);
    }

    // 잡는 결함: 문서가 다시 로드된 뒤 낡은 문서의 응답·가드 설정이 새 문서의 상태를 바꾼다.
    #[test]
    fn a_reload_drops_the_guard_and_ignores_the_old_document() {
        let quit = Quit::default();
        let now = Instant::now();
        let old = quit.generation();
        assert!(quit.set_guard(true, old));
        assert_eq!(
            quit.request(false, now, LIMIT),
            Decision::Hold { id: 1, fresh: true }
        );

        quit.page_loading();

        assert_eq!(quit.request(false, now, LIMIT), Decision::Proceed);
        assert!(!quit.set_guard(true, old));
        assert!(!quit.cancel(1));
        assert!(quit.confirm(1).is_none());
        assert_eq!(quit.request(false, now, LIMIT), Decision::Proceed);
        let new = quit.generation();
        assert_eq!(new, old + 1);
        assert!(quit.set_guard(true, new));
        assert_eq!(
            quit.request(false, now, LIMIT),
            Decision::Hold { id: 2, fresh: true }
        );
    }

    // 잡는 결함: 이벤트를 받을 메인 웹뷰가 없는데도 종료를 막아 아무도 답하지 못한 채 앱이 안 끝난다.
    #[test]
    fn a_request_that_cannot_be_sent_is_not_held() {
        let app = app_with(false);
        guarded(&app);

        assert!(!request(&app));
        let quit = app.state::<Quit>();
        assert_eq!(pending_id(&quit), None);
        // 대기가 남지 않아 다음 요청도 새로 판정한다.
        assert_eq!(
            quit.request(false, Instant::now(), LIMIT),
            Decision::Hold { id: 2, fresh: true }
        );
    }

    /// 시스템 종료 요청으로 막은 대기를 가진 `Quit`과 AppKit에 간 답의 기록.
    fn system_hold(t0: Instant) -> (Quit, Arc<Mutex<Vec<bool>>>) {
        let quit = Quit::default();
        let sent = Arc::new(Mutex::new(vec![]));
        let sink = Arc::clone(&sent);
        assert!(
            quit.reply
                .set(Box::new(move |allow| sink.lock().unwrap().push(allow)))
                .is_ok()
        );
        quit.set_guard(true, 0);
        assert_eq!(
            quit.request(false, t0, LIMIT),
            Decision::Hold { id: 1, fresh: true }
        );
        assert!(quit.mark_system(1));
        (quit, sent)
    }

    // 잡는 결함: 재시동·로그아웃 요청에 '나중에 답함'으로 답해 놓고, 취소·ack 시한 초과·문서 재로드로 대기가 끝나도
    // 답을 안 보내 시스템 종료가 멈춘다. 끝내는 길이 아닌 끝은 모두 '취소'로 한 번만 답한다.
    #[test]
    fn a_system_terminate_is_declined_once_when_its_pending_ends_without_quitting() {
        let t0 = Instant::now();
        type End = fn(&Quit, Instant);
        let endings: [(&str, End); 5] = [
            ("취소", |q, _| assert!(q.cancel(1))),
            ("ack 없이 시한", |q, t| assert!(q.expire(1, t + LIMIT))),
            ("늦은 ack", |q, t| assert!(!q.ack(1, t + LIMIT))),
            ("문서 다시 로드", |q, _| q.page_loading()),
            ("시한 뒤 재요청", |q, t| {
                assert_eq!(q.request(false, t + LIMIT, LIMIT), Decision::Proceed)
            }),
        ];
        for (name, end) in endings {
            let (quit, sent) = system_hold(t0);
            assert!(
                sent.lock().unwrap().is_empty(),
                "{name}: 대기 중에는 답하지 않는다"
            );
            end(&quit, t0);
            assert_eq!(*sent.lock().unwrap(), [false], "{name}");
            // 늦은 타이머가 다시 돌아도 두 번 답하지 않는다.
            assert!(!quit.expire(1, t0 + LIMIT * 2));
            assert_eq!(sent.lock().unwrap().len(), 1, "{name}: 한 번만");
        }
    }

    // 잡는 결함: 재시작을 취소했는데(또는 확인 창이 답 없이 풀렸는데) 다음 ⌘Q가 재시작이 되거나, 확인한 재시작이 그냥 종료가 된다.
    #[test]
    fn a_restart_is_kept_when_confirmed_and_dropped_when_its_pending_ends_without_quitting() {
        let t0 = Instant::now();
        type End = fn(&Quit, Instant);
        let endings: [(&str, End); 5] = [
            ("확인", |q, _| assert_eq!(q.confirm(1), Some(false))),
            ("취소", |q, _| assert!(q.cancel(1))),
            ("ack 없이 시한", |q, t| assert!(q.expire(1, t + LIMIT))),
            ("늦은 ack", |q, t| assert!(!q.ack(1, t + LIMIT))),
            ("문서 다시 로드", |q, _| q.page_loading()),
        ];
        for (name, end) in endings {
            let quit = Quit::default();
            quit.set_guard(true, 0);
            quit.state.lock().unwrap().restart = true;
            assert_eq!(
                quit.request(false, t0, LIMIT),
                Decision::Hold { id: 1, fresh: true }
            );
            end(&quit, t0);
            assert_eq!(quit.state.lock().unwrap().restart, name == "확인", "{name}");
        }
    }

    // 잡는 결함: 시스템 종료 요청이 아닌 종료(⌘Q·창 닫기)의 대기가 끝날 때도 AppKit에 답을 보내거나,
    // 시스템 종료 요청에서 끝내기로 했는데 창을 없애 앱이 대리자 답 없이 끝난다.
    #[test]
    fn only_system_terminate_pendings_are_answered_and_they_do_not_destroy_the_window() {
        let t0 = Instant::now();
        let quit = Quit::default();
        let sent = Arc::new(Mutex::new(vec![]));
        let sink = Arc::clone(&sent);
        assert!(
            quit.reply
                .set(Box::new(move |allow| sink.lock().unwrap().push(allow)))
                .is_ok()
        );
        quit.set_guard(true, 0);
        quit.request(false, t0, LIMIT);
        assert!(quit.cancel(1));
        assert!(sent.lock().unwrap().is_empty());

        let app = app_with(true);
        let sent = Arc::new(Mutex::new(vec![]));
        let sink = Arc::clone(&sent);
        let quit = app.state::<Quit>();
        assert!(
            quit.reply
                .set(Box::new(move |allow| sink.lock().unwrap().push(allow)))
                .is_ok()
        );
        guarded(&app);
        assert!(hold_and_notify(
            app.handle(),
            Source::Quit,
            false,
            true,
            ACK_LIMIT
        ));
        assert!(continue_quit(app.handle(), &quit, 1));
        assert_eq!(*sent.lock().unwrap(), [true]);
        assert!(
            app.get_window(MAIN).is_some(),
            "AppKit이 끝내므로 창은 그대로다"
        );
    }

    // 잡는 결함: 확인 창에서 '닫기'를 눌러도 앱이 끝나지 않는다 — 끝내는 호출이 없거나, 그 뒤 오는 종료 요청을
    // 종료 훅이 다시 붙잡는다.
    #[test]
    fn quit_continue_ends_the_app() {
        let app = app_with(true);
        guarded(&app);
        assert!(hold_and_notify(
            app.handle(),
            Source::WindowClose,
            false,
            false,
            ACK_LIMIT
        ));
        let exited = Rc::new(Cell::new(false));
        let seen_exit = Rc::clone(&exited);
        let mut ticks = 0;
        // 모의 실행 루프는 한 바퀴에 1초를 쉰다. 몇 바퀴 안에 끝나지 않으면 막힌 것이다.
        app.run(move |app, event| match event {
            RunEvent::ExitRequested { api, code, .. } => on_exit_requested(app, &api, code),
            RunEvent::MainEventsCleared => {
                // 실행 루프가 돈 뒤에 끝내기로 한다(모의 런타임은 실행 전 창 파괴를 이벤트 없이 지운다).
                if ticks == 0 {
                    assert!(continue_quit(app, &app.state::<Quit>(), 1));
                }
                ticks += 1;
                assert!(ticks < 4, "quit_continue 뒤에도 앱이 끝나지 않았다");
            }
            RunEvent::Exit => seen_exit.set(true),
            _ => {}
        });
        assert!(exited.get());
    }
}
