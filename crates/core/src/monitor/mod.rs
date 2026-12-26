//! 모니터 항목 보관과 변경 이벤트, `monitor …` 명령·`monitor.list`(spec/03 3.10절, spec/02 6.9절).
//!
//! 항목은 워크스페이스 폴더의 `monitors.json`(`{ "items": [...] }`)에 넣은 순서대로 둔다. 같은 키를 다시 넣으면 그 자리를
//! 덮는다(순서는 그대로, `updatedAt`만 바뀐다). 쓰기는 워크스페이스 줄 안에서 하고 `monitor.changed`를 그 워크스페이스를 연
//! 화면에 보낸다.

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::cli::args::{fail, reject};
use crate::cli::screens::desktop_only;
use crate::core::Core;
use crate::error::CoreError;
use crate::fsutil::{atomic_write, now_iso};
use crate::protocol::{
    CliRunResult, Empty, Event, LabelValue, MonitorBody, MonitorItem, MonitorListResult,
    MonitorSeries, MonitorWatch, WorkspaceRef, methods,
};
use crate::registry::{CliCtx, Registry};
use crate::workspace_id::is_safe_segment;

#[cfg(test)]
mod tests;
pub mod watch;

/// 키 길이 상한.
pub const KEY_MAX: usize = 40;
/// 제목 길이 상한(UTF-16 단위, 기억 상한과 같은 센 법).
pub const TITLE_MAX: usize = 80;
pub const TEXT_MAX: usize = 2_000;
pub const SLICES_MAX: usize = 12;
pub const SERIES_MAX: usize = 6;
pub const POINTS_MAX: usize = 1_000;
pub const BARS_MAX: usize = 30;

fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// 키: 소문자·숫자·하이픈, 1~40자.
pub fn validate_key(key: &str) -> Result<(), String> {
    let ok = !key.is_empty()
        && key.len() <= KEY_MAX
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "모니터 키는 소문자·숫자·하이픈 {KEY_MAX}자 이하다: {key:?}"
        ))
    }
}

fn number(v: &Value, what: &str) -> Result<f64, String> {
    match v {
        // serde_json이 읽은 수는 늘 유한하다(`1e999`는 읽기에서 거절된다). 그래도 값을 꺼낼 때 한 번 더 본다.
        Value::Number(n) => n
            .as_f64()
            .filter(|f| f.is_finite())
            .ok_or_else(|| format!("{what}는 유한한 수여야 한다")),
        _ => Err(format!("{what}는 유한한 수여야 한다")),
    }
}

fn string<'a>(v: Option<&'a Value>, what: &str) -> Result<&'a str, String> {
    match v {
        Some(Value::String(s)) => Ok(s),
        _ => Err(format!("{what}는 문자열이어야 한다")),
    }
}

fn opt_string(o: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("{key}는 문자열이어야 한다")),
    }
}

/// `color`: `#rgb`·`#rrggbb`.
fn opt_color(o: &Map<String, Value>, what: &str) -> Result<Option<String>, String> {
    match o.get("color") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s))
            if matches!(s.len(), 4 | 7)
                && s.starts_with('#')
                && s[1..].bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            Ok(Some(s.clone()))
        }
        Some(_) => Err(format!("{what}는 #rgb나 #rrggbb여야 한다")),
    }
}

fn array<'a>(
    o: &'a Map<String, Value>,
    key: &str,
    max: usize,
    unit: &str,
) -> Result<&'a Vec<Value>, String> {
    match o.get(key) {
        Some(Value::Array(a)) if a.len() <= max => Ok(a),
        Some(Value::Array(a)) => Err(format!(
            "{key}는 {max}{unit} 이하여야 한다 (지금 {}{unit})",
            a.len()
        )),
        _ => Err(format!("{key}는 배열이어야 한다")),
    }
}

