//! 도는 PTY마다 가상 터미널(Unicode 11)과 snapshot, 끝난 세션의 지금 화면(spec/03 3.4·7.3절).
//!
//! 가상 터미널은 `crates/vt100`(0.16.2 원본에 `Screen::snapshot_formatted`를 더한 것)이다. 글자 폭은 xterm의
//! 유니코드 11과 같다(research/04 S1).
//!
//! 주인: B3-1.

use std::path::Path;

use crate::error::CoreError;
use crate::registry::Registry;

/// 가상 터미널의 스크롤백 줄 수(spec/03 7.3절).
pub const SCROLLBACK_LINES: usize = 1000;
/// 세션 폴더 안의 PTY 원시 출력.
pub const REPLAY_LOG: &str = "replay.log";
/// 세션 폴더 안의 마지막 PTY 크기(spec/03 6.3절). PTY가 끝나도 지우지 않는다.
pub const REPLAY_SIZE: &str = "replay-size.json";
/// `replay-size.json`이 없을 때의 재생 크기. 이 파일이 생기기 전의 기록에만 쓰인다.
const DEFAULT_COLS: u16 = 120;
const DEFAULT_ROWS: u16 = 30;

pub fn register(_r: &mut Registry) {}

/// 도는 PTY 하나의 가상 터미널.
pub struct VirtualTerminal {
    parser: vt100::Parser,
}

impl VirtualTerminal {
    pub fn new(cols: u16, rows: u16) -> VirtualTerminal {
        VirtualTerminal {
            parser: vt100::Parser::new(rows, cols, SCROLLBACK_LINES),
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.parser.screen_mut().set_size(rows, cols);
    }

    /// 같은 크기의 빈 터미널에 쓰면 지금 상태가 되는 ANSI 바이트(스크롤백 줄 → 기본 화면 → 대체 화면이 켜졌으면
    /// `?1049h` + 대체 화면 → 커서·모드). 받는 쪽 터미널은 비어 있어야 한다.
    pub fn snapshot(&self) -> Vec<u8> {
        self.parser.screen().snapshot_formatted()
    }

    /// 지금 화면 글자.
    pub fn text(&self) -> String {
        screen_text(self.parser.screen())
    }

    #[cfg(test)]
    pub(crate) fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }
}

/// 보이는 줄마다 줄 끝 공백을 빼고, 아래쪽 빈 줄을 뺀 글(지금 TS `renderScreen`과 같은 모양).
fn screen_text(screen: &vt100::Screen) -> String {
    let (_, cols) = screen.size();
    let mut lines: Vec<String> = screen
        .rows(0, cols)
        .map(|l| l.trim_end().to_owned())
        .collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

/// 끝난 세션의 지금 화면 한 장.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedScreen {
    pub cols: u16,
    pub rows: u16,
    pub text: String,
}

/// 세션 폴더의 `replay.log`를 처음부터 재생해 지금 화면을 만든다(`agent read --screen`). 크기는 `replay-size.json`,
/// 없거나 깨졌으면 120×30이다. 기록이 없거나 비었으면 `None`.
pub fn render_replay(session_dir: &Path) -> Result<Option<RenderedScreen>, CoreError> {
    let data = match std::fs::read(session_dir.join(REPLAY_LOG)) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(CoreError::failed(format!("replay.log를 읽지 못했다: {e}"))),
    };
    if data.is_empty() {
        return Ok(None);
    }
    let (cols, rows) = read_replay_size(session_dir).unwrap_or((DEFAULT_COLS, DEFAULT_ROWS));
    let mut parser = vt100::Parser::new(rows, cols, 0);
    parser.process(&data);
    Ok(Some(RenderedScreen {
        cols,
        rows,
        text: screen_text(parser.screen()),
    }))
}

/// `replay-size.json`의 `(cols, rows)`. 없거나 양의 정수가 아니면 `None`.
pub fn read_replay_size(session_dir: &Path) -> Option<(u16, u16)> {
    let raw = std::fs::read(session_dir.join(REPLAY_SIZE)).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    let dim = |k: &str| {
        v.get(k)
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| u16::try_from(n).ok())
            .filter(|&n| n > 0)
    };
    Some((dim("cols")?, dim("rows")?))
}

