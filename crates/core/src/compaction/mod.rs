//! 턴 압축, 컨텍스트 조회와 초기화(spec/03 8절).

mod journal;

use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

use serde::Deserialize;

use crate::contracts::CompactionTrigger;
use crate::core::Core;
use crate::error::{CoreError, ErrorKind};
use crate::fsutil::{iso_from, now_iso};
use crate::harness::Harness;
use crate::ir;
use crate::paths::Paths;
use crate::protocol::{
    ContextGetResult, ContextRefineResult, Empty, Event, IrSnapshotEntry, IrSource, NoticeKind,
    RefineOutcome, Text, WorkspaceRef, methods,
};
use crate::refine::{self, Dispatch, Headless, Runner};
use crate::registry::Registry;
use crate::settings::RefinePolicy;
use crate::turns;
use crate::types::{Ir, TurnRecord};
use crate::workspace_id::is_safe_segment;
use crate::workspace_store;

use journal::Files;

const KEEP_RECENT: usize = 3;
const TRIGGER_BYTES: u64 = 192 * 1024;
const TRIGGER_TURNS: usize = 6;

/// Running jobs, each with whether an automatic check was refused while it ran.
static IN_FLIGHT: LazyLock<Mutex<HashMap<PathBuf, bool>>> = LazyLock::new(Mutex::default);

struct Job(PathBuf);

impl Job {
    fn claim(paths: &Paths, ws: &str) -> Result<Self, CoreError> {
        Self::claim_inner(paths, ws, false)
    }

    /// For automatic checks: a refusal by a running job is remembered on that job.
    fn claim_for_check(paths: &Paths, ws: &str) -> Result<Self, CoreError> {
        Self::claim_inner(paths, ws, true)
    }

    fn claim_inner(paths: &Paths, ws: &str, note_refusal: bool) -> Result<Self, CoreError> {
        let path = paths.compaction_json(ws);
        let mut running = IN_FLIGHT.lock().expect("compaction jobs");
        if let Some(refused) = running.get_mut(&path) {
            *refused |= note_refusal;
            return Err(busy());
        }
        if journal_exists(&path) {
            return Err(busy());
        }
        running.insert(path.clone(), false);
        Ok(Self(path))
    }

    fn refused_check(&self) -> bool {
        IN_FLIGHT.lock().expect("compaction jobs")[&self.0]
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        IN_FLIGHT.lock().expect("compaction jobs").remove(&self.0);
    }
}

fn journal_exists(path: &Path) -> bool {
    // Unreadable journals also prevent rotation/reset until recovery can inspect them.
    !matches!(path.symlink_metadata(), Err(err) if err.kind() == io::ErrorKind::NotFound)
}

/// Call inside the workspace lane, immediately before deciding whether to rotate.
pub fn in_progress(paths: &Paths, ws: &str) -> bool {
    let path = paths.compaction_json(ws);
    let running = IN_FLIGHT.lock().expect("compaction jobs");
    running.contains_key(&path) || journal_exists(&path)
}

/// A journal with no running job is a commit that stopped after its commit point (the apply failed). Finish it
/// before anyone claims, or every refine, reset and rotation would stay busy until the next start.
/// Call inside the workspace lane. Returns whether a stale journal was completed.
fn heal_stale_journal(core: &Core, ws: &str) -> bool {
    let path = core.paths().compaction_json(ws);
    if core.is_closing()
        || core.readonly_reason().is_some()
        || IN_FLIGHT
            .lock()
            .expect("compaction jobs")
            .contains_key(&path)
        || !journal_exists(&path)
    {
        return false;
    }
    match Files::new(core.paths(), ws).recover() {
        Ok(done) => {
            if done {
                changed(core, ws);
            }
            done
        }
        Err(err) => {
            tracing::warn!(workspace = %ws, %err, "남은 압축 저널을 마치지 못했다");
            false
        }
    }
}

fn is_stale_journal(paths: &Paths, ws: &str) -> bool {
    let path = paths.compaction_json(ws);
    !IN_FLIGHT
        .lock()
        .expect("compaction jobs")
        .contains_key(&path)
        && journal_exists(&path)
}

fn busy() -> CoreError {
    CoreError::busy("요약이 진행 중입니다. 잠시 뒤 다시 시도하세요.").with_text("refine.busy", [])
}

fn require_workspace(paths: &Paths, ws: &str) -> Result<(), CoreError> {
    if !is_safe_segment(ws) {
        return Err(CoreError::invalid("워크스페이스 ID가 잘못됐다"));
    }
    if !workspace_store::exists(paths, ws) {
        return Err(CoreError::not_found("워크스페이스를 찾을 수 없다")
            .with_text("workspace.not-found", []));
    }
    Ok(())
}