fn label_values(items: &[Value], key: &str) -> Result<Vec<LabelValue>, String> {
    items
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let o = v
                .as_object()
                .ok_or_else(|| format!("{key}[{i}]는 {{ label, value }} 객체여야 한다"))?;
            Ok(LabelValue {
                label: string(o.get("label"), &format!("{key}[{i}].label"))?.to_owned(),
                value: number(
                    o.get("value").unwrap_or(&Value::Null),
                    &format!("{key}[{i}].value"),
                )?,
                color: opt_color(o, &format!("{key}[{i}].color"))?,
            })
        })
        .collect()
}

fn series(items: &[Value]) -> Result<Vec<MonitorSeries>, String> {
    items
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let o = v
                .as_object()
                .ok_or_else(|| format!("series[{i}]는 {{ label, points }} 객체여야 한다"))?;
            let label = string(o.get("label"), &format!("series[{i}].label"))?.to_owned();
            let pts =
                array(o, "points", POINTS_MAX, "개").map_err(|e| format!("series[{i}].{e}"))?;
            let points = pts
                .iter()
                .enumerate()
                .map(|(j, p)| match p.as_array().map(Vec::as_slice) {
                    Some([x, y]) => Ok((
                        number(x, &format!("series[{i}].points[{j}][0]"))?,
                        number(y, &format!("series[{i}].points[{j}][1]"))?,
                    )),
                    _ => Err(format!("series[{i}].points[{j}]는 [x, y] 쌍이어야 한다")),
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(MonitorSeries {
                label,
                points,
                color: opt_color(o, &format!("series[{i}].color"))?,
            })
        })
        .collect()
}

/// `--json` 본문을 검사해 항목으로 만든다. 틀린 곳을 적은 문구를 돌려준다.
pub fn parse_item(key: &str, json_text: &str, now: &str) -> Result<MonitorItem, String> {
    validate_key(key)?;
    let root: Value = serde_json::from_str(json_text)
        .map_err(|e| format!("--json이 올바른 JSON이 아니다 (숫자는 유한해야 한다): {e}"))?;
    let o = root
        .as_object()
        .ok_or_else(|| "--json은 JSON 객체여야 한다".to_owned())?;
    let title = string(o.get("title"), "title")?;
    if title.trim().is_empty() {
        return Err("title이 비어 있다".into());
    }
    if len16(title) > TITLE_MAX {
        return Err(format!(
            "title은 {TITLE_MAX}자 이하여야 한다 (지금 {}자)",
            len16(title)
        ));
    }
    let body = match o.get("kind").and_then(Value::as_str) {
        Some("progress") => MonitorBody::Progress {
            value: number(o.get("value").unwrap_or(&Value::Null), "value")?,
            max: number(o.get("max").unwrap_or(&Value::Null), "max")?,
            label: opt_string(o, "label")?,
            color: opt_color(o, "color")?,
        },
        Some("text") => {
            let text = string(o.get("text"), "text")?;
            if len16(text) > TEXT_MAX {
                return Err(format!(
                    "text는 {TEXT_MAX}자 이하여야 한다 (지금 {}자)",
                    len16(text)
                ));
            }
            MonitorBody::Text {
                text: text.to_owned(),
            }
        }
        Some("donut") => MonitorBody::Donut {
            slices: label_values(array(o, "slices", SLICES_MAX, "개")?, "slices")?,
        },
        Some("line") => MonitorBody::Line {
            series: series(array(o, "series", SERIES_MAX, "개")?)?,
            x_label: opt_string(o, "xLabel")?,
            y_label: opt_string(o, "yLabel")?,
        },
        Some("bar") => MonitorBody::Bar {
            bars: label_values(array(o, "bars", BARS_MAX, "개")?, "bars")?,
            unit: opt_string(o, "unit")?,
        },
        _ => return Err("kind는 progress, text, donut, line, bar 중 하나다".into()),
    };
    Ok(MonitorItem {
        key: key.to_owned(),
        title: title.to_owned(),
        body,
        updated_at: now.to_owned(),
        watch: None,
        error: None,
    })
}

