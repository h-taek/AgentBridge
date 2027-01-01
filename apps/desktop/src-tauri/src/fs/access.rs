//! 경로 판정. 경로 제한은 없다 — 앱 화면은 로컬 앱의 일부다(spec/03 14절). 여기서는 경로 모양(절대 경로, `.`·`..` 없음)을 보고
//! 동작할 실제 자리를 정한다. 파일 읽기·쓰기와 목록은 링크를 따라간 자리에서, 항목 자체를 다루는 동작(만들기·이름 바꾸기·
//! 휴지통·Finder에 표시)은 마지막 이름의 링크를 따라가지 않은 자리에서 한다 — 링크 자신을 옮기거나 지운다. 끊어진 링크는
//! 가리키는 대상 경로를 따라간다. 워크스페이스 뿌리(`fs_watch_set`)는 감시 대상과 이름 찾기 범위이고, 뿌리 자체와 뿌리를 품은
//! 폴더는 옮기거나 휴지통에 넣지 못한다.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf, Prefix};

use ergane_platform::{fs::stat, path};
use serde_json::json;

use crate::error::{AppError, AppResult, INVALID, OUTSIDE_ROOT, UNAVAILABLE};
use crate::platform::fs::join;

/// 뿌리 하나. `given`은 화면이 알린 경로, `real`은 링크를 푼 경로다(감시 알림은 실제 경로로 온다).
#[derive(Clone, Debug, PartialEq)]
pub struct Root {
    pub given: PathBuf,
    pub real: PathBuf,
}

impl Root {
    /// 등록 때 실제 폴더로 풀리는 뿌리만 만든다. 풀리지 않는 경로(아직 없음 등)는 다시 알릴 때까지 뿌리로 쓰지 않는다 — 적힌
    /// 그대로 쓰면 그 뒤 그 자리에 생긴 링크를 따라 뿌리 밖을 걷는다.
    pub fn new(given: PathBuf) -> Option<Self> {
        let real = path::real(&given).ok()?;
        real.is_dir().then_some(Self { given, real })
    }

    /// 실제 경로(`real` 아래)를 화면이 아는 경로(`given` 아래)로 옮긴다.
    pub fn to_given(&self, real: &Path) -> Option<PathBuf> {
        let rest = real.strip_prefix(&self.real).ok()?;
        if rest.as_os_str().is_empty() {
            return Some(self.given.clone());
        }
        Some(join(&self.given, rest))
    }
}

/// 워크스페이스 하나가 알린 것.
#[derive(Clone, Default)]
pub struct Workspace {
    pub roots: Vec<Root>,
    /// 뿌리 밖에서 섹션에 넣은 파일과 폴더. 아직 없는 것도 있다. 감시와 이름 찾기에 들지만 뿌리와 달리 옮기고 지울 수 있다.
    pub items: Vec<PathBuf>,
    /// 작업 공간 구성 파일(`layout.json`). 감시만 한다.
    pub layout: Option<PathBuf>,
}

/// 동작마다 실제 자리를 정하는 방식이 다르다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// 폴더 목록.
    List,
    /// 파일 읽기·쓰기.
    File,
    /// 항목 만들기·이름 바꾸기·휴지통.
    Entry,
    /// Finder에 표시.
    Reveal,
}

#[derive(Default)]
pub struct Access {
    workspaces: HashMap<String, Workspace>,
    /// core 설정 파일(`<core 루트>/settings.json`).
    settings: Option<PathBuf>,
    /// 메인 문서 세대. 새 문서를 불러올 때마다 는다.
    generation: u64,
}

/// VS Code 기본 `files.exclude`. 트리·찾기·감시 모두 뺀다(spec/02 6.4절).
pub const EXCLUDED: [&str; 6] = [".git", ".svn", ".hg", "CVS", ".DS_Store", "Thumbs.db"];

pub fn is_excluded_name(name: &std::ffi::OsStr) -> bool {
    EXCLUDED.iter().any(|x| name == *x)
}

/// 경로의 어느 마디가 빼는 이름이면 참.
pub fn has_excluded(path: &Path) -> bool {
    path.components()
        .any(|c| matches!(c, Component::Normal(n) if is_excluded_name(n)))
}

/// 알리지 않은 워크스페이스(이름 찾기).
pub fn outside(path: &Path) -> AppError {
    AppError::new(
        OUTSIDE_ROOT,
        format!("알리지 않은 워크스페이스다: {}", path.display()),
    )
}

/// 절대 경로이고 `.`·`..` 마디가 없어야 한다. Windows는 드라이브(`C:/`)와 네트워크(`//서버/공유`) 경로만 받는다.
pub fn check_shape(path: &Path) -> AppResult<()> {
    let ok = path.is_absolute()
        && path.components().all(|c| match c {
            Component::RootDir | Component::Normal(_) => true,
            Component::Prefix(p) => matches!(p.kind(), Prefix::Disk(_) | Prefix::UNC(..)),
            _ => false,
        });
    if ok {
        Ok(())
    } else {
        Err(AppError::invalid(format!(
            "절대 경로가 아니거나 '.'·'..'가 들어 있다: {}",
            path.display()
        )))
    }
}

/// 링크를 따라갈 수 있는 최대 횟수(macOS `MAXSYMLINKS`).
const MAX_HOPS: u32 = 32;

