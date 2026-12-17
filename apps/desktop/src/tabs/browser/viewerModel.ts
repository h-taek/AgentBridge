// 브라우저 탭의 뷰어 쪽 순수 판정(spec/02 5.2~5.3절). 익스텐션 `viewerPanel.ts`·`viewerSessions.ts`의 같은 이름 함수와 같은 규칙이다.
// 보는 페이지는 에이전트가 만든 임의 HTML이거나 바깥 웹 페이지라 보내 온 메시지는 모양을 검사한 것만 받는다.
import type { PickedElement } from '@agentbridge/ui/payload';
import type { SessionListItem } from '@agentbridge/ui/protocol';
import { navCan, type NavState } from '@agentbridge/ui/viewerNav';

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

const finite = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);

export function isRect(r: unknown): r is Rect {
  if (typeof r !== 'object' || r === null) return false;
  const o = r as Record<string, unknown>;
  return finite(o.x) && finite(o.y) && finite(o.w) && finite(o.h);
}

export function isPickedElement(el: unknown): el is PickedElement {
  if (typeof el !== 'object' || el === null) return false;
  const e = el as Record<string, unknown>;
  return (
    Number.isInteger(e.line) &&
    (e.line as number) >= 0 &&
    typeof e.lineIsAncestor === 'boolean' &&
    typeof e.selector === 'string' &&
    typeof e.tag === 'string' &&
    typeof e.text === 'string'
  );
}

const trimSlash = (p: string) => p.replace(/\/+$/, '');

/**
 * 뷰어가 돌려준 실제 경로(심볼릭 링크를 푼 것)를 등록한 뿌리 기준 경로로 되돌린다. 링크 경로로 연 워크스페이스에서 실제 경로를 그대로 쓰면
 * 등록한 뿌리 밖으로 분류돼 탭이 닫힌다. 실제 뿌리 아래가 아닌 파일(뿌리 안의 링크가 밖을 가리키는 경우)은 그대로 둔다.
 */
export function registeredPath(file: string, realRoot: string | null, root: string): string {
  if (!realRoot) return file;
  const real = trimSlash(realRoot);
  return file === real || file.startsWith(`${real}/`) ? `${trimSlash(root)}${file.slice(real.length)}` : file;
}

/** 페이지가 가려 한다고 알려 온 주소 중 탭이 열 수 있는 것(웹 주소). */
export function externalTarget(url: unknown): string | null {
  if (typeof url !== 'string') return null;
  try {
    const u = new URL(url);
    return u.protocol === 'http:' || u.protocol === 'https:' ? u.href : null;
  } catch {
    return null;
  }
}

/** 짚기 메시지의 지금 상태. 읽기 모드이거나 호스트가 이 페이지를 아직 확인하지 않았으면 요소 선택을 받지 않는다(spec/02 5.2절). */
export interface PickGate {
  agent: boolean;
  ready: boolean;
}

export function acceptPick(gate: PickGate, msg: unknown): { el: PickedElement; rect: Rect } | null {
  if (!gate.agent || !gate.ready) return null;
  const m = msg as { el?: unknown; rect?: unknown } | null;
  if (!m || !isPickedElement(m.el) || !isRect(m.rect)) return null;
  return { el: m.el, rect: m.rect };
}

export function acceptRect(gate: PickGate, msg: unknown): Rect | null {
  const m = msg as { rect?: unknown } | null;
  return gate.agent && gate.ready && m && isRect(m.rect) ? m.rect : null;
}

/** Esc는 세션 선택 창, 인라인 패널, 에이전트 모드 순으로 열린 것 하나만 닫는다(spec/02 5.2절). 읽기 모드에서는 아무것도 하지 않는다. */
export function escapeTarget(open: { picker: boolean; panel: boolean; agent: boolean }): 'picker' | 'panel' | 'agent' | null {
  if (open.picker) return 'picker';
  if (open.panel) return 'panel';
  return open.agent ? 'agent' : null;
}

