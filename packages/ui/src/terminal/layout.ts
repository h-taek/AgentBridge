// 터미널을 PTY 크기로 그린다(spec/03 7.3절). 익스텐션 chatPanel 웹뷰의 layout과 같은 규칙이다.
// 창이 더 크면 남는 자리를 비우고(왼쪽 위에 붙인다), 더 작으면 글자를 0.5씩 줄여 전체를 넣는다(최소 6).
// 창 크기(기본 글자 크기로 들어가는 열·행)는 따로 core에 알린다 — core가 크기 주인을 정해 PTY 크기를 바꾸고 session.size로 알린다.
// 이 화면이 주인이면 창 크기로 바로 그린다 — 알린 새 크기가 PTY에 닿을 때까지 글자를 줄였다 되돌리지 않는다. 주인인지는 PTY
// 크기를 받을 때(snapshot·session.size) 그 크기가 이 화면이 마지막으로 알린 크기와 같은지로 정한다(ownsPty). 틀렸으면 core가
// 지금 크기를 session.size로 돌려준다.

export const MIN_FONT_SIZE = 6;

export interface Size {
  cols: number;
  rows: number;
}

/** xterm Terminal에서 쓰는 부분. */
export interface LayoutTerm {
  readonly cols: number;
  readonly rows: number;
  /** 연 뒤의 xterm 요소. 부모가 터미널 자리다. */
  readonly element?: HTMLElement;
  options: { fontSize?: number };
  resize(cols: number, rows: number): void;
}

/** @xterm/addon-fit의 FitAddon. */
export interface FitProposer {
  proposeDimensions(): { cols: number; rows: number } | undefined;
}

/** 기본 글자 크기로 들어가는 열·행. 잴 수 없으면(가려짐) null. FitAddon은 가려진 자리에도 최소 크기(2칸 1줄)를 주므로 먼저 거른다. */
export function baseFit(term: LayoutTerm, fit: FitProposer, base: number): Size | null {
  if (term.options.fontSize !== base) term.options.fontSize = base;
  const room = term.element?.parentElement;
  if (room && (room.clientWidth <= 0 || room.clientHeight <= 0)) return null;
  const d = fit.proposeDimensions();
  return d && d.cols > 0 && d.rows > 0 ? { cols: d.cols, rows: d.rows } : null;
}

/** 받은 PTY 크기가 이 화면이 마지막으로 core에 알린 크기인가 — 그렇다면 이 화면이 크기 주인이다. */
export function ownsPty(pty: Size, told: Size | null): boolean {
  return !!told && told.cols === pty.cols && told.rows === pty.rows;
}

/**
 * PTY 크기로 맞춘다. PTY 크기를 아직 모르거나 이 화면이 주인(`owned`)이면 창 크기로 맞춘다. 돌려주는 값은 기본 글자 크기의
 * 창 크기(core에 알릴 값)다.
 */
export function layoutToPty(
  term: LayoutTerm,
  fit: FitProposer,
  base: number,
  pty: Size | null,
  owned = false,
): Size | null {
  const win = baseFit(term, fit, base);
  if (!pty || owned) {
    if (win && (term.cols !== win.cols || term.rows !== win.rows)) term.resize(win.cols, win.rows);
    return win;
  }
  if (win && (pty.cols > win.cols || pty.rows > win.rows)) {
    // 글자 크기를 바꾸면 xterm이 그 자리에서 칸 크기를 다시 잰다. 어림한 크기에서 시작해 들어갈 때까지 줄인다.
    let size = Math.max(MIN_FONT_SIZE, Math.floor(base * Math.min(win.cols / pty.cols, win.rows / pty.rows) * 2) / 2);
    term.options.fontSize = size;
    for (;;) {
      const d = fit.proposeDimensions();
      if (!d || (d.cols >= pty.cols && d.rows >= pty.rows) || size <= MIN_FONT_SIZE) break;
      size = Math.max(MIN_FONT_SIZE, size - 0.5);
      term.options.fontSize = size;
    }
  }
  if (term.cols !== pty.cols || term.rows !== pty.rows) term.resize(pty.cols, pty.rows);
  return win;
}
