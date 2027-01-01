//! 두 글의 줄 비교(diff 탭과 편집기의 충돌 비교). 크기에 상한이 없다(spec/02 6.3절): 큰 글은 메모리에 올리지 않고 임시 파일을 매핑해 읽고,
//! 화면에는 바뀐 자리만 보낸다. 글은 화면이 보이는 줄만 물어 간다(`lines`).

use std::collections::HashMap;
use std::ops::{Deref, Range};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use imara_diff::{Algorithm, Diff as Engine, InternedInput};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{AppError, AppResult, NOT_FOUND};

/// 이보다 큰 글은 임시 파일에 두고 매핑한다.
pub const IN_MEMORY: u64 = 32 * 1024 * 1024;

/// 한쪽의 내용.
pub enum Content {
    Memory(Vec<u8>),
    /// 이름을 지운 임시 파일. 놓으면 자리가 비워진다.
    Disk(memmap2::Mmap),
}

impl Deref for Content {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Content::Memory(b) => b,
            Content::Disk(m) => m,
        }
    }
}

impl Content {
    /// 쓸 임시 파일(나만 읽는다). 다 쓰면 `spooled`에 넘긴다.
    pub fn temp() -> std::io::Result<(PathBuf, std::fs::File)> {
        let path =
            std::env::temp_dir().join(format!("ergane-diff-{}", ergane_platform::random::hex(8)?));
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        Ok((path, file))
    }

    /// 다 쓴 임시 파일을 매핑하고 이름을 지운다.
    pub fn spooled(path: &Path, written: AppResult<()>) -> AppResult<Self> {
        let file = written.and_then(|()| Ok(std::fs::File::open(path)?));
        let _ = std::fs::remove_file(path);
        let file = file?;
        if file.metadata()?.len() == 0 {
            return Ok(Content::Memory(Vec::new()));
        }
        // SAFETY: 이름을 지운 우리 파일이라 다른 곳에서 고치거나 줄이지 못한다.
        Ok(Content::Disk(unsafe { memmap2::Mmap::map(&file)? }))
    }

    /// 파일 하나. 비교하는 동안 바깥에서 고쳐도 흔들리지 않게 큰 파일은 복제해 읽는다(APFS는 내용을 다시 쓰지 않는다).
    pub fn of_file(path: &Path, size: u64) -> AppResult<Self> {
        if size <= IN_MEMORY {
            return Ok(Content::Memory(std::fs::read(path)?));
        }
        let to =
            std::env::temp_dir().join(format!("ergane-diff-{}", ergane_platform::random::hex(8)?));
        Self::spooled(&to, std::fs::copy(path, &to).map(drop).map_err(Into::into))
    }
}

/// 앞부분에 NUL이 있으면 이진 파일이다. git과 같다.
pub fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|b| *b == 0)
}

/// 한쪽의 글과 줄 자리. 줄은 줄바꿈까지 들어 있어, 마지막 줄바꿈이 있고 없음도 다른 줄이다.
struct Side {
    content: Content,
    /// 줄마다 시작하는 자리. 끝에 글의 끝이 하나 더 있다.
    starts: Vec<u64>,
}

impl Side {
    fn new(content: Content, lines: usize) -> Self {
        let mut starts = Vec::with_capacity(lines + 1);
        if !content.is_empty() {
            starts.push(0);
        }
        starts.extend(memchr::memchr_iter(b'\n', &content).map(|at| at as u64 + 1));
        if starts.last() != Some(&(content.len() as u64)) {
            starts.push(content.len() as u64);
        }
        Self { content, starts }
    }

    fn len(&self) -> usize {
        self.starts.len() - 1
    }

    fn line(&self, i: usize) -> &[u8] {
        &self.content[self.starts[i] as usize..self.starts[i + 1] as usize]
    }

    fn no_eol(&self) -> bool {
        self.content.last().is_some_and(|b| *b != b'\n')
    }