function isUnder(cwd: string, file: string): boolean {
  const base = cwd.replace(/\/+$/, '');
  return file.startsWith(`${base}/`) && file.length > base.length + 1;
}

/** 요소를 보낼 수 있는 세션: 실행 중인 하니스 세션 중 작업 디렉터리가 지금 페이지 파일의 상위인 것(spec/02 5.2절). */
export function fileCandidates(items: readonly SessionListItem[], file: string): SessionListItem[] {
  return items.filter((s) => s.model !== null && s.running && isUnder(s.cwd, file));
}

/** 일반 웹 페이지는 파일이 없어 작업 디렉터리 조건이 없다. 그 워크스페이스에서 실행 중인 하니스 세션 전부다. */
export function webCandidates(items: readonly SessionListItem[]): SessionListItem[] {
  return items.filter((s) => s.model !== null && s.running);
}

/** 세션 작업 디렉터리 기준 상대 경로. 세션 폴더가 파일의 상위가 아니면 절대 경로 그대로다. */
export function docRelativePath(cwd: string, file: string): string {
  return isUnder(cwd, file) ? file.slice(cwd.replace(/\/+$/, '').length + 1) : file;
}

/**
 * 페이지(짚기 스크립트)가 알려 온 현재 주소가 서버 안 경로로 읽히는가. 뒤로·앞으로가 `서버 출처 + 경로`로 이동하므로 `//`·`\`·제어 문자로
 * 다른 출처가 되는 글은 받지 않는다.
 */
export function isServerPath(url: unknown): url is string {
  return typeof url === 'string' && url.startsWith('/') && !url.startsWith('//') && !/[\\\u0000-\u001f\u007f]/.test(url);
}

/** 탭 제목은 지금 페이지의 파일 이름이다(spec/02 5.3절). */
export function fileTitle(file: string): string {
  const parts = file.replace(/\/+$/, '').split('/');
  return parts[parts.length - 1] || file;
}

/** 인라인 패널의 위치. 안쪽이 준 좌표는 iframe 뷰포트 기준이라 배율을 곱해 옮기고, 패널이 무대 밖으로 나가지 않게 당긴다. */
export function placePanel(i: {
  rect: Rect;
  zoom: number;
  frame: { left: number; top: number };
  stage: { width: number; height: number };
  panel: { width: number; height: number };
}): { x: number; y: number } {
  const k = i.zoom / 100;
  const px = i.frame.left + i.rect.x * k;
  const py = i.frame.top + (i.rect.y + i.rect.h) * k + 6;
  return {
    x: Math.max(4, Math.min(px, i.stage.width - i.panel.width - 4)),
    y: Math.max(4, Math.min(py, i.stage.height - i.panel.height - 4)),
  };
}

/** 페이지 폭(px) = 탭 폭 ÷ 배율(spec/02 5.3절). */
export function pageWidth(stageWidth: number, zoom: number): number {
  return Math.round((stageWidth * 100) / zoom);
}

export type PageState = 'loading' | 'missing' | 'serverError' | '';

export interface BarInput {
  pageState: PageState;
  /** 인라인 패널이 열려 있다. */
  panelOpen: boolean;
  nav: NavState;
  /** 호스트가 이 페이지를 확인했다. */
  ready: boolean;
  zoom: number;
}

/** 하단 바 단추가 켜져 있는가(spec/02 5.3절). 기동 중·서버 실패에는 이동과 배율이 모두 꺼지고, 대상 없음에는 뒤로만 열린다. */
export function barEnabled(i: BarInput): { back: boolean; fwd: boolean; reload: boolean; zoomOut: boolean; zoom: boolean; zoomIn: boolean } {
  const can = navCan(i.nav);
  const live = i.pageState === '';
  return {
    back: !i.panelOpen && can.back && (live || i.pageState === 'missing'),
    fwd: live && !i.panelOpen && can.fwd,
    reload: live && !i.panelOpen && !i.nav.off && i.ready,
    zoomOut: live && i.zoom > 25,
    zoom: live,
    zoomIn: live && i.zoom < 200,
  };
}