/// `replay-size.json`을 쓴다. PTY를 띄우거나 크기를 바꿀 때마다 부른다.
pub fn write_replay_size(session_dir: &Path, cols: u16, rows: u16) -> std::io::Result<()> {
    let body = serde_json::to_vec(&serde_json::json!({ "cols": cols, "rows": rows }))
        .map_err(std::io::Error::other)?;
    crate::fsutil::atomic_write(&session_dir.join(REPLAY_SIZE), &body)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 비교용 터미널 상태: 크기·커서·모드·지금 속성, 보이는 줄과 스크롤백 줄의 글자·칸 속성·줄넘김 표시.
    pub(crate) fn dump(screen: &vt100::Screen) -> Vec<String> {
        let (rows, cols) = screen.size();
        let mut out = vec![format!(
            "size={rows}x{cols} cursor={:?} alt={} hide={} keypad={} appcur={} paste={} mouse={:?}/{:?} attrs={:?}/{:?}/{}{}{}{}{}",
            screen.cursor_position(),
            screen.alternate_screen(),
            screen.hide_cursor(),
            screen.application_keypad(),
            screen.application_cursor(),
            screen.bracketed_paste(),
            screen.mouse_protocol_mode(),
            screen.mouse_protocol_encoding(),
            screen.fgcolor(),
            screen.bgcolor(),
            u8::from(screen.bold()),
            u8::from(screen.dim()),
            u8::from(screen.italic()),
            u8::from(screen.underline()),
            u8::from(screen.inverse()),
        )];
        let row_line = |s: &vt100::Screen, r: u16| {
            let mut line = format!("wrap={} |", u8::from(s.row_wrapped(r)));
            for c in 0..cols {
                let Some(cell) = s.cell(r, c) else { break };
                if cell.is_wide_continuation() {
                    continue;
                }
                // 폭을 줄여 끝 칸에 걸친 전각 글자는 그 폭의 터미널에 그릴 수 없다. 빈칸으로 본다(속성은 남는다).
                let text = if cell.has_contents() && !(cell.is_wide() && c + 1 == cols) {
                    cell.contents()
                } else {
                    " "
                };
                let plain = cell.fgcolor() == vt100::Color::Default
                    && cell.bgcolor() == vt100::Color::Default
                    && !(cell.bold()
                        || cell.dim()
                        || cell.italic()
                        || cell.underline()
                        || cell.inverse());
                if plain {
                    line.push_str(text);
                } else {
                    line.push_str(&format!(
                        "[{text}:{:?}/{:?}/{}{}{}{}{}]",
                        cell.fgcolor(),
                        cell.bgcolor(),
                        u8::from(cell.bold()),
                        u8::from(cell.dim()),
                        u8::from(cell.italic()),
                        u8::from(cell.underline()),
                        u8::from(cell.inverse()),
                    ));
                }
            }
            line
        };
        for r in 0..rows {
            out.push(format!("row {r} {}", row_line(screen, r)));
        }
        let mut back = screen.clone();
        back.set_scrollback(usize::MAX);
        let n = back.scrollback();
        out.push(format!("scrollback={n}"));
        for off in (1..=n).rev() {
            back.set_scrollback(off);
            out.push(format!("back -{off} {}", row_line(&back, 0)));
        }
        out
    }

    enum Step<'a> {
        Out(&'a [u8]),
        Resize(u16, u16),
    }

    fn apply(t: &mut VirtualTerminal, step: &Step) {
        match step {
            Step::Out(b) => t.feed(b),
            Step::Resize(c, r) => t.resize(*c, *r),
        }
    }

    /// `cut` 앞까지 쓴 터미널의 스냅숏을 같은 크기의 새 터미널에 쓰고, 뒤를 둘 다에 이어 쓴다. 붙은 직후와 끝에서 같아야 한다.
    fn check_resume(name: &str, cols: u16, rows: u16, steps: &[Step], cut: usize) {
        let mut full = VirtualTerminal::new(cols, rows);
        for s in &steps[..cut] {
            apply(&mut full, s);
        }
        let (r, c) = full.parser.screen().size();
        let mut joined = VirtualTerminal::new(c, r);
        joined.feed(&full.snapshot());
        assert_eq!(
            dump(joined.parser.screen()),
            dump(full.parser.screen()),
            "{name}: 붙은 직후"
        );
        for s in &steps[cut..] {
            apply(&mut full, s);
            apply(&mut joined, s);
        }
        assert_eq!(
            dump(joined.parser.screen()),
            dump(full.parser.screen()),
            "{name}: 이어 쓴 뒤"
        );
    }

    // 잡는 결함: 화면이 나중에 붙거나(두 번째 창, 창 다시 불러오기) resync로 다시 붙을 때, 스냅숏에 대체 화면 켜짐·
    //   그 밑의 기본 화면·스크롤백·저장 커서가 빠지면 이후 출력이 엉뚱한 화면에 그려지거나 줄이 쌓인다
    //   (research/04: 원본 `state_formatted()`로는 셋 다 어긋남).
    // 기존 시험이 못 잡는 이유: 스냅숏 함수는 이 작업에서 새로 더했다.
    // 기대값 출처: 같은 바이트를 처음부터 쓴 터미널(판정 미리 정함: vt100 둘로 비교).
    // 경우: plan 3.1절 S2의 중간 지점 여섯 — 기본 화면, 대체 화면 안, 대체 화면에서 붙은 뒤 `?1049l`, 스크롤백이
    //   쌓인 뒤(줄 수·마지막 줄 색 포함), 저장 커서 뒤, 크기 바꾼 뒤.
    #[test]
    fn snapshot_then_rest_equals_full_stream() {
        // 1. 기본 화면: 색·지움·한글·이모지·줄 끝에 걸린 커서.
        check_resume(
            "기본 화면",
            20,
            6,
            &[
                Step::Out(b"\x1b[1;31mred\x1b[0m plain\r\n\x1b[42mgreen bg\x1b[K\x1b[m\r\n"),
                Step::Out("한글 이모지😀\r\n".as_bytes()),
                Step::Out(b"\x1b[33m12345678901234567890"),
                Step::Out(b"X\x1b[m tail\r\n\x1b[2;3Hxx"),
            ],
            3,
        );
        // 2. 대체 화면 안에서 붙고 대체 화면에서 계속 그림.
        let main = b"prompt$ claude\r\nline two\r\n" as &[u8];
        let enter_alt =
            b"\x1b[?1049h\x1b[H\x1b[2J\x1b[7m TOP BAR \x1b[m\x1b[5;1Hbody\x1b[?2004h\x1b[?1h"
                as &[u8];
        check_resume(
            "대체 화면 안",
            20,
            6,
            &[
                Step::Out(main),
                Step::Out(enter_alt),
                Step::Out(b"\x1b[3;1H\x1b[36mmore body\x1b[m\x1b[?25l"),
            ],
            2,
        );
        // 3. 대체 화면에서 붙은 뒤 `?1049l`로 기본 화면에 돌아감: 밑 화면과 복귀 커서가 살아 있어야 한다.
        check_resume(
            "대체 화면에서 붙은 뒤 돌아감",
            20,
            6,
            &[
                Step::Out(main),
                Step::Out(b"prompt$ "),
                Step::Out(enter_alt),
                Step::Out(b"alt more\x1b[?1049lback\r\nnext$ "),
            ],
            3,
        );
        // 4. 스크롤백이 쌓인 뒤: 색 있는 줄·자동 줄넘김 줄이 스크롤백에 들어가고, 마지막 줄은 배경색 지움.
        let mut lines: Vec<Vec<u8>> = Vec::new();
        for k in 0..40 {
            let mut l = format!("\x1b[3{}mline {k}\x1b[m", k % 7).into_bytes();
            if k % 9 == 0 {
                l.extend_from_slice(b" wraps past the twenty column edge");
            }
            l.extend_from_slice(b"\r\n");
            lines.push(l);
        }
        lines.push(b"\x1b[44;97mlast\x1b[K".to_vec());
        let steps: Vec<Step> = lines.iter().map(|l| Step::Out(l)).collect();
        check_resume("스크롤백", 20, 5, &steps, 30);
        // 5. 저장 커서(`ESC 7`) 뒤: 저장한 자리·속성이 `ESC 8`에서 돌아와야 한다.
        check_resume(
            "저장 커서",
            20,
            6,
            &[
                Step::Out(b"\x1b[2;5H\x1b[1;32m\x1b7\x1b[m\x1b[6;1Hbottom"),
                Step::Out(b"\x1b8saved\x1b[m"),
            ],
            1,
        );
        // 6. 크기 바꾼 뒤: 스크롤백이 넓은 폭에서 쌓인 채 좁고 낮게 바꾼 뒤 붙음.
        let mut steps: Vec<Step> = lines[..15].iter().map(|l| Step::Out(l)).collect();
        steps.push(Step::Resize(12, 4));
        steps.push(Step::Out(b"after resize\r\nshort"));
        steps.push(Step::Out(b"\r\nmore\r\nlines\r\n\x1b[45mend"));
        check_resume("크기 바꾼 뒤", 20, 6, &steps, 17);
        // 7. 폭을 줄여 끝 칸에 전각 글자가 걸친 줄(스크롤백·보이는 줄): 그 글자 때문에 줄이 넘어가거나 더 밀려 올라가지 않아야 한다.
        let wide: Vec<Vec<u8>> = (0..8)
            .map(|k| format!("{k}123456789a가나\r\n").into_bytes())
            .collect();
        let mut steps: Vec<Step> = wide.iter().map(|l| Step::Out(l)).collect();
        steps.push(Step::Resize(12, 4));
        steps.push(Step::Out(b"\x1b[1;1Htop"));
        check_resume("끝 칸 전각", 20, 4, &steps, 9);
    }

    // 잡는 결함: 폭을 줄여 전각 글자의 앞 절반만 끝 칸에 남은 뒤 그 칸에 다시 그리거나 지우면 가상 터미널이 잘린 칸을 찾다
    //   패닉해 PTY 읽기가 멈춘다(재검토 3-1 #1).
    // 기존 시험이 못 잡는 이유: 스냅숏 시험의 '끝 칸 전각' 경우는 그 칸에 다시 그리지 않는다.
    // 기대값 출처: 끝 칸에 남은 반쪽 전각 글자는 그릴 수 없으므로 빈칸이고, 그 자리에 쓴 글자가 보인다.
    // 경우: 그 칸에 글자 쓰기, 그 칸 지우기(ECH).
    #[test]
    fn drawing_over_half_wide_cell_left_by_shrink() {
        for (name, tail, want) in [
            ("쓰기", "\x1b[1;12Hx", "0123456789ax"),
            ("지우기", "\x1b[1;12H\x1b[X", "0123456789a"),
        ] {
            let mut t = VirtualTerminal::new(20, 3);
            t.feed("0123456789a가".as_bytes());
            t.resize(12, 3);
            t.feed(tail.as_bytes());
            assert_eq!(t.text(), want, "{name}");
        }
    }

    // 잡는 결함: 대체 화면이 켜진 채 붙은 화면(xterm)에서 `?1049l`로 돌아올 때 기본 화면의 속성·원점 모드가 틀린다.
    //   xterm은 `?1049h`가 그 순간의 속성을 기본 화면 몫으로 저장하고, 원점 모드는 화면 구분 없이 하나라서, 스냅숏이 기본
    //   화면을 그린 마지막 칸의 색이나 켜 둔 원점 모드를 대체 화면으로 끌고 들어가면 안 된다.
    // 기존 시험이 못 잡는 이유: vt100은 저장 속성이 화면 전체에 하나이고 원점 모드는 화면마다라서, vt100 둘을 견주는
    //   위 시험에서는 이 차이가 드러나지 않는다. 그래서 `?1049h`를 처리하는 순간의 상태를 직접 본다.
    // 기대값 출처: 원래 흐름에서 `?1049h`가 처리될 때의 속성(빨간 배경), 대체 화면의 원점 모드(꺼짐).
    // 경우: 기본 화면이 원점 모드·스크롤 영역을 켜고, 마지막으로 그린 칸(초록)과 그때 속성(빨강)이 다른 채 대체 화면으로 들어감.
    #[test]
    fn alt_screen_entry_carries_main_saved_attrs_and_no_origin_mode() {
        let mut t = VirtualTerminal::new(20, 6);
        t.feed(b"\x1b[2;5r\x1b[?6h\x1b[42mgreen\x1b[41m\x1b[?1049h\x1b[Halt");
        let snap = t.snapshot();
        let find = |needle: &[u8]| snap.windows(needle.len()).rposition(|w| w == needle);
        let enter = find(b"\x1b[?1049h").expect("대체 화면 진입");

        let mut at_entry = vt100::Parser::new(6, 20, 0);
        at_entry.process(&snap[..enter]);
        let s = at_entry.screen();
        assert_eq!(
            (s.fgcolor(), s.bgcolor(), s.bold(), s.inverse()),
            (vt100::Color::Default, vt100::Color::Idx(1), false, false),
            "?1049h 때 속성은 원래 흐름의 그때 속성"
        );

        let last_on = find(b"\x1b[?6h");
        let last_off = find(b"\x1b[?6l");
        assert!(
            last_on.is_none_or(|on| last_off.is_some_and(|off| off > on) && on < enter),
            "대체 화면에 원점 모드가 남으면 안 된다"
        );
    }

    fn session_dir_with(log: &[u8], size: Option<(u16, u16)>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(REPLAY_LOG), log).unwrap();
        if let Some((c, r)) = size {
            write_replay_size(dir.path(), c, r).unwrap();
        }
        dir
    }

    /// (이름, replay.log, replay-size.json, 기대 화면)
    type ReplayCase = (&'static str, Vec<u8>, Option<(u16, u16)>, RenderedScreen);

    // 잡는 결함: `agent read --screen`이 끝난 서브의 화면을 지금 TS와 다르게 그린다(제어 문자 남음, 크기 무시, 꼬리만 재생,
    //   한글·이모지 폭).
    // 기존 시험이 못 잡는 이유: Rust 재생은 새로 만들었다.
    // 기대값 출처: TS `screenReplay.test.ts`가 통과시키는 `renderScreen` 결과(픽스처는 그 시험의 것을 복사).
    // 경우: 픽스처(120×30 기본), `replay-size.json` 크기, 크기 파일 없음, 앞부분 대체 화면·저장 커서가 끝 화면을 정함,
    //   한글·Unicode 11 폭.
    #[test]
    fn replay_screen_matches_ts_answers() {
        let cases: Vec<ReplayCase> = vec![
            (
                "픽스처",
                include_bytes!("testdata/replay.fixture").to_vec(),
                None,
                RenderedScreen {
                    cols: 120,
                    rows: 30,
                    text: "● Subagent status\n────────────────────\nTotal: 105 lines\n\n? for shortcuts"
                        .into(),
                },
            ),
            (
                "크기 파일",
                b"A".repeat(30),
                Some((15, 5)),
                RenderedScreen {
                    cols: 15,
                    rows: 5,
                    text: format!("{}\n{}", "A".repeat(15), "A".repeat(15)),
                },
            ),
            (
                "크기 파일 없음",
                b"A".repeat(30),
                None,
                RenderedScreen {
                    cols: 120,
                    rows: 30,
                    text: "A".repeat(30),
                },
            ),
            (
                "앞부분 상태",
                b"\x1b[?1049h\x1b[1;1H=== HEADER ===\x1b[3;1H\x1b7waiting...\x1b8\x1b[KDone!".to_vec(),
                None,
                RenderedScreen {
                    cols: 120,
                    rows: 30,
                    text: "=== HEADER ===\n\nDone!".into(),
                },
            ),
            (
                "한글 폭",
                "가나다라마바\r\n🔍가나다라X".as_bytes().to_vec(),
                Some((10, 5)),
                RenderedScreen {
                    cols: 10,
                    rows: 5,
                    text: "가나다라마\n바\n🔍가나다라\nX".into(),
                },
            ),
        ];
        for (name, log, size, want) in cases {
            let dir = session_dir_with(&log, size);
            assert_eq!(render_replay(dir.path()).unwrap(), Some(want), "{name}");
        }

        let missing = tempfile::tempdir().unwrap();
        assert_eq!(render_replay(missing.path()).unwrap(), None, "기록 없음");
        let empty = session_dir_with(b"", None);
        assert_eq!(render_replay(empty.path()).unwrap(), None, "빈 기록");
    }
}