/// 항목의 종류 이름.
pub fn kind_of(item: &MonitorItem) -> &'static str {
    match item.body {
        MonitorBody::Progress { .. } => "progress",
        MonitorBody::Text { .. } => "text",
        MonitorBody::Donut { .. } => "donut",
        MonitorBody::Line { .. } => "line",
        MonitorBody::Bar { .. } => "bar",
    }
}

/// `monitors.json`을 읽는다. 없거나 깨졌으면 빈 목록이고, 모양이 틀린 항목은 건너뛴다.
pub fn load(file: &Path) -> Vec<MonitorItem> {
    let Ok(bytes) = std::fs::read(file) else {
        return vec![];
    };
    let Ok(root) = serde_json::from_slice::<Value>(&bytes) else {
        return vec![];
    };
    root.get("items")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| serde_json::from_value::<MonitorItem>(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn store(file: &Path, items: &[MonitorItem]) -> Result<(), CoreError> {
    let mut text = serde_json::to_string_pretty(&json!({ "items": items }))
        .map_err(|e| CoreError::failed(format!("monitors.json을 만들지 못했다: {e}")))?;
    text.push('\n');
    atomic_write(file, text.as_bytes())
        .map_err(|e| CoreError::failed(format!("monitors.json을 쓰지 못했다: {e}")))
}

pub(crate) fn require_workspace(core: &Core, ws: &str) -> Result<(), CoreError> {
    if !is_safe_segment(ws) {
        return Err(CoreError::invalid("워크스페이스 ID가 잘못됐다"));
    }
    if !crate::workspace_store::exists(core.paths(), ws) {
        return Err(CoreError::not_found("워크스페이스를 찾을 수 없다")
            .with_text("workspace.not-found", []));
    }
    Ok(())
}

fn changed(core: &Core, ws: &str) {
    core.emit_to_workspace_hosts(
        ws,
        Event::MonitorChanged(WorkspaceRef {
            workspace_id: ws.into(),
        }),
    );
}

/// 항목을 넣거나 같은 키를 덮는다(자리 유지).
pub async fn set_item(core: &Core, ws: &str, item: MonitorItem) -> Result<(), CoreError> {
    require_workspace(core, ws)?;
    let file = core.paths().monitors_json(ws);
    core.queues()
        .workspace(ws)
        .run(|| async {
            let mut items = load(&file);
            match items.iter_mut().find(|i| i.key == item.key) {
                Some(slot) => *slot = item,
                None => items.push(item),
            }
            store(&file, &items)?;
            changed(core, ws);
            Ok(())
        })
        .await?
}

/// 항목을 뺀다. 있었으면 참.
pub async fn remove_item(core: &Core, ws: &str, key: &str) -> Result<bool, CoreError> {
    require_workspace(core, ws)?;
    let file = core.paths().monitors_json(ws);
    core.queues()
        .workspace(ws)
        .run(|| async {
            let mut items = load(&file);
            let before = items.len();
            items.retain(|i| i.key != key);
            if items.len() == before {
                return Ok(false);
            }
            store(&file, &items)?;
            changed(core, ws);
            Ok(true)
        })
        .await?
}

/// 갱신 명령 한 번의 결과를 넣는다. 항목이 빠졌거나 갱신 명령이 바뀌었으면 넣지 않고 거짓(그 갱신을 멈춘다).
/// 성공이면 항목을 새 값으로 덮고(자리 · 갱신 명령 유지, 실패 문구는 지운다), 실패면 값을 두고 실패 문구만 적는다.
pub async fn apply_watch(
    core: &Core,
    ws: &str,
    key: &str,
    watch: &MonitorWatch,
    result: Result<MonitorItem, String>,
) -> Result<bool, CoreError> {
    let file = core.paths().monitors_json(ws);
    core.queues()
        .workspace(ws)
        .run(|| async {
            let mut items = load(&file);
            let Some(slot) = items
                .iter_mut()
                .find(|i| i.key == key && i.watch.as_ref() == Some(watch))
            else {
                return Ok(false);
            };
            match result {
                Ok(mut item) => {
                    item.watch = Some(watch.clone());
                    *slot = item;
                }
                Err(message) if slot.error.as_deref() == Some(message.as_str()) => return Ok(true),
                Err(message) => slot.error = Some(message),
            }
            store(&file, &items)?;
            changed(core, ws);
            Ok(true)
        })
        .await?
}

/// 넣은 순서의 항목 전부. 항목이 없는(또는 아직 등록 전인) 워크스페이스는 빈 목록이다.
pub async fn list_items(core: &Core, ws: &str) -> Result<Vec<MonitorItem>, CoreError> {
    if !is_safe_segment(ws) {
        return Err(CoreError::invalid("워크스페이스 ID가 잘못됐다"));
    }
    let file = core.paths().monitors_json(ws);
    core.queues()
        .workspace(ws)
        .run(|| async { load(&file) })
        .await
}

/// 판정 문구의 기능 이름(spec/02 4.1절).
const FEATURE: &str = "모니터는";

fn first_positional<'a>(args: &'a [String], cmd: &str) -> Result<&'a str, CliRunResult> {
    match args.first() {
        Some(v) if !v.starts_with("--") => Ok(v),
        _ => Err(reject(format!("{cmd}에는 모니터 키가 온다"))),
    }
}

