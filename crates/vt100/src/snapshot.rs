// AgentBridge 추가(원본 0.16.2에 없음).
//
// 나중에 붙은 화면이 지금 상태를 그대로 이어받게 하는 직렬화다. 원본의 `state_formatted()`는 보이는 화면과
// 입력 모드만 담아, 대체 화면 켜짐·대체 화면 밑의 기본 화면·스크롤백·저장 커서·스크롤 영역이 빠진다.

use crate::term::BufWrite as _;

impl crate::Screen {
    /// Returns bytes that, written to a fresh terminal of the same size and
    /// scrollback limit, reproduce the current state: scrollback rows, the
    /// normal screen, the alternate screen (entered with `CSI ? 1049 h`) when
    /// it is active, saved cursor, scroll region, origin mode, cursor
    /// position and visibility, input modes and drawing attributes.
    ///
    /// The screen must not be scrolled back (see
    /// [`set_scrollback`](Self::set_scrollback)).
    #[must_use]
    pub fn snapshot_formatted(&self) -> Vec<u8> {
        let mut out = vec![];
        let main = self.main_grid();
        write_scrollback(&mut out, main);
        write_grid(&mut out, main);
        if self.alternate_screen() {
            // `?1049h`가 지금 커서를 기본 화면의 복귀 자리로 저장하므로, 그 전에 기본 화면의 저장 커서 자리로 간다.
            let top = write_region(&mut out, main);
            let (saved, saved_origin) = main.saved_cursor();
            if saved_origin {
                out.extend_from_slice(b"\x1b[?6h");
            }
            write_move(&mut out, saved, saved_origin, top);
            // xterm은 `?1049h` 순간의 속성을 기본 화면 몫으로 저장한다. 기본 화면을 그린 마지막 칸의 속성이 아니라
            // 저장 속성(`?1049l`이 돌려놓을 값)을 둔다.
            crate::term::ClearAttrs.write_buf(&mut out);
            self.saved_attrs_ref()
                .write_escape_code_diff(&mut out, &crate::attrs::Attrs::default());
            out.extend_from_slice(b"\x1b[?1049h");
            // xterm은 원점 모드가 화면 구분 없이 하나다. 기본 화면 몫으로 켠 것을 대체 화면에 남기지 않는다
            // (복귀 때는 `?1049h`가 저장한 값으로 돌아온다).
            if saved_origin {
                out.extend_from_slice(b"\x1b[?6l");
            }
            let alt = self.alternate_grid_ref();
            write_grid(&mut out, alt);
            write_cursor_state(&mut out, alt, self.saved_attrs_alt_ref());
        } else {
            write_cursor_state(&mut out, main, self.saved_attrs_ref());
        }
        crate::term::HideCursor::new(self.hide_cursor()).write_buf(&mut out);
        out.extend(self.input_mode_formatted());
        out.extend(self.attributes_formatted());
        out
    }
}

/// 스크롤백 줄과 지금 화면 줄을 위에서부터 이어 써서, 스크롤백 줄 수만큼 화면 밖으로 밀어 올린다.
/// 줄 경계마다 한 줄씩 내려가므로(줄바꿈 또는 자동 줄넘김) 밀려 올라가는 줄 수가 스크롤백 줄 수와 같다.
/// 보이는 화면은 뒤에서 다시 그린다.
fn write_scrollback(out: &mut Vec<u8>, grid: &crate::grid::Grid) {
    let Some(_) = grid.scrollback_rows().next() else {
        return;
    };
    let size = grid.size();
    let rows: Vec<&crate::row::Row> = grid.scrollback_rows().chain(grid.drawing_rows()).collect();
    crate::term::ClearAttrs.write_buf(out);
    crate::term::MoveTo::new(crate::grid::Pos::default()).write_buf(out);
    let mut attrs = crate::attrs::Attrs::default();
    // 앞 줄이 자동 줄넘김으로 이어지고 끝 칸까지 차서 커서가 줄 끝에 걸려 있다.
    let mut continues = false;
    for (i, row) in rows.iter().enumerate() {
        let cur = u16::try_from(i)
            .unwrap_or(u16::MAX)
            .min(size.rows.saturating_sub(1));
        // 이어지는 줄이면 커서는 윗줄 끝에 걸려 있다. 열은 줄 폭보다 크게 준다 — 스크롤백 줄은 쌓일 때의 폭을 그대로
        // 가지고 있어 지금 폭보다 넓을 수 있고, 원본 함수는 '줄 끝에 걸림'을 그 줄의 폭과 비교한다.
        let (wrapping, prev_pos) = if continues && cur > 0 {
            (
                true,
                crate::grid::Pos {
                    row: cur - 1,
                    col: u16::MAX,
                },
            )
        } else {
            (false, crate::grid::Pos { row: cur, col: 0 })
        };
        let row = edge_safe(row, size.cols);
        let (end, new_attrs) = row.write_contents_formatted(
            out,
            0,
            size.cols,
            cur,
            wrapping,
            Some(prev_pos),
            Some(attrs),
        );
        attrs = new_attrs;
        if i + 1 == rows.len() {
            break;
        }
        continues = row.wrapped() && end.col >= size.cols && size.rows > 1;
        if continues {
            continue;
        }
        // 새 줄이 지금 배경색으로 칠해지지 않게 속성을 지운 뒤 내려간다.
        crate::term::ClearAttrs.write_buf(out);
        attrs = crate::attrs::Attrs::default();
        crate::term::Crlf.write_buf(out);
    }
}

