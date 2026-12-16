//! PTY 출력을 제어 문자열·UTF-8 글자가 끝난 자리에서 자른다.
//!
//! 바이트 아무 자리에서 끊어 가상 터미널 스냅숏을 뜨면, 제어 문자열 가운데서 끊긴 경우 새 화면이 어긋난다
//! (research/04 'Rust 가상 터미널·PTY 스파이크'). 그래서 덩어리는 파서가 바닥 상태이고 UTF-8 글자가 끝난 자리까지만
//! 내보내고, 덜 끝난 꼬리는 다음 읽기와 합친다. 꼬리를 언제 그대로 넘길지(50ms)는 읽는 쪽이 정한다.

/// 제어 문자열 파서 상태(vte와 같은 경계만 본다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Ground,
    /// `ESC` 뒤.
    Esc,
    /// `ESC` + 중간 바이트(0x20~0x2F) 뒤, 끝 바이트를 기다림.
    EscIntermediate,
    /// `ESC [` 뒤, 끝 바이트(0x40~0x7E)를 기다림.
    Csi,
    /// `ESC ]`(OSC) 뒤, `BEL` 또는 `ESC \`를 기다림.
    Osc,
    /// `ESC P`·`ESC X`·`ESC ^`·`ESC _` 뒤, `ESC \`를 기다림.
    Str,
    /// 문자열 안의 `ESC` 뒤.
    StrEsc,
}

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;
const DEL: u8 = 0x7f;

pub(crate) struct Chunker {
    state: State,
    /// 바닥 상태에서 아직 남은 UTF-8 이음 바이트 수.
    utf8_left: u8,
    pending: Vec<u8>,
}

impl Chunker {
    pub(crate) fn new() -> Chunker {
        Chunker {
            state: State::Ground,
            utf8_left: 0,
            pending: Vec::new(),
        }
    }

    /// 새로 읽은 바이트를 받아, 들고 있던 꼬리와 합친 것 중 끝난 자리까지를 돌려준다. 끝난 자리가 없으면 `None`이다.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Option<Vec<u8>> {
        let start = self.pending.len();
        self.pending.extend_from_slice(bytes);
        let mut cut = None;
        for i in start..self.pending.len() {
            self.step(self.pending[i]);
            if self.state == State::Ground && self.utf8_left == 0 {
                cut = Some(i + 1);
            }
        }
        let cut = cut?;
        let rest = self.pending.split_off(cut);
        Some(std::mem::replace(&mut self.pending, rest))
    }

    /// 덜 끝난 꼬리를 그대로 내준다. 파서 상태는 이어 간다(다음 바이트가 그 제어 문자열의 나머지일 수 있다).
    pub(crate) fn take_pending(&mut self) -> Option<Vec<u8>> {
        if self.pending.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.pending))
        }
    }

    pub(crate) fn pending_len(&self) -> usize {
        self.pending.len()
    }

    fn step(&mut self, b: u8) {
        self.state = match self.state {
            State::Ground => {
                self.ground(b);
                return;
            }
            // 문자열 끝(ST). 문자열 안의 다른 `ESC`는 문자열을 끝내고 새 이스케이프를 연다.
            State::StrEsc if b == b'\\' => State::Ground,
            // DEL은 이스케이프 도중에도 무시된다(vte).
            State::Esc | State::StrEsc if b == DEL => self.state,
            State::Esc | State::StrEsc => match b {
                b'[' => State::Csi,
                b']' => State::Osc,
                b'P' | b'X' | b'^' | b'_' => State::Str,
                0x20..=0x2f => State::EscIntermediate,
                ESC => State::Esc,
                CAN | SUB => State::Ground,
                // 제어 문자는 실행되고 이스케이프는 이어진다.
                0x00..=0x1f => State::Esc,
                _ => State::Ground,
            },
            State::EscIntermediate => match b {
                0x30..=0x7e => State::Ground,
                ESC => State::Esc,
                CAN | SUB => State::Ground,
                _ => State::EscIntermediate,
            },
            State::Csi => match b {
                0x40..=0x7e => State::Ground,
                ESC => State::Esc,
                CAN | SUB => State::Ground,
                _ => State::Csi,
            },
            State::Osc => match b {
                BEL => State::Ground,
                ESC => State::StrEsc,
                CAN | SUB => State::Ground,
                _ => State::Osc,
            },
            State::Str => match b {
                ESC => State::StrEsc,
                CAN | SUB => State::Ground,
                _ => State::Str,
            },
        };
    }

    fn ground(&mut self, b: u8) {
        if self.utf8_left > 0 {
            if b & 0xc0 == 0x80 {
                self.utf8_left -= 1;
                return;
            }
            // 글자가 덜 끝난 채 다른 바이트가 왔다. 그 글자는 버려지고 이 바이트부터 새로 본다.
            self.utf8_left = 0;
        }
        match b {
            ESC => self.state = State::Esc,
            0xc2..=0xdf => self.utf8_left = 1,
            0xe0..=0xef => self.utf8_left = 2,
            0xf0..=0xf4 => self.utf8_left = 3,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: `ESC` 바로 뒤의 DEL(무시되는 바이트)을 이스케이프의 끝으로 봐 덩어리가 `ESC DEL`에서 잘리고 뒤따르는 `[31m`
    // 이 따로 떨어진다. 그러면 그 사이에서 뜬 스냅숏·구독이 제어 문자열 가운데서 끊긴다. 기대값은 vte 규칙(DEL 무시).
    #[test]
    fn del_inside_escape_does_not_end_it() {
        let mut c = Chunker::new();
        assert_eq!(c.push(b"\x1b\x7f"), None, "아직 이스케이프 안이다");
        assert_eq!(c.push(b"[31m"), Some(b"\x1b\x7f[31m".to_vec()));
    }
}
