//! 세션마다 붙은 화면 목록, '붙을 화면', 크기 주인과 승계(spec/03 7.3·7.4절). `ViewerLookup` 구현은 `sessions`가 이
//! 상태를 쥐고 낸다.
//!
//! 주인: B3-2. 이 모듈은 잠금·입출력 없는 상태 계산만 한다. 부르는 쪽(`sessions`)이 세션마다 한 잠금 안에서 부른다.
//!
//! - 크기 주인은 마지막으로 `session.input`이나 `session.focus`를 보낸 화면이다. 주인이 바뀌면 PTY 크기를 그 화면의
//!   크기로 바꾼다. 주인이 아닌 화면의 `session.resize`는 그 화면의 크기로만 기억한다.
//! - 주인이 떠나면 남은 화면 중 이 세션에 마지막으로 입력·초점을 준 화면이, 그런 화면이 없으면 먼저 붙은 화면이 주인이다.
//! - 크기를 바꾸는 계산(`attach`·`detach`·`touch`·`resize`)은 바꿀 크기를 제안만 한다. PTY 크기 바꾸기가 성공하면 부르는
//!   쪽이 `sized`로 기록한다(실패한 크기를 바뀐 것으로 치지 않는다).
//! - '붙을 화면'은 `session.openTab`을 받고 아직 `session.open`으로 붙지 않은 화면이다. 마지막 화면이 떠났는지 판정할 때
//!   붙은 화면으로 친다. 30초 안에 붙지 않았고 연결도 끊겼으면 떠난 것으로 본다(`expire_pending`).
//! - 다른 기기에서 붙은 화면(`remote`)은 출력을 받고 크기 주인도 되지만, 세션이 끝나는지 판정할 때는 세지 않는다.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::core::HostId;
use crate::registry::Registry;

/// '붙을 화면'을 붙은 것으로 쳐 주는 기간.
pub const PENDING_GRACE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Viewer {
    remote: bool,
    cols: u16,
    rows: u16,
    /// 붙을 때 받은 스냅숏의 `seq`. 이보다 큰 출력만 보낸다.
    since_seq: u64,
    /// 이 세션에 마지막으로 입력·초점을 준 순번(0이면 없음).
    touched: u64,
    attached: u64,
}

/// 세션 하나의 화면 상태.
#[derive(Debug, Clone, Default)]
pub struct ViewState {
    viewers: BTreeMap<HostId, Viewer>,
    pending: BTreeMap<HostId, Instant>,
    owner: Option<HostId>,
    /// 지금 PTY 크기(바꾸기에 성공한 크기).
    size: (u16, u16),
    seq: u64,
}

/// PTY 크기를 바꿔야 하면 그 크기.
pub type Resize = Option<(u16, u16)>;

impl ViewState {
    pub fn new(size: (u16, u16)) -> ViewState {
        ViewState {
            size,
            ..ViewState::default()
        }
    }

    fn next(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    pub fn size(&self) -> (u16, u16) {
        self.size
    }

    pub fn owner(&self) -> Option<&str> {
        self.owner.as_deref()
    }

    /// 붙은 화면(붙을 화면은 빼고).
    pub fn viewers(&self) -> Vec<HostId> {
        self.viewers.keys().cloned().collect()
    }

    /// 붙은 화면과 그 화면에 보낼 출력의 하한 `seq`.
    pub fn outputs(&self) -> impl Iterator<Item = (&HostId, u64)> {
        self.viewers.iter().map(|(h, v)| (h, v.since_seq))
    }

    pub fn is_viewer(&self, host: &str) -> bool {
        self.viewers.contains_key(host)
    }

    pub fn involves(&self, host: &str) -> bool {
        self.viewers.contains_key(host) || self.pending.contains_key(host)
    }

    /// 이 기기의 붙은 화면 + 붙을 화면이 하나도 없다(세션을 끝낼 때다).
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty() && self.viewers.values().all(|v| v.remote)
    }

    /// 그 화면 말고 붙은 이 기기의 화면 수.
    pub fn others(&self, host: &str) -> u32 {
        self.viewers
            .iter()
            .filter(|(h, v)| *h != host && !v.remote)
            .count() as u32
    }

    /// 다른 기기에서 붙은 화면이다.
    pub fn is_remote(&self, host: &str) -> bool {
        self.viewers.get(host).is_some_and(|v| v.remote)
    }

    /// 화면이 스냅숏 `since_seq`로 붙는다(다시 붙어도 같다). 주인이 없으면 이 화면이 주인이 되고 그 크기로 바꾼다.
    pub fn attach(&mut self, host: &str, remote: bool, size: (u16, u16), since_seq: u64) -> Resize {
        self.pending.remove(host);
        let n = self.next();
        let attached = self.viewers.get(host).map_or(n, |v| v.attached);
        let touched = self.viewers.get(host).map_or(0, |v| v.touched);
        self.viewers.insert(
            host.to_owned(),
            Viewer {
                remote,
                cols: size.0,
                rows: size.1,
                since_seq,
                touched,
                attached,
            },
        );
        if self.owner.is_none() {
            self.owner = Some(host.to_owned());
            return self.want(size);
        }
        None
    }

    /// 그 화면을 붙을 화면으로 잡는다(이미 붙었으면 그대로).
    pub fn reserve(&mut self, host: &str, now: Instant) {
        if !self.viewers.contains_key(host) {
            self.pending.insert(host.to_owned(), now);
        }
    }

