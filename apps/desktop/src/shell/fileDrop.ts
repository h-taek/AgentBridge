// 파일 끌어 놓기(spec/02 6.3절 '파일 끌어 놓기'). Finder에서 끈 파일(백엔드 `drop:drag` 알림)과 파일 트리 줄 끌기(Panel.tsx)가 같은
// 판정 · 표시 · 놓기를 쓴다. VS Code · 익스텐션과 같은 규칙이다.
//   - 그냥 놓기: 놓은 칸에 탭으로 연다. 칸 가장자리면 그쪽으로 나눠 연다(탭 끌기와 같은 판정 · 같은 면). 칸 가운데이고 그 칸의
//     보이는 탭이 세션 · 터미널이면 면 가운데에 Shift 안내를 띄운다. Finder 폴더는 새 프로젝트로 연다. 트리 줄을 칸 밖에 놓으면
//     아무 일도 없다.
//   - 트리 줄을 파일 트리에 놓으면 놓은 폴더로 옮긴다(VS Code 탐색기). 같은 이름은 복사와 같이 묻는다.
//   - Finder 항목을 오른쪽 파일 트리에 놓으면 놓은 폴더로 복사한다(VS Code 탐색기). 같은 이름이 있으면 바꿀지 묻는다.
//   - Shift 놓기: 세션 · 터미널 탭이면 경로를 입력에 넣는다. 끄는 도중 Shift가 한 번 보이면 놓을 때까지 유지한다(익스텐션의
//     래치). 그동안 그 터미널 자리 안쪽 8px에 점선 테두리를 띄우고, 넣지 못하면 결과를 2.6초 띄운다.
import { listen } from '@tauri-apps/api/event';
import { readRef, parentRef, deviceOf, LOCAL, type Device } from '../core/ref';
import { uploadInto } from '../core/upload';
import { t } from '../i18n';
import { AppError } from '../invoke';
import { confirm, toast } from '../overlays';
import { fsCopy } from '../panels/files/api';
import { activePath, findTab, viewOfGroup, type Zone } from '../state/actions';
import { openFileTab, openFileTabIn, openWorkspace, setFocusWindow, state } from '../state/store';
import { live, type LiveTab } from '../tabs/session/live';
import { windowById, windowIdOf, type AppWindow } from '../ui/windows';
import { zoom } from '../ui/zoomLevel';
import { fileDropTarget, showFileDrop } from './Stage';

export type DragSource = 'finder' | 'tree';

/** 끈 트리 줄을 옮기는 쪽(panels/files/controller.ts). */
export interface Mover {
  movable(paths: readonly string[], dir: string): string[];
  moveInto(paths: readonly string[], dir: string, replace: boolean): Promise<void>;
}

interface Drag {
  source: DragSource;
  /** 끄는 자리의 창. 좌표도 이 창의 것이다. */
  win: AppWindow;
  paths: string[];
  dirs: boolean[];
  /** 끄는 도중 Shift가 한 번이라도 보였다. */
  shift: boolean;
  mover?: Mover;
}

type Decision =
  | { kind: 'insert'; tab: LiveTab }
  | { kind: 'open'; gid: string; zone: Zone }
  | { kind: 'copy'; dir: string }
  | { kind: 'move'; dir: string }
  | null;

const INSET = 8;
const REPORT_MS = 2600;

let drag: Drag | null = null;
let zone: HTMLElement | null = null;
let reportTimer: ReturnType<typeof setTimeout> | undefined;

/** 그 칸이 든 프로젝트의 기기. */
const deviceIn = (gid: string): Device => deviceOf(viewOfGroup(state, gid)?.path);

/** Shift로 놓은 것을 그 탭이 받는가. 원격 세션에는 Finder의 파일만 첨부로 올린다(폴더와 터미널은 받지 않는다). */
const accepts = (d: Drag, tab: LiveTab, device: Device): boolean =>
  d.source === 'tree' || device === LOCAL || (tab.kind === 'session' && !d.dirs.includes(true));

/** 그 칸에 보이는 탭이 세션 · 터미널이면 그 탭. */
function liveIn(gid: string): LiveTab | undefined {
  const tabId = viewOfGroup(state, gid)?.groups[gid].activeTabId;
  return tabId ? live.get(tabId) : undefined;
}

/**
 * 그 점(창 안 CSS 픽셀)이 파일 트리 위면 놓은 것을 받을 폴더: 폴더 줄 · 뿌리 머리면 그 폴더, 파일 줄이면 그 파일이 든 폴더,
 * 빈 곳이면 그 위 뿌리(위에 뿌리가 없으면 첫 뿌리). 트리 밖이거나 섹션 머리면 null.
 */