/// 링크를 끝까지 따라간 자리. 없는 마디부터는 이름을 그대로 붙인다. 끊어진 링크는 그 대상 경로를 따라간다.
fn follow(path: &Path, hops: u32) -> std::io::Result<PathBuf> {
    match path::real(path) {
        Ok(p) => Ok(p),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                return Err(e);
            };
            let is_link = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
            if !is_link {
                return Ok(follow(parent, hops)?.join(name));
            }
            if hops >= MAX_HOPS {
                return Err(crate::platform::fs::link_loop());
            }
            // 상대 대상은 링크가 있는 폴더 기준이고, 절대 대상이면 join이 그것으로 바꾼다.
            follow(&parent.join(std::fs::read_link(path)?), hops + 1)
        }
        Err(e) => Err(e),
    }
}

/// 항목 자신의 실제 자리: 있으면 부모의 링크만 풀고 마지막 이름은 그대로, 없으면 링크를 따라간 자리와 같다.
pub fn resolve_entry(path: &Path) -> std::io::Result<PathBuf> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => {
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                return Ok(path.to_path_buf());
            };
            Ok(follow(parent, 0)?.join(name))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => follow(path, 0),
        Err(e) => Err(e),
    }
}

impl Access {
    pub fn set_settings(&mut self, path: Option<PathBuf>) {
        self.settings = path;
    }

    pub fn settings(&self) -> Option<&Path> {
        self.settings.as_deref()
    }

    /// 워크스페이스의 뿌리와 뿌리 밖 항목, 구성 파일을 바꾼다. 뿌리가 빈 목록이면 그 워크스페이스를 뺀다.
    pub fn set_workspace(
        &mut self,
        workspace: &str,
        roots: Vec<PathBuf>,
        items: Vec<PathBuf>,
        layout: Option<PathBuf>,
    ) -> AppResult<()> {
        for p in roots.iter().chain(&items).chain(&layout) {
            check_shape(p)?;
        }
        if roots.is_empty() {
            self.workspaces.remove(workspace);
        } else {
            self.workspaces.insert(
                workspace.to_string(),
                Workspace {
                    roots: roots.into_iter().filter_map(Root::new).collect(),
                    items,
                    layout,
                },
            );
        }
        Ok(())
    }

    /// 메인 문서가 새로 불러와지면 앞 문서가 알린 것을 모두 지우고 세대를 올린다(새 문서가 다시 알린다).
    pub fn clear(&mut self) {
        self.workspaces.clear();
        self.generation += 1;
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// 지난 세대(앞 문서)의 요청이면 거절한다.
    pub fn check_generation(&self, generation: u64) -> AppResult<()> {
        if generation == self.generation {
            return Ok(());
        }
        Err(AppError::new(
            UNAVAILABLE,
            format!(
                "지난 문서의 요청이다(세대 {generation}, 지금 {})",
                self.generation
            ),
        )
        .with_data(json!({ "reason": "generation" })))
    }

    pub fn workspace(&self, workspace: &str) -> AppResult<Workspace> {
        self.workspaces
            .get(workspace)
            .cloned()
            .ok_or_else(|| outside(Path::new(workspace)))
    }

    pub fn all_workspaces(&self) -> impl Iterator<Item = (&String, &Workspace)> {
        self.workspaces.iter()
    }

    fn work_roots(&self) -> Vec<&Root> {
        self.workspaces.values().flat_map(|w| &w.roots).collect()
    }

    /// core 홈: 설정 파일이 든 폴더(`~/ergane`).
    fn core_home(&self) -> Option<Root> {
        let home = self.settings.as_deref()?.parent()?;
        Root::new(home.to_path_buf())
    }

    /// 기억 폴더처럼 core 홈 아래의 폴더가 아직 만들어지지 않았으면 있는 가장 가까운 위 폴더를 돌려준다(Finder로 여는 대상).
    /// 이미 있거나 core 홈 밖이면 `None`이다.
    pub fn nearest_existing_in_core_home(&self, path: &Path) -> Option<PathBuf> {
        let home = self.core_home()?;
        let inside = path.starts_with(&home.given) || path.starts_with(&home.real);
        if !inside || std::fs::symlink_metadata(path).is_ok() {
            return None;
        }
        path.ancestors()
            .skip(1)
            .take_while(|a| a.starts_with(&home.given) || a.starts_with(&home.real))
            .find(|a| std::fs::symlink_metadata(a).is_ok())
            .map(Path::to_path_buf)
    }

    /// `path`를 `op`로 다룰 실제 자리를 돌려준다.
    pub fn check(&self, path: &Path, op: Op) -> AppResult<PathBuf> {
        check_shape(path)?;
        Ok(match op {
            Op::List => path::real(path)?,
            Op::File => follow(path, 0)?,
            Op::Entry | Op::Reveal => resolve_entry(path)?,
        })
    }

    /// 뿌리 자체이거나 등록한 뿌리를 품은 폴더인지(옮기거나 휴지통에 넣으면 뿌리가 사라진다). 경로 글자가 아니라 디스크의
    /// 식별자로 본다. `real`은 마지막 이름의 링크를 따라가지 않은 자리다(링크 자신은 뿌리가 아니다).
    pub fn reject_root(&self, real: &Path) -> AppResult<()> {
        let Ok(meta) = std::fs::symlink_metadata(real) else {
            return Ok(());
        };
        if !meta.is_dir() {
            return Ok(());
        }
        let id = stat(real)?.id;
        let holds = self.work_roots().iter().any(|r| {
            r.real
                .ancestors()
                .any(|a| stat(a).is_ok_and(|s| s.id == id))
        });
        if holds {
            return Err(AppError::new(
                INVALID,
                format!(
                    "작업 공간 뿌리이거나 뿌리를 품은 폴더다: {}",
                    real.display()
                ),
            )
            .with_data(json!({ "reason": "root" })));
        }
        Ok(())
    }
}