    /// 화면이 떠났다. 주인이었으면 승계한다. 바꿀 크기를 돌려준다.
    pub fn detach(&mut self, host: &str) -> Resize {
        self.pending.remove(host);
        self.viewers.remove(host)?;
        if self.owner.as_deref() != Some(host) {
            return None;
        }
        self.owner = self
            .viewers
            .iter()
            .max_by_key(|(_, v)| (v.touched, std::cmp::Reverse(v.attached)))
            .map(|(h, _)| h.clone());
        let size = self
            .owner
            .as_ref()
            .and_then(|h| self.viewers.get(h))
            .map(|v| (v.cols, v.rows));
        size.and_then(|s| self.want(s))
    }

    /// 입력·초점을 준 화면이 주인이 된다. `size`가 있으면(초점) 그 화면의 크기도 바꾼다.
    pub fn touch(&mut self, host: &str, size: Option<(u16, u16)>) -> Resize {
        let n = self.next();
        let v = self.viewers.get_mut(host)?;
        v.touched = n;
        if let Some((c, r)) = size {
            v.cols = c;
            v.rows = r;
        }
        let s = (v.cols, v.rows);
        self.owner = Some(host.to_owned());
        self.want(s)
    }

    /// 화면 창 크기가 바뀌었다. 주인이면 PTY도 바꾼다.
    pub fn resize(&mut self, host: &str, size: (u16, u16)) -> Resize {
        let v = self.viewers.get_mut(host)?;
        v.cols = size.0;
        v.rows = size.1;
        if self.owner.as_deref() == Some(host) {
            return self.want(size);
        }
        None
    }

    /// 지금 크기와 다르면 바꿀 크기로 제안한다(기록하지 않는다).
    fn want(&self, size: (u16, u16)) -> Resize {
        if size == self.size || size.0 == 0 || size.1 == 0 {
            return None;
        }
        Some(size)
    }

    /// PTY 크기를 바꿨다.
    pub fn sized(&mut self, size: (u16, u16)) {
        self.size = size;
    }

    /// 30초가 지났고 연결도 끊긴 붙을 화면을 푼다. 푼 것이 있으면 참.
    pub fn expire_pending(&mut self, now: Instant, alive: impl Fn(&str) -> bool) -> bool {
        let before = self.pending.len();
        self.pending
            .retain(|h, at| now.duration_since(*at) < PENDING_GRACE || alive(h));
        self.pending.len() != before
    }
}

/// 처리기는 `sessions::register`가 공유 상태와 함께 건다.
pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 주인이 떠난 뒤 PTY 크기가 떠난 화면 크기로 남거나, 마지막으로 초점을 준 화면이 아닌 화면을 따른다.
    // 주인이 아닌 화면의 resize가 PTY를 바꾼다.
    #[test]
    fn owner_follows_input_and_hands_over_to_last_touched() {
        let mut v = ViewState::new((80, 24));
        // PTY 크기 바꾸기가 늘 성공한다고 보고 기록한다.
        let ok = |v: &mut ViewState, r: Resize| {
            if let Some(s) = r {
                v.sized(s);
            }
            r
        };
        let r = v.attach("a", false, (100, 30), 0);
        assert_eq!(ok(&mut v, r), Some((100, 30)), "첫 화면이 주인");
        assert_eq!(v.attach("b", false, (120, 40), 5), None);
        assert_eq!(v.attach("c", false, (90, 20), 5), None);
        assert_eq!(v.resize("b", (121, 41)), None, "주인 아닌 화면의 resize");
        let r = v.touch("c", None);
        assert_eq!(ok(&mut v, r), Some((90, 20)), "입력한 화면이 주인");
        let r = v.touch("b", Some((130, 50)));
        assert_eq!(ok(&mut v, r), Some((130, 50)), "초점");
        let r = v.touch("c", None);
        assert_eq!(ok(&mut v, r), Some((90, 20)));
        let r = v.resize("c", (95, 25));
        assert_eq!(ok(&mut v, r), Some((95, 25)), "주인의 resize");
        // 주인 c가 떠나면 마지막으로 만진 b가 잇는다(a는 만진 적 없음).
        let r = v.detach("c");
        assert_eq!(ok(&mut v, r), Some((130, 50)));
        assert_eq!(v.owner(), Some("b"));
        let r = v.detach("b");
        assert_eq!(
            ok(&mut v, r),
            Some((100, 30)),
            "만진 화면이 없으면 먼저 붙은 화면"
        );
        assert_eq!(v.detach("a"), None);
        assert!(v.is_empty());
    }

    // 잡는 결함: 붙을 화면이 떠난 것으로 너무 일찍 쳐져 서브가 붙기 전에 끝나거나, 연결이 끊겨도 영영 풀리지 않는다.
    #[test]
    fn pending_counts_until_grace_and_disconnect_both() {
        let t0 = Instant::now();
        let mut v = ViewState::new((80, 24));
        v.reserve("a", t0);
        assert!(!v.is_empty());
        assert!(
            !v.expire_pending(t0 + Duration::from_secs(5), |_| false),
            "30초 전"
        );
        assert!(
            !v.expire_pending(t0 + PENDING_GRACE, |_| true),
            "연결 살아 있음"
        );
        assert!(v.expire_pending(t0 + PENDING_GRACE, |_| false));
        assert!(v.is_empty());
        v.reserve("b", t0);
        v.attach("b", false, (80, 24), 0);
        assert!(
            !v.expire_pending(t0 + PENDING_GRACE, |_| false),
            "붙으면 더는 붙을 화면이 아니다"
        );
        assert_eq!(v.viewers(), ["b"]);
    }
}