fn changed(core: &Core, ws: &str) {
    core.emit_to_workspace_hosts(
        ws,
        Event::ContextChanged(WorkspaceRef {
            workspace_id: ws.into(),
        }),
    );
}

pub async fn recover(core: &Core) -> Result<(), CoreError> {
    let entries = match fs::read_dir(core.paths().workspaces_dir()) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let Some(ws) = entry
            .file_name()
            .into_string()
            .ok()
            .filter(|s| is_safe_segment(s))
        else {
            continue;
        };
        core.queues()
            .workspace(&ws)
            .run(|| async {
                if Files::new(core.paths(), &ws).recover()? {
                    changed(core, &ws);
                }
                Ok::<(), CoreError>(())
            })
            .await??;
    }
    Ok(())
}

pub fn register(r: &mut Registry) {
    let scheduler = Arc::new(Scheduler {
        runner: Arc::new(Headless::default()),
    });
    r.provide_compaction_trigger(scheduler.clone());
    r.handle::<methods::ContextGet, _, _>(|ctx, p| async move {
        get_context(&ctx.core, &p.workspace_id).await
    });
    r.handle::<methods::ContextReset, _, _>(|ctx, p| async move {
        reset(&ctx.core, &p.workspace_id).await?;
        Ok(Empty {})
    });
    r.handle::<methods::ContextRefine, _, _>(move |ctx, p| {
        let scheduler = scheduler.clone();
        async move {
            require_workspace(ctx.core.paths(), &p.workspace_id)?;
            let core = &ctx.core;
            let ws = &p.workspace_id;
            let job = core
                .queues()
                .workspace(ws)
                .run(|| async {
                    heal_stale_journal(core, ws);
                    Job::claim(core.paths(), ws)
                })
                .await??;
            scheduler
                .run(&ctx.core, &p.workspace_id, Mode::Manual, job)
                .await
        }
    });
}

struct Scheduler {
    runner: Arc<dyn Runner>,
}

#[derive(Clone, Copy)]
enum Mode {
    Automatic,
    Manual,
}

impl CompactionTrigger for Scheduler {
    fn check(&self, core: Core, ws: String) {
        if !is_safe_segment(&ws) || core.is_closing() || core.readonly_reason().is_some() {
            return;
        }
        // 남은 저널은 자동 정제가 꺼져 있어도 마친다. 안 마치면 도는 작업이 없는데도 회전이 다음 시작까지 막힌다.
        if is_stale_journal(core.paths(), &ws) {
            let scheduler = Self {
                runner: self.runner.clone(),
            };
            tokio::spawn(async move {
                // 복구와 작업 등록을 한 줄 안에서 한다. 줄을 놓은 틈에 회전이 끼면 압축이 읽을 턴이 먼저 archive로 간다.
                let job = core
                    .queues()
                    .workspace(&ws)
                    .run(|| async {
                        heal_stale_journal(&core, &ws);
                        automatic_allowed(&core)
                            .then(|| Job::claim_for_check(core.paths(), &ws).ok())
                            .flatten()
                    })
                    .await;
                if let Ok(Some(job)) = job {
                    scheduler.spawn_automatic(core, ws, job);
                }
            });
            return;
        }
        if !automatic_allowed(&core) {
            return;
        }
        // Publish the claim before spawning, so the caller's following rotation
        // cannot overtake the background read of turns.jsonl.
        let Ok(job) = Job::claim_for_check(core.paths(), &ws) else {
            return;
        };
        Self {
            runner: self.runner.clone(),
        }
        .spawn_automatic(core, ws, job);
    }
}

/// 자동 압축을 돌려도 되는 상태인가: 자동 정제가 켜져 있고 닫히는 중도 읽기 전용도 아니다.
fn automatic_allowed(core: &Core) -> bool {
    core.settings().refine_policy != RefinePolicy::Off
        && !core.is_closing()
        && core.readonly_reason().is_none()
}

impl Scheduler {
    fn spawn_automatic(self, core: Core, ws: String, job: Job) {
        // No OpGuard here: refining waits on an external CLI for minutes per
        // batch, and shutdown must not wait for it. The commit takes its own guard.
        tokio::spawn(async move {
            match self.run(&core, &ws, Mode::Automatic, job).await {
                Err(err) if err.kind == ErrorKind::Closing => {}
                Err(err) => tracing::warn!(workspace = %ws, %err, "자동 압축 실패"),
                Ok(_) => {}
            }
        });
    }
}

struct Input {
    processed: Vec<TurnRecord>,
    prompt: String,
    previous: Option<Ir>,
    path: String,
    trigger: Harness,
    opencode_session: Option<String>,
}