/// 원본 `Grid::write_contents_formatted`와 같되, 줄마다 `edge_safe`를 거친다.
fn write_grid(out: &mut Vec<u8>, grid: &crate::grid::Grid) {
    let cols = grid.size().cols;
    crate::term::ClearAttrs.write_buf(out);
    crate::term::ClearScreen.write_buf(out);
    let mut prev_attrs = crate::attrs::Attrs::default();
    let mut prev_pos = crate::grid::Pos::default();
    let mut wrapping = false;
    for (i, row) in grid.visible_rows().enumerate() {
        let i = u16::try_from(i).unwrap_or(u16::MAX);
        let row = edge_safe(row, cols);
        let (pos, attrs) = row.write_contents_formatted(
            out,
            0,
            cols,
            i,
            wrapping,
            Some(prev_pos),
            Some(prev_attrs),
        );
        prev_pos = pos;
        prev_attrs = attrs;
        wrapping = row.wrapped();
    }
    grid.write_cursor_position_formatted(out, Some(prev_pos), Some(prev_attrs));
}

/// 폭을 줄이면 줄의 끝 칸(`cols - 1`)에 전각 글자의 앞 절반만 남을 수 있다. 그 글자를 그대로 쓰면 그 폭의 터미널에서
/// 다음 줄로 넘어가 줄과 스크롤이 하나씩 밀린다. 그 칸은 그릴 수 없으므로 속성만 남긴 빈칸으로 쓴다.
fn edge_safe(row: &crate::row::Row, cols: u16) -> std::borrow::Cow<'_, crate::row::Row> {
    let Some(last) = cols.checked_sub(1) else {
        return std::borrow::Cow::Borrowed(row);
    };
    if !row.get(last).is_some_and(crate::Cell::is_wide) {
        return std::borrow::Cow::Borrowed(row);
    }
    let mut row = row.clone();
    if let Some(cell) = row.get_mut(last) {
        let attrs = *cell.attrs();
        cell.clear(attrs);
    }
    std::borrow::Cow::Owned(row)
}

/// 스크롤 영역이 화면 전체가 아니면 `DECSTBM`을 쓴다(커서는 맨 위로 간다). 영역의 윗줄을 돌려준다.
fn write_region(out: &mut Vec<u8>, grid: &crate::grid::Grid) -> u16 {
    let (top, bottom) = grid.scroll_region();
    if top != 0 || bottom != grid.size().rows.saturating_sub(1) {
        out.extend_from_slice(b"\x1b[");
        out.extend_from_slice((top + 1).to_string().as_bytes());
        out.push(b';');
        out.extend_from_slice((bottom + 1).to_string().as_bytes());
        out.push(b'r');
    }
    top
}

/// 절대 자리로 커서를 옮긴다. 원점 모드면 스크롤 영역 윗줄 기준으로 적는다. 줄 끝에 걸린 자리는 마지막 칸으로 간다.
fn write_move(out: &mut Vec<u8>, pos: crate::grid::Pos, origin: bool, top: u16) {
    let row = if origin {
        pos.row.saturating_sub(top)
    } else {
        pos.row
    };
    crate::term::MoveTo::new(crate::grid::Pos { row, col: pos.col }).write_buf(out);
}