pub(crate) async fn cmd_set(ctx: CliCtx, args: Vec<String>) -> CliRunResult {
    let note = match desktop_only(&ctx.core, &ctx.session, FEATURE) {
        Ok(n) => n,
        Err(r) => return r,
    };
    let key = match first_positional(&args, "monitor set") {
        Ok(k) => k.to_owned(),
        Err(r) => return r,
    };
    let json = match crate::cli::args::str_option(&args, "--json") {
        Ok(Some(j)) => j,
        Ok(None) => return reject("monitor set에는 --json이 온다"),
        Err(m) => return reject(m),
    };
    let item = match parse_item(&key, &json, &now_iso()) {
        Ok(i) => i,
        Err(m) => return reject(m),
    };
    let kind = kind_of(&item);
    match set_item(&ctx.core, &ctx.session.workspace_id, item).await {
        Ok(()) => CliRunResult::ok(format!("모니터 항목을 넣었다 ({key}, {kind}).\n{note}")),
        Err(e) => fail(&e),
    }
}

pub(crate) async fn cmd_watch(ctx: CliCtx, args: Vec<String>) -> CliRunResult {
    let note = match desktop_only(&ctx.core, &ctx.session, FEATURE) {
        Ok(n) => n,
        Err(r) => return r,
    };
    let key = match first_positional(&args, "monitor watch") {
        Ok(k) => k.to_owned(),
        Err(r) => return r,
    };
    if let Err(m) = validate_key(&key) {
        return reject(m);
    }
    let cmd = match crate::cli::args::str_option(&args, "--cmd") {
        Ok(Some(c)) => c,
        Ok(None) => return reject("monitor watch에는 --cmd가 온다"),
        Err(m) => return reject(m),
    };
    let every = match crate::cli::args::int_option(&args, "--every") {
        Ok(Some(n)) => n,
        Ok(None) => return reject("monitor watch에는 --every <초>가 온다"),
        Err(m) => return reject(m),
    };
    let every = match watch::validate(&cmd, every) {
        Ok(n) => n,
        Err(m) => return reject(m),
    };
    let ws = ctx.session.workspace_id.clone();
    if let Err(e) = require_workspace(&ctx.core, &ws) {
        return fail(&e);
    }
    let Some(cwd) = watch::workspace_folder(&ctx.core, &ws) else {
        return reject("워크스페이스 폴더를 찾을 수 없다");
    };
    // 넣기 전에 한 번 돌려 본다: 틀린 명령은 여기서 거절된다.
    let mut item = match watch::run_once(&cmd, &cwd, &key, watch::RUN_LIMIT).await {
        Ok(i) => i,
        Err(m) => return reject(m),
    };
    let kind = kind_of(&item);
    item.watch = Some(MonitorWatch { cmd, every });
    match set_item(&ctx.core, &ws, item).await {
        Ok(()) => CliRunResult::ok(format!(
            "모니터 항목을 넣었다 ({key}, {kind}, {every}초마다 갱신).\n{note}"
        )),
        Err(e) => fail(&e),
    }
}