impl Scheduler {
    async fn run(
        &self,
        core: &Core,
        ws: &str,
        mode: Mode,
        job: Job,
    ) -> Result<ContextRefineResult, CoreError> {
        let mut job = Some(job);
        let outcome = self.batches(core, ws, mode, &mut job).await;
        let refused = finish(core, ws, job).await;
        // After a manual run, look at the automatic trigger again when a check was
        // refused meanwhile, or after success: one manual batch (64KB) can leave turns
        // over the trigger. A failure without refusals would just repeat itself on the
        // same turns. A failed automatic run does not re-arm itself; the next turn does.
        let succeeded = matches!(&outcome, Ok(r) if r.outcome == RefineOutcome::Success);
        if matches!(mode, Mode::Manual) && (succeeded || refused) {
            self.check(core.clone(), ws.into());
        }
        outcome
    }

    async fn batches(
        &self,
        core: &Core,
        ws: &str,
        mode: Mode,
        job: &mut Option<Job>,
    ) -> Result<ContextRefineResult, CoreError> {
        let files = Files::new(core.paths(), ws);
        let lane = core.queues().workspace(ws);
        let mut final_result = refine::result(RefineOutcome::Empty, None);
        loop {
            if core.is_closing() {
                return Err(CoreError::closing());
            }
            require_writable(core)?;
            let settings = core.settings();
            if settings.refine_policy == RefinePolicy::Off {
                return Ok(refine::result(RefineOutcome::Off, None));
            }
            let input = lane
                .run(|| async {
                    let input = prepare(core.paths(), ws, &files, mode)?;
                    // Release the claim before a new append can follow an empty check.
                    if input.is_none() {
                        drop(job.take());
                    }
                    Ok::<_, CoreError>(input)
                })
                .await??;
            let Some(input) = input else {
                return Ok(final_result);
            };
            let (result, body) = refine::dispatch(
                &*self.runner,
                Dispatch {
                    core,
                    workspace: ws,
                    cwd: Path::new(&input.path),
                    prompt: &input.prompt,
                    settings: &settings,
                    trigger: input.trigger,
                    opencode_session: input.opencode_session.as_deref(),
                },
            )
            .await;
            let Some(body) = body else {
                if core.is_closing() {
                    return Err(CoreError::closing());
                }
                return Ok(result);
            };

            let now = SystemTime::now();
            let next = body.assemble(
                ws,
                &input.path,
                input.trigger,
                input.previous.as_ref(),
                &iso_from(now),
            );
            let commit = lane
                .run(|| async {
                    // Shutdown waits for this guard, so a started commit finishes; once
                    // closing, the turns stay and the next start refines them again.
                    let _op = core.begin_op(true)?;
                    require_workspace(core.paths(), ws)?;
                    files.clean_uncommitted()?;
                    files.commit(
                        &next,
                        input.previous.as_ref(),
                        &input.processed,
                        now,
                        settings.memory_max_archive_snapshots as usize,
                    )?;
                    changed(core, ws);
                    Ok::<(), CoreError>(())
                })
                .await?;
            if let Err(err) = commit {
                if err.kind == ErrorKind::Closing {
                    return Err(err);
                }
                refine::notify(
                    core,
                    ws,
                    NoticeKind::RefineFailed,
                    result.harness,
                    format!("요약 저장에 실패했습니다. {err}"),
                    Text::new("refine.save-failed", []),
                );
                return Err(err);
            }
            final_result = result;
            if matches!(mode, Mode::Manual) {
                return Ok(final_result);
            }
        }
    }
}

/// Releases the claim and, in the same lane run, does the rotation that turn appends
/// skipped while the job ran (spec/03 8.1). Runs however the job ended. Returns whether
/// an automatic check was refused while the job ran.
async fn finish(core: &Core, ws: &str, job: Option<Job>) -> bool {
    let files = Files::new(core.paths(), ws);
    let ended = core
        .queues()
        .workspace(ws)
        .run(|| async move {
            let refused = job.as_ref().is_some_and(Job::refused_check);
            drop(job);
            // Shutdown waits for this guard. While closing (or read-only) nothing rotates:
            // turns kept by a skipped commit stay for the next start to refine.
            let Ok(_op) = core.begin_op(true) else {
                return (refused, Ok(None));
            };
            heal_stale_journal(core, ws);
            if in_progress(core.paths(), ws) {
                return (refused, Ok(None));
            }
            let rotated = turns::rotate_if_needed(&files.turns, &files.archive, SystemTime::now());
            (refused, rotated)
        })
        .await;
    let (refused, rotated) = match ended {
        Ok(ended) => ended,
        Err(err) => {
            tracing::warn!(workspace = %ws, %err, "회전 줄을 잡지 못했다");
            return false;
        }
    };
    match rotated {
        Ok(Some(to)) => tracing::info!("turns.jsonl 회전 → {}", to.display()),
        Ok(None) => {}
        Err(err) => tracing::warn!(workspace = %ws, %err, "turns.jsonl 회전 실패"),
    }
    refused
}