/// 그려 둔 화면 위에 스크롤 영역, 저장 커서(자리·원점 모드·속성), 원점 모드, 커서 자리를 차례로 맞춘다.
fn write_cursor_state(
    out: &mut Vec<u8>,
    grid: &crate::grid::Grid,
    saved_attrs: &crate::attrs::Attrs,
) {
    let top = write_region(out, grid);

    let (saved, saved_origin) = grid.saved_cursor();
    if saved_origin {
        out.extend_from_slice(b"\x1b[?6h");
    }
    write_move(out, saved, saved_origin, top);
    crate::term::ClearAttrs.write_buf(out);
    saved_attrs.write_escape_code_diff(out, &crate::attrs::Attrs::default());
    crate::term::SaveCursor.write_buf(out);
    crate::term::ClearAttrs.write_buf(out);

    let origin = grid.origin_mode();
    if origin != saved_origin {
        out.extend_from_slice(if origin { b"\x1b[?6h" } else { b"\x1b[?6l" });
    }
    if origin {
        let pos = grid.pos();
        let col = pos.col.min(grid.size().cols.saturating_sub(1));
        write_move(out, crate::grid::Pos { row: pos.row, col }, true, top);
    } else {
        // 줄 끝에 걸린 커서(다음 글자에서 줄이 넘어가는 자리)는 원본 함수가 끝 글자를 다시 써서 만든다.
        grid.write_cursor_position_formatted(out, None, None);
    }
}

#[cfg(test)]
mod tests {
    fn feed(p: &mut crate::Parser, s: &str) {
        p.process(s.as_bytes());
    }

    fn cell_colors(p: &crate::Parser) -> (crate::Color, crate::Color) {
        let c = p.screen().cell(0, 0).unwrap();
        (c.fgcolor(), c.bgcolor())
    }

    // 잡는 결함: 대체 화면에서 ESC 7을 하면 기본 화면이 `?1049h`로 저장해 둔 속성이 덮여, 대체 화면을 빠져나올 때와 대체
    // 화면 중에 뜬 스냅숏의 기본 화면 복귀 속성이 틀린다. 기대값은 xterm 규칙(저장 커서는 화면마다)이다.
    // 경우: 대체 화면 안의 ESC 7 뒤 `?1049l`로 나오기, 그 상태의 스냅숏을 새 터미널에 먹인 뒤 같은 동작.
    #[test]
    fn alternate_screen_esc7_keeps_main_saved_attrs() {
        let mut p = crate::Parser::new(5, 10, 0);
        // 기본 화면 속성(빨강 글자)으로 `?1049h`, 대체 화면에서 파랑 배경을 ESC 7로 저장.
        feed(&mut p, "\x1b[31m\x1b[?1049h\x1b[44m\x1b7\x1b[0m");
        let mut restored = crate::Parser::new(5, 10, 0);
        restored.process(&p.screen().snapshot_formatted());

        for (name, term) in [("원본", &mut p), ("스냅숏에서 복원", &mut restored)] {
            // 대체 화면의 저장 속성(파랑 배경)은 ESC 8이 돌려준다. 대체 화면을 나가기 전에 읽는다.
            feed(term, "\x1b8Y");
            assert_eq!(
                term.screen().cell(0, 0).unwrap().bgcolor(),
                crate::Color::Idx(4),
                "{name}: 대체 화면의 ESC 8은 그 화면에서 저장한 파랑 배경"
            );
            feed(term, "\x1b[?1049l\x1b[HX");
            assert_eq!(
                cell_colors(term),
                (crate::Color::Idx(1), crate::Color::Default),
                "{name}: 기본 화면으로 돌아오면 `?1049h` 때의 빨강 글자"
            );
        }
    }

    // 잡는 결함: 창 높이가 줄면 맨 아래(가장 새) 줄이 사라져, 다시 붙은 화면에 그 줄이 빠진다. 기대값은 xterm 규칙 — 빈 아래 줄부터
    // 줄이고, 모자라면 위쪽 줄을 스크롤로 올린다. 경우: 커서 아래가 비어 있음, 커서가 맨 아래.
    #[test]
    fn shrinking_height_keeps_the_newest_lines() {
        let mut p = crate::Parser::new(6, 10, 100);
        feed(&mut p, "1\r\n2\r\n3\r\n");
        p.screen_mut().set_size(5, 10);
        assert_eq!(p.screen().contents(), "1\n2\n3", "빈 줄만 줄어든다");
        feed(&mut p, "4\r\n5");
        p.screen_mut().set_size(3, 10);
        feed(&mut p, "\r\n6");
        assert_eq!(p.screen().contents(), "4\n5\n6");
        p.screen_mut().set_scrollback(3);
        assert_eq!(p.screen().contents(), "1\n2\n3", "밀린 줄은 스크롤에 있다");
    }
}