pub(crate) async fn cmd_remove(ctx: CliCtx, args: Vec<String>) -> CliRunResult {
    let note = match desktop_only(&ctx.core, &ctx.session, FEATURE) {
        Ok(n) => n,
        Err(r) => return r,
    };
    let key = match first_positional(&args, "monitor remove") {
        Ok(k) => k.to_owned(),
        Err(r) => return r,
    };
    // 만들 수 없는 키는 '없다'가 아니라 키 오류로 알린다(오타를 놓치지 않게).
    if let Err(m) = validate_key(&key) {
        return reject(m);
    }
    match remove_item(&ctx.core, &ctx.session.workspace_id, &key).await {
        Ok(true) => CliRunResult::ok(format!("모니터 항목을 뺐다 ({key}).\n{note}")),
        Ok(false) => CliRunResult::ok(format!("\"{key}\" 모니터 항목이 없다.\n{note}")),
        Err(e) => fail(&e),
    }
}

/// `monitor list` 출력: 줄마다 `- <키> (<종류>) — <제목>`.
pub fn render_list(items: &[MonitorItem]) -> String {
    if items.is_empty() {
        return "모니터 항목이 없다.\n".into();
    }
    let mut out = String::new();
    for i in items {
        out.push_str(&format!("- {} ({}) — {}\n", i.key, kind_of(i), i.title));
    }
    out
}

pub(crate) async fn cmd_list(ctx: CliCtx, _args: Vec<String>) -> CliRunResult {
    let note = match desktop_only(&ctx.core, &ctx.session, FEATURE) {
        Ok(n) => n,
        Err(r) => return r,
    };
    match list_items(&ctx.core, &ctx.session.workspace_id).await {
        Ok(items) => CliRunResult::ok(render_list(&items) + &note),
        Err(e) => fail(&e),
    }
}

pub fn register(r: &mut Registry) {
    r.cli("monitor set", cmd_set);
    r.cli("monitor watch", cmd_watch);
    r.cli("monitor remove", cmd_remove);
    r.cli_read("monitor list", cmd_list);
    r.handle::<methods::MonitorList, _, _>(|ctx, p| async move {
        Ok(MonitorListResult {
            items: list_items(&ctx.core, &p.workspace_id).await?,
        })
    });

    // 모니터 탭을 연 화면이 하나라도 있는 동안만 갱신 명령을 돌린다(watch.rs).
    let table: watch::Table = Default::default();
    let t = table.clone();
    r.handle::<methods::MonitorOpen, _, _>(move |ctx, p| {
        let t = t.clone();
        async move {
            let Some(host) = ctx.conn.host_id.clone() else {
                return Err(CoreError::invalid("화면 연결만 모니터 탭을 연다"));
            };
            require_workspace(&ctx.core, &p.workspace_id)?;
            let weak = ctx.core.downgrade();
            // 이미 끊긴 화면이면 등록하지 않는다(끊김 처리가 이 등록 뒤에 와야 치운다).
            ctx.core.if_host_alive(&host, || {
                t.lock()
                    .expect("watchers")
                    .open(&weak, host.clone(), p.workspace_id.clone())
            });
            Ok(Empty {})
        }
    });
    let t = table.clone();
    r.handle::<methods::MonitorClose, _, _>(move |ctx, p| {
        let t = t.clone();
        async move {
            if let Some(host) = &ctx.conn.host_id {
                t.lock().expect("watchers").close(host, &p.workspace_id);
            }
            Ok(Empty {})
        }
    });
    let t = table.clone();
    r.on_host_detached(move |_core, host| {
        let t = t.clone();
        async move { t.lock().expect("watchers").detach(&host) }
    });
    r.on_shutdown(move |_core, _reason| {
        let t = table.clone();
        async move { t.lock().expect("watchers").stop_all() }
    });
}
