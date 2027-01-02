use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::fsutil::{atomic_write, iso_from};
use crate::ir;
use crate::paths::Paths;
use crate::turns;
use crate::types::{Ir, TurnRecord};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Journal {
    processed_turn_ids: HashSet<String>,
    snapshot: Option<String>,
}

pub(super) struct Files {
    pub current: PathBuf,
    pub turns: PathBuf,
    pub archive: PathBuf,
    pub journal: PathBuf,
    next: PathBuf,
}

impl Files {
    pub(super) fn new(paths: &Paths, ws: &str) -> Self {
        let current = paths.ir_json(ws);
        Self {
            next: current.with_file_name("ir.json.next"),
            current,
            turns: paths.turns_jsonl(ws),
            archive: paths.archive_dir(ws),
            journal: paths.compaction_json(ws),
        }
    }

    pub(super) fn commit(
        &self,
        new: &Ir,
        previous: Option<&Ir>,
        processed: &[TurnRecord],
        now: SystemTime,
        keep: usize,
    ) -> Result<(), CoreError> {
        ir::write(&self.next, new)?;
        let snapshot = previous
            .filter(|_| !processed.is_empty())
            .map(|previous| self.stage(previous, processed, now))
            .transpose()?;
        let adds_snapshot = snapshot.is_some();
        let journal = Journal {
            processed_turn_ids: processed.iter().map(|turn| turn.id.clone()).collect(),
            snapshot,
        };
        atomic_write(&self.journal, &serde_json::to_vec(&journal)?)?;
        self.apply(journal)?;
        // Retention runs only when this commit added a snapshot (spec/03 8.4 step 5). Startup recovery and journal healing never delete snapshots.
        if adds_snapshot {
            turns::prune_snapshots(&self.archive, keep);
        }
        Ok(())
    }

    fn stage(
        &self,
        previous: &Ir,
        processed: &[TurnRecord],
        now: SystemTime,
    ) -> Result<String, CoreError> {
        // Names have millisecond resolution. Avoid replacing an earlier snapshot
        // when several batches finish in the same millisecond.
        let mut timestamp = now;
        loop {
            let name = turns::snapshot_name(timestamp);
            if !self.archive.join(&name).try_exists()? {
                let staging = format!("{name}.staging");
                atomic_write(
                    &self.archive.join(&staging),
                    &turns::snapshot_bytes(&iso_from(now), previous, processed),
                )?;
                return Ok(staging);
            }
            timestamp += Duration::from_millis(1);
        }
    }

    fn apply(&self, journal: Journal) -> Result<(), CoreError> {
        let snapshot = journal
            .snapshot
            .as_deref()
            .map(|staging| {
                let name = snapshot_name(staging)
                    .ok_or_else(|| CoreError::failed("압축 저널의 스냅샷 이름이 잘못됐다"))?;
                let staged = self.archive.join(staging);
                let final_path = self.archive.join(name);
                if !staged.try_exists()? && !final_path.try_exists()? {
                    return Err(CoreError::failed("압축 저널의 스냅샷을 찾을 수 없다"));
                }
                Ok((staged, final_path))
            })
            .transpose()?;

        rename_pending(&self.next, &self.current)?;
        if !journal.processed_turn_ids.is_empty()
            && !turns::read_ids(&self.turns)?.is_disjoint(&journal.processed_turn_ids)
        {
            turns::drop_ids(&self.turns, &journal.processed_turn_ids)?;
        }
        if let Some((staged, final_path)) = snapshot {
            rename_pending(&staged, &final_path)?;
        }
        fs::remove_file(&self.journal)?;
        Ok(())
    }

    /// Returns true if a committed transaction was completed.
    pub(super) fn recover(&self) -> Result<bool, CoreError> {
        let completed = match fs::read(&self.journal) {
            Ok(bytes) => {
                self.apply(serde_json::from_slice(&bytes)?)?;
                true
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => false,
            Err(err) => return Err(err.into()),
        };
        self.clean_uncommitted()?;
        Ok(completed)
    }

    pub(super) fn clean_uncommitted(&self) -> io::Result<()> {
        remove_if_present(&self.next)?;
        self.remove_archive_files(|name| snapshot_name(name).is_some())
    }

    pub(super) fn reset(&self) -> Result<(), CoreError> {
        atomic_write(&self.current, b"{}")?;
        turns::rewrite(&self.turns, &[])?;
        self.clean_uncommitted()?;
        self.remove_archive_files(|name| {
            (name.starts_with("compressed_") && name.ends_with(".jsonl"))
                || (name.starts_with("turns_") && name.ends_with(".jsonl.archive"))
        })?;
        Ok(())
    }

    fn remove_archive_files(&self, select: impl Fn(&str) -> bool) -> io::Result<()> {
        let entries = match fs::read_dir(&self.archive) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err),
        };
        for entry in entries {
            let entry = entry?;
            if entry.file_name().to_str().is_some_and(&select) {
                remove_if_present(&entry.path())?;
            }
        }
        Ok(())
    }
}

fn snapshot_name(staging: &str) -> Option<&str> {
    let name = staging.strip_suffix(".staging")?;
    (name.starts_with("compressed_") && name.ends_with(".jsonl") && !name.contains(['/', '\\']))
        .then_some(name)
}

fn rename_pending(from: &Path, to: &Path) -> io::Result<()> {
    if from.try_exists()? {
        ergane_platform::fs::replace(from, to)
    } else {
        fs::metadata(to).map(|_| ())
    }
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests;