fn require_writable(core: &Core) -> Result<(), CoreError> {
    if let Some(reason) = core.readonly_reason() {
        return Err(CoreError::failed(reason));
    }
    Ok(())
}

fn should_compact(records: &[TurnRecord]) -> bool {
    records.len() > KEEP_RECENT
        && (records.len() >= TRIGGER_TURNS
            || records
                .iter()
                .map(|t| t.user.len() as u64 + t.assistant_body.len() as u64)
                .sum::<u64>()
                >= TRIGGER_BYTES)
}

fn prepare(paths: &Paths, ws: &str, files: &Files, mode: Mode) -> Result<Option<Input>, CoreError> {
    require_workspace(paths, ws)?;
    let records = turns::read_all(&files.turns)?;
    if records.is_empty() || (matches!(mode, Mode::Automatic) && !should_compact(&records)) {
        return Ok(None);
    }
    let workspace = workspace_store::read_workspace(paths, ws, &now_iso())?;
    let path = workspace
        .workspace_path()
        .filter(|p| Path::new(p).is_absolute())
        .ok_or_else(|| {
            CoreError::failed("워크스페이스 절대 경로를 찾을 수 없다")
                .with_text("workspace.not-found", [])
        })?;
    let previous = ir::read(&files.current)?;
    let trigger = match mode {
        Mode::Automatic => records.last().expect("turns checked above").model,
        Mode::Manual => previous
            .as_ref()
            .map_or(Harness::Claude, |ir| ir.meta.last_model),
    };
    let opencode_session = records
        .iter()
        .rev()
        .find(|t| trigger == Harness::Opencode && t.model == trigger)
        .and_then(|t| {
            workspace
                .sessions()
                .into_iter()
                .find(|m| m.session_id == t.session_id)
        })
        .and_then(|m| m.model_session_id);
    let processed = ir::batch(&records[..records.len().saturating_sub(KEEP_RECENT)]);
    let for_prompt = if processed.is_empty() {
        ir::batch(&records)
    } else {
        processed
    };
    let prompt = ir::prompt(path, for_prompt, previous.as_ref());
    Ok(Some(Input {
        processed: processed.to_vec(),
        prompt,
        previous,
        path: path.into(),
        trigger,
        opencode_session,
    }))
}

pub async fn get_context(core: &Core, ws: &str) -> Result<ContextGetResult, CoreError> {
    core.queues()
        .workspace(ws)
        .run(|| async {
            require_workspace(core.paths(), ws)?;
            let files = Files::new(core.paths(), ws);
            let mut records = turns::read_all(&files.turns)?;
            records.reverse();
            let snapshots: Vec<_> = turns::list_snapshots(&files.archive)
                .into_iter()
                .filter_map(read_snapshot)
                .collect();
            let (ir, ir_source) = match ir::read(&files.current)? {
                Some(ir) => (Some(ir), IrSource::Current),
                None => match snapshots.first() {
                    Some(snapshot) => (Some(snapshot.ir.clone()), IrSource::Snapshot),
                    None => (None, IrSource::None),
                },
            };
            Ok(ContextGetResult {
                ir,
                ir_source,
                turns: records,
                snapshots,
                hooks: crate::install::hook_issues(core),
            })
        })
        .await?
}

fn read_snapshot(path: PathBuf) -> Option<IrSnapshotEntry> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Header {
        #[serde(rename = "type")]
        kind: String,
        archived_at: String,
        ir: Ir,
    }

    let mut lines = BufReader::new(fs::File::open(&path).ok()?).lines();
    let header: Header = serde_json::from_str(&lines.next()?.ok()?).ok()?;
    if header.kind != "ir_snapshot" {
        return None;
    }
    let mut count = 0u32;
    for line in lines {
        if serde_json::from_str::<TurnRecord>(&line.ok()?).is_ok() {
            count = count.saturating_add(1);
        }
    }
    Some(IrSnapshotEntry {
        name: path.file_name()?.to_str()?.into(),
        archived_at: header.archived_at,
        ir: header.ir,
        turn_count: count,
    })
}

async fn reset(core: &Core, ws: &str) -> Result<(), CoreError> {
    require_workspace(core.paths(), ws)?;
    core.queues()
        .workspace(ws)
        .run(|| async {
            require_writable(core)?;
            require_workspace(core.paths(), ws)?;
            heal_stale_journal(core, ws);
            let _job = Job::claim(core.paths(), ws)?;
            Files::new(core.paths(), ws).reset()?;
            changed(core, ws);
            Ok(())
        })
        .await?
}

#[cfg(test)]
mod tests;