export function treeDropDir(x: number, y: number): string | null {
  const at = document.elementFromPoint(x, y);
  const tree = at?.closest('[data-probe="files.tree"]');
  if (!at || !tree) return null;
  const row = at.closest<HTMLElement>('.fr[data-path], .rsec[data-path]');
  if (row?.dataset.path) {
    const p = row.dataset.path;
    return row.classList.contains('rsec') || row.dataset.dir !== undefined ? p : (parentRef(p) ?? p);
  }
  if (at.closest('.rsec')) return null;
  let root: string | null = null;
  for (const r of tree.querySelectorAll<HTMLElement>('.rsec[data-path]')) {
    if (root === null || r.getBoundingClientRect().top <= y) root = r.dataset.path ?? root;
  }
  return root;
}

let marked: HTMLElement | null = null;
/** 놓을 폴더 줄을 칠한다(보이는 줄일 때). */
function markInto(dir: string | null): void {
  marked?.classList.remove('drop-into');
  marked = dir ? document.querySelector<HTMLElement>(`[data-probe="files.tree"] [data-path="${CSS.escape(dir)}"]`) : null;
  marked?.classList.add('drop-into');
}

function decide(x: number, y: number): Decision {
  if (!drag) return null;
  // 파일 트리는 메인 창에만 있다.
  const dir = drag.win === window ? treeDropDir(x, y) : null;
  if (dir && drag.source === 'finder') return { kind: 'copy', dir };
  if (dir) return drag.mover?.movable(drag.paths, dir).length ? { kind: 'move', dir } : null;
  const target = fileDropTarget(drag.win, x, y);
  if (!target) return null;
  const device = deviceIn(target.gid);
  // 파일 트리의 줄은 기기가 다른 프로젝트의 칸에 놓을 수 없다.
  if (drag.source === 'tree' && drag.paths.some((p) => deviceOf(p) !== device)) return null;
  const tab = liveIn(target.gid);
  if (drag.shift && tab && accepts(drag, tab, device)) return { kind: 'insert', tab };
  return { kind: 'open', gid: target.gid, zone: target.zone };
}

function placeZone(tab: LiveTab, text: string, report: boolean): void {
  const win = windowById(findTab(state, tab.tabId)?.window ?? null);
  const el = win?.document.querySelector(`[data-session-tab="${tab.tabId}"]`);
  const term = el?.getBoundingClientRect();
  if (!el || !term) return;
  zone ??= el.ownerDocument.body.appendChild(Object.assign(document.createElement('div'), { className: 'file-insert-zone' }));
  zone.dataset.probe = report ? 'drop.report' : 'drop.insert';
  zone.classList.toggle('report', report);
  zone.textContent = text;
  Object.assign(zone.style, {
    left: `${term.left + INSET}px`,
    top: `${term.top + INSET}px`,
    width: `${Math.max(0, term.width - 2 * INSET)}px`,
    height: `${Math.max(0, term.height - 2 * INSET)}px`,
  });
}

function hideZone(): void {
  clearTimeout(reportTimer);
  zone?.remove();
  zone = null;
}

/** 넣지 못한 결과를 그 터미널 자리에 잠깐 띄운다(실패가 조용히 지나가지 않게). */
function report(tab: LiveTab, message: string): void {
  placeZone(tab, message, true);
  reportTimer = setTimeout(hideZone, REPORT_MS);
}

function takesShift(gid: string): boolean {
  const tab = liveIn(gid);
  return !!drag && !!tab && accepts(drag, tab, deviceIn(gid));
}

function render(d: Decision): void {
  markInto(d?.kind === 'copy' || d?.kind === 'move' ? d.dir : null);
  if (d?.kind === 'copy' || d?.kind === 'move') {
    showFileDrop(null);
    hideZone();
    return;
  }
  if (d?.kind === 'insert') {
    showFileDrop(null);
    placeZone(d.tab, t('shell.drop.insert'), false);
    return;
  }
  hideZone();
  showFileDrop(d ? { gid: d.gid, zone: d.zone, prompt: d.zone === 'center' && takesShift(d.gid) } : null);
}

function clear(): void {
  markInto(null);
  showFileDrop(null);
  hideZone();
  drag = null;
}

/** 끌기를 시작한다(Finder의 들어옴, 트리 줄 끌기의 시작). */
export function beginFileDrag(source: DragSource, paths: string[], dirs: boolean[], shift: boolean, mover?: Mover, win: AppWindow = window): void {
  clearTimeout(reportTimer);
  drag = { source, win, paths, dirs, shift, mover };
}

/** 끄는 중. 좌표는 창 안 CSS 픽셀이다. */
export function moveFileDrag(x: number, y: number, shift: boolean): void {
  if (!drag) return;
  drag.shift ||= shift;
  render(decide(x, y));
}

/** 끌기를 놓지 않고 끝낸다(창 밖으로 나감, Esc). */
export function cancelFileDrag(): void {
  clear();
}