    /// 화면에 보이는 줄의 글(줄 끝의 CR · LF는 뺀다). `whole`이 아니면 `SHOWN`까지만 싣는다.
    fn shown(&self, i: usize, whole: bool) -> String {
        let line = self.line(i);
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let mut end = if whole {
            line.len()
        } else {
            line.len().min(SHOWN)
        };
        while end < line.len() && end > 0 && line[end] & 0xc0 == 0x80 {
            end -= 1;
        }
        let mut text = String::from_utf8_lossy(&line[..end]).into_owned();
        if end < line.len() {
            text.push('…');
        }
        text
    }
}

/// diff는 줄을 탭 폭에서 자르므로 한 줄에서 이만큼만 화면에 싣는다. 메모로 보내는 코드는 줄 전체다(`whole`).
const SHOWN: usize = 64 * 1024;

/// 바뀐 자리 하나: 옛 줄들을 새 줄들로 바꾼다. 어느 한쪽은 비어 있을 수 있다.
#[derive(Debug, Clone, PartialEq)]
struct Change {
    old: Range<usize>,
    new: Range<usize>,
}

fn changes(old: &Side, new: &Side) -> Vec<Change> {
    // 앞뒤로 같은 줄을 먼저 뗀다. 큰 파일의 한 군데를 고친 흔한 경우에 남는 것이 거의 없다.
    let most = old.len().min(new.len());
    let head = (0..most)
        .take_while(|&i| old.line(i) == new.line(i))
        .count();
    let tail = (0..most - head)
        .take_while(|&i| old.line(old.len() - 1 - i) == new.line(new.len() - 1 - i))
        .count();
    let (a, b) = (head..old.len() - tail, head..new.len() - tail);
    if a.is_empty() && b.is_empty() {
        return Vec::new();
    }
    // 라이브러리는 줄 번호를 i32로 센다. 그보다 많으면 통째로 바뀐 것으로 적는다(줄은 빠지지 않는다).
    if a.is_empty() || b.is_empty() || a.len().max(b.len()) >= i32::MAX as usize {
        return vec![Change { old: a, new: b }];
    }
    let mut input = InternedInput::default();
    input.reserve(a.len() as u32, b.len() as u32);
    input.update_before(a.map(|i| old.line(i)));
    input.update_after(b.map(|i| new.line(i)));
    let engine = Engine::compute(Algorithm::Histogram, &input);
    let shift = |r: Range<u32>| r.start as usize + head..r.end as usize + head;
    engine
        .hunks()
        .map(|h| Change {
            old: shift(h.before),
            new: shift(h.after),
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Which {
    Old,
    New,
}

/// 고른 줄의 표식: 줄의 종류 · 글과, 고른 쪽에서 바로 앞뒤 두 줄의 글.
#[derive(Debug, Deserialize)]
pub struct Mark {
    changed: bool,
    text: String,
    before: Vec<String>,
    after: Vec<String>,
}

/// 바뀐 줄 둘레로 화면이 쓰는 줄 수: 문맥 세 줄 + 표식의 이웃 두 줄.
const AROUND: usize = 5;
/// 바뀐 자리의 글이 이보다 적으면 답에 함께 싣는다.
const INLINE: usize = 2 * 1024 * 1024;

pub struct Compared {
    old: Side,
    new: Side,
    changes: Vec<Change>,
}

impl Compared {
    /// 두 쪽을 견준다. 줄이 너무 많아 남은 메모리로 셈할 수 없으면 `None`이다.
    pub fn new(old: Content, new: Content) -> Option<Self> {
        let count = |c: &Content| memchr::memchr_iter(b'\n', c).count() + 1;
        let (a, b) = (count(&old), count(&new));
        // 줄마다 자리 8바이트, 견주는 동안 번호 · 해시 표 · 목록으로 60바이트쯤.
        if !crate::fs::has_memory((a + b) as u64 * 72) {
            return None;
        }
        let (old, new) = (Side::new(old, a), Side::new(new, b));
        let changes = changes(&old, &new);
        Some(Self { old, new, changes })
    }

    /// 바뀐 자리를 `앞 자리와의 사이 줄 수, 뺀 줄 수, 더한 줄 수`의 되풀이로 적는다(푸는 쪽은 `src/tabs/diff/rows.ts`).
    pub fn script(&self) -> String {
        let mut out = String::new();
        let mut at = 0;
        for c in &self.changes {
            out.push_str(&format!(
                "{} {} {} ",
                c.old.start - at,
                c.old.len(),
                c.new.len()
            ));
            at = c.old.end;
        }
        out
    }

    fn side(&self, which: Which) -> &Side {
        match which {
            Which::Old => &self.old,
            Which::New => &self.new,
        }
    }

    /// 화면이 처음 그릴 때 쓰는 글: 뺀 줄은 옛 쪽, 나머지는 새 쪽. 많으면 `None`(화면이 보이는 만큼 묻는다).
    fn inline(&self) -> Option<Value> {
        let mut old: Vec<Range<usize>> = Vec::new();
        let mut new: Vec<Range<usize>> = Vec::new();
        let mut size = 0;
        for c in &self.changes {
            let around =
                c.new.start.saturating_sub(AROUND)..(c.new.end + AROUND).min(self.new.len());
            let from = new.last().map_or(0, |r| r.end).max(around.start);
            size += self.new.starts[around.end] - self.new.starts[from.min(around.end)];
            size += self.old.starts[c.old.end] - self.old.starts[c.old.start];
            // 잘라 보인 줄은 메모로 보낼 때 전체를 다시 물어야 한다.
            let long = |s: &Side, r: Range<usize>| r.into_iter().any(|i| s.line(i).len() > SHOWN);
            if size > INLINE as u64
                || long(&self.old, c.old.clone())
                || long(&self.new, around.clone())
            {
                return None;
            }
            match new.last_mut() {
                Some(last) if last.end >= around.start => last.end = last.end.max(around.end),
                _ => new.push(around),
            }
            old.push(c.old.clone());
        }
        let texts = |which, ranges: Vec<Range<usize>>| -> Vec<Value> {
            ranges
                .into_iter()
                .filter(|r| !r.is_empty())
                .map(|r| json!([r.start + 1, self.lines(which, r.start + 1, r.len(), false)]))
                .collect()
        };
        Some(json!({ "old": texts(Which::Old, old), "new": texts(Which::New, new) }))
    }

    /// `from`(1부터)에서 `count`줄의 글.
    pub fn lines(&self, which: Which, from: usize, count: usize, whole: bool) -> Vec<String> {
        let side = self.side(which);
        let from = from.max(1) - 1;
        (from..(from + count).min(side.len()))
            .map(|i| side.shown(i, whole))
            .collect()
    }

    /// 표식과 맞는 줄의 번호(1부터). 이웃까지 맞는 줄이 그 쪽 전체에서 정확히 하나일 때만이다.
    fn find(&self, which: Which, mark: &Mark) -> Option<usize> {
        let side = self.side(which);
        let mut changed = self.changes.iter().map(|c| match which {
            Which::Old => c.old.clone(),
            Which::New => c.new.clone(),
        });
        let mut next = changed.next();
        let near = |range: Range<usize>| range.map(|i| side.shown(i, false)).collect::<Vec<_>>();
        let first = mark.text.trim_end_matches('…').as_bytes();
        let mut hit = None;
        for i in 0..side.len() {
            while next.as_ref().is_some_and(|r| r.end <= i) {
                next = changed.next();
            }
            if next.as_ref().is_some_and(|r| r.contains(&i)) != mark.changed {
                continue;
            }
            // 글이 깨진 UTF-8이면 바이트가 다를 수 있어 그때만 글로 견준다.
            if !side.line(i).starts_with(first) && !mark.text.contains('\u{fffd}') {
                continue;
            }
            if side.shown(i, false) != mark.text
                || !near(i.saturating_sub(2)..i).ends_with(&mark.before)
                || !near(i + 1..(i + 3).min(side.len())).starts_with(&mark.after)
            {
                continue;
            }
            if hit.is_some() {
                return None;
            }
            hit = Some(i + 1);
        }
        hit
    }

    /// 화면에 보낼 답. 글을 다 실었으면 `inline`이 있고 다시 묻지 않는다.
    pub fn summary(&self, marks: Option<(Which, &[Mark])>) -> Value {
        let mut v = json!({
            "changes": self.script(),
            "old": { "lines": self.old.len(), "noEol": self.old.no_eol() },
            "new": { "lines": self.new.len(), "noEol": self.new.no_eol() },
            "texts": self.inline(),
        });
        if let Some((which, marks)) = marks {
            v["marks"] = marks.iter().map(|m| json!(self.find(which, m))).collect();
        }
        v
    }
}

/// 화면이 글을 물어 갈 수 있게 열어 둔 비교들.
#[derive(Default)]
pub struct Open {
    next: AtomicU64,
    held: Mutex<HashMap<u64, Arc<Compared>>>,
}

impl Open {
    fn held(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Arc<Compared>>> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn keep(&self, c: Compared) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        self.held().insert(id, Arc::new(c));
        id
    }

    pub fn get(&self, id: u64) -> AppResult<Arc<Compared>> {
        self.held()
            .get(&id)
            .cloned()
            .ok_or_else(|| AppError::new(NOT_FOUND, "닫힌 비교다"))
    }

    pub fn close(&self, id: u64) {
        self.held().remove(&id);
    }

    pub fn clear(&self) {
        self.held().clear();
    }
}

/// 다시 읽을 때 따라갈 줄(고른 범위의 두 끝).
#[derive(Debug, Deserialize)]
pub struct Follow {
    side: Which,
    marks: Vec<Mark>,
}

/// diff 탭이 여는 비교 하나의 재료. 두 쪽을 모으는 일은 git(`git::versions`)과 GitHub(`github::pr`)가 한다.
#[derive(Default)]
pub struct Versions {
    /// 저장소 맨 위 폴더(절대 경로). diff 메모가 워크스페이스 기준 경로를 셈할 때 쓴다.
    pub root: String,
    /// 두 쪽의 버전. 같으면 내용도 같다.
    pub stamp: String,
    /// 없는 쪽(새 파일의 옛 쪽, 지운 파일의 새 쪽)은 `None`이다.
    pub old: Option<Content>,
    pub new: Option<Content>,
    /// 화면이 아는 `stamp` 그대로다. 내용을 읽지 않았다.
    pub unchanged: bool,
    pub binary: bool,
    /// 큰 파일 확인 기준을 넘어 사용자의 확인을 기다린다.
    pub too_large: bool,
}

impl Open {
    /// 견주고 화면에 보낼 답을 만든다. 글을 답에 다 싣지 못하면 비교를 열어 두고 `id`를 준다.
    pub async fn answer(self: &Arc<Self>, v: Versions, follow: Option<Follow>) -> AppResult<Value> {
        let mut head = json!({ "root": v.root, "stamp": v.stamp });
        for (key, on) in [
            ("unchanged", v.unchanged),
            ("binary", v.binary),
            ("tooLarge", v.too_large),
        ] {
            if on {
                head[key] = json!(true);
                return Ok(head);
            }
        }
        let this = self.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let empty = || Content::Memory(Vec::new());
            let Some(c) = Compared::new(v.old.unwrap_or_else(empty), v.new.unwrap_or_else(empty))
            else {
                head["noMemory"] = json!(true);
                return Ok(head);
            };
            let mut body = c.summary(follow.as_ref().map(|f| (f.side, f.marks.as_slice())));
            if body["texts"].is_null() {
                body["id"] = json!(this.keep(c));
            }
            let (Some(body), Some(head)) = (body.as_object_mut(), head.as_object_mut()) else {
                unreachable!("둘 다 JSON 객체다")
            };
            body.append(head);
            Ok(Value::Object(std::mem::take(body)))
        })
        .await
        .map_err(|e| AppError::external(crate::error::IO, e.to_string()))?
    }
}

/// 두 쪽의 내용을 글로 읽은 것(git · GitHub 시험).
#[cfg(test)]
#[derive(Debug)]
pub struct Read {
    pub root: String,
    pub old: Option<String>,
    pub new: Option<String>,
    pub binary: bool,
    pub too_large: bool,
}

#[cfg(test)]
impl From<Versions> for Read {
    fn from(v: Versions) -> Self {
        let text = |c: Content| String::from_utf8_lossy(&c).into_owned();
        Read {
            root: v.root,
            old: v.old.map(text),
            new: v.new.map(text),
            binary: v.binary,
            too_large: v.too_large,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compared(old: &str, new: &str) -> Compared {
        let content = |s: &str| Content::Memory(s.as_bytes().to_vec());
        Compared::new(content(old), content(new)).unwrap()
    }

    /// 바뀐 자리대로 옛 글을 고치면 새 글이 된다.
    fn applied(c: &Compared) -> String {
        let mut out: Vec<u8> = Vec::new();
        let mut at = 0;
        for x in &c.changes {
            (at..x.old.start).for_each(|i| out.extend(c.old.line(i)));
            x.new.clone().for_each(|i| out.extend(c.new.line(i)));
            at = x.old.end;
        }
        (at..c.old.len()).for_each(|i| out.extend(c.old.line(i)));
        String::from_utf8(out).unwrap()
    }

    // 잡는 결함: 줄이 빠지거나 겹치고, 바뀌지 않은 줄까지 바뀐 것으로 적힌다. 줄 끝만 다른 변경(마지막 줄바꿈, CRLF)을 놓친다.
    #[test]
    fn changes_turn_the_old_text_into_the_new_one() {
        for (old, new, script) in [
            ("a\nb\nc\n", "a\nB\nc\n", "1 1 1 "),
            ("", "x\ny\n", "0 0 2 "),
            ("x\ny\n", "", "0 2 0 "),
            ("a\nb\n", "a\nb\n", ""),
            ("a", "a\n", "0 1 1 "),
            ("a\r\n", "a\n", "0 1 1 "),
            ("1\n2\n3\n4\n5\n", "0\n1\n2\n4\n5\n6", "0 0 1 2 1 0 2 0 1 "),
        ] {
            let c = compared(old, new);
            assert_eq!(applied(&c), new, "{old:?} → {new:?}");
            assert_eq!(c.script(), script, "{old:?} → {new:?}");
        }
    }

    // 잡는 결함: 같은 글이 여럿이거나 이웃이 달라졌는데 메모가 엉뚱한 줄로 옮겨 간다. 바뀌지 않은 줄과 바뀐 줄을 가리지 않는다.
    #[test]
    fn a_marked_line_is_followed_only_when_it_is_the_only_match() {
        let mark = |changed, text: &str, before: &[&str], after: &[&str]| Mark {
            changed,
            text: text.into(),
            before: before.iter().map(|s| (*s).into()).collect(),
            after: after.iter().map(|s| (*s).into()).collect(),
        };
        let c = compared("a\nb\nc\n", "top\na\nX\nc\nX\nc\n");
        let find = |m| c.find(Which::New, &m);
        assert_eq!(find(mark(true, "X", &["top", "a"], &["c", "X"])), Some(3));
        assert_eq!(find(mark(true, "X", &[], &["c"])), None);
        assert_eq!(find(mark(true, "X", &["other", "a"], &["c", "X"])), None);
        assert_eq!(find(mark(true, "a", &["top"], &[])), None);
        assert_eq!(find(mark(false, "a", &["top"], &[])), Some(2));
    }

    // 잡는 결함: 긴 줄을 글자 가운데서 잘라 깨진 글자가 보이거나, 메모로 보내는 코드까지 잘린다.
    #[test]
    fn a_very_long_line_is_cut_for_display_but_not_when_asked_whole() {
        let long = "가".repeat(SHOWN);
        let c = compared("", &format!("{long}\n"));
        let shown = &c.lines(Which::New, 1, 1, false)[0];
        assert!(shown.len() <= SHOWN + '…'.len_utf8() && shown.ends_with("가…"));
        assert_eq!(c.lines(Which::New, 1, 1, true), [long]);
    }
}