/** 놓는다. Finder는 놓는 순간의 경로를 다시 준다. */
export async function endFileDrag(x: number, y: number, shift: boolean, paths?: string[], dirs?: boolean[]): Promise<void> {
  if (!drag) return;
  drag.shift ||= shift;
  if (paths) Object.assign(drag, { paths, dirs: dirs ?? paths.map(() => false) });
  const d = decide(x, y);
  const { source, win, paths: all, dirs: kinds, mover } = drag;
  clear();
  if (d?.kind === 'insert') {
    const failed = source === 'finder' ? await d.tab.dropFiles(all, kinds) : (d.tab.insertPaths(all), null);
    if (failed) report(d.tab, failed);
    return;
  }
  if (d?.kind === 'copy') {
    // 원격 폴더면 올려 복사한다.
    await place(async (replace) => {
      await (deviceOf(d.dir) === LOCAL ? fsCopy(all, d.dir, replace) : uploadInto(all, d.dir, replace));
    });
    return;
  }
  if (d?.kind === 'move') {
    if (mover) await place((replace) => mover.moveInto(all, d.dir, replace));
    return;
  }
  // 칸 밖에 놓아도 놓은 창에 연다.
  setFocusWindow(windowIdOf(win));
  open(source, all, kinds, d);
}

/** 같은 이름이 있어 거절됐으면 그 이름들. */
function takenNames(e: unknown): string[] | null {
  const data = e instanceof AppError ? (e.data as { reason?: string; names?: string[] } | undefined) : undefined;
  return data?.reason === 'exists' && Array.isArray(data.names) ? data.names : null;
}

const failed = (e: unknown) => void toast({ kind: 'error', message: t('files.failed', [e instanceof Error ? e.message : String(e)]) });

/** 폴더에 놓는다(복사나 옮기기). 같은 이름이 있으면 바꿀지 묻고, 바꾸면 있던 것은 휴지통으로 간다(spec/02 6.3절). */
async function place(put: (replace: boolean) => Promise<void>): Promise<void> {
  try {
    await put(false);
    return;
  } catch (e) {
    const names = takenNames(e);
    if (!names) return failed(e);
    const pick = await confirm({
      title: t('files.dropExists', [names.join(', ')]),
      actions: [
        { id: 'cancel', label: t('shell.common.cancel') },
        { id: 'replace', label: t('files.replace'), primary: true },
      ],
      probe: 'files.drop.exists',
    });
    if (pick !== 'replace') return;
  }
  await put(true).catch(failed);
}

/** 그냥 놓기: 파일은 탭으로, Finder 폴더는 새 프로젝트로. 트리 줄은 칸 밖에 놓으면 아무 일도 없고, 트리 폴더는 열 것이 없다(VS Code와 같다). */
function open(source: DragSource, paths: string[], dirs: boolean[], d: Decision): void {
  if (source === 'tree' && d?.kind !== 'open') return;
  // 칸 밖에 놓은 파일은 초점 프로젝트에 열린다.
  const device = d?.kind === 'open' ? deviceIn(d.gid) : deviceOf(activePath(state));
  if (source === 'finder' && device !== LOCAL && dirs.includes(false)) void toast({ kind: 'info', message: t('remote.drop') });
  let first = true;
  paths.forEach((p, i) => {
    if (dirs[i]) {
      if (source === 'finder') openWorkspace(p);
      return;
    }
    if (deviceOf(p) !== device) return;
    if (d?.kind === 'open' && first) openFileTabIn(p, d.gid, d.zone);
    else openFileTab(p);
    first = false;
  });
}

interface DragPayload {
  phase: 'enter' | 'over' | 'drop' | 'leave';
  /** 끄는 자리의 새 창 id. 메인 창이면 null. */
  window: string | null;
  paths?: string[];
  dirs?: boolean[];
  /** 창 안 포인트(백엔드 drop 모듈). */
  position?: { x: number; y: number };
  shift: boolean;
}

/** 알림 위치(창 안 포인트)를 화면 좌표(CSS 픽셀)로. 화면 배율로만 나눈다 — devicePixelRatio에는 레티나 배율까지 들어 있다. */
export function dropPoint(position: { x: number; y: number } | undefined): { x: number; y: number } {
  const z = zoom();
  return { x: (position?.x ?? 0) / z, y: (position?.y ?? 0) / z };
}

let started = false;

/** Finder 끌어 놓기 알림을 한 번 건다(앱이 뜰 때). */
export function listenFileDrops(): void {
  if (started) return;
  started = true;
  listen<DragPayload>('drop:drag', (e) => {
    const p = e.payload;
    const { x, y } = dropPoint(p.position);
    switch (p.phase) {
      case 'enter':
        beginFileDrag('finder', p.paths?.map(readRef) ?? [], p.dirs ?? [], p.shift, undefined, windowById(p.window));
        moveFileDrag(x, y, p.shift);
        break;
      case 'over':
        moveFileDrag(x, y, p.shift);
        break;
      case 'drop':
        void endFileDrag(x, y, p.shift, p.paths?.map(readRef), p.dirs);
        break;
      case 'leave':
        cancelFileDrag();
        break;
    }
  }).catch(() => {
    started = false;
  });
}
