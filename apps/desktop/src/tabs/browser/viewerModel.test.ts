import { describe, expect, it } from 'vitest';
import type { SessionListItem } from '@agentbridge/ui/protocol';
import { navStep, type NavState } from '@agentbridge/ui/viewerNav';
import {
  acceptPick,
  acceptRect,
  barEnabled,
  docRelativePath,
  escapeTarget,
  fileCandidates,
  pageWidth,
  placePanel,
  registeredPath,
  webCandidates,
} from './viewerModel';

const el = { line: 3, lineIsAncestor: false, selector: 'p', tag: 'p', text: 'x' };
const rect = { x: 10, y: 20, w: 30, h: 40 };
const session = (over: Partial<SessionListItem>): SessionListItem =>
  ({ sessionId: 's', model: 'claude', running: true, cwd: '/repo', activity: 'idle', ...over }) as SessionListItem;

describe('요소 선택 받기', () => {
  // 잡는 결함: 읽기 모드이거나 호스트가 페이지를 아직 확인하지 않았는데 페이지가 보낸 요소를 받아 보내기를 연다(spec/02 5.2절). 모양이 틀린 값도 막는다.
  it('accepts a pick only in agent mode on a confirmed page with a well-formed element', () => {
    expect(acceptPick({ agent: true, ready: true }, { el, rect })).toEqual({ el, rect });
    expect(acceptPick({ agent: false, ready: true }, { el, rect })).toBeNull();
    expect(acceptPick({ agent: true, ready: false }, { el, rect })).toBeNull();
    expect(acceptPick({ agent: true, ready: true }, { el: { ...el, line: -1 }, rect })).toBeNull();
    expect(acceptPick({ agent: true, ready: true }, { el, rect: { ...rect, w: NaN } })).toBeNull();
    expect(acceptRect({ agent: true, ready: true }, { rect })).toEqual(rect);
    expect(acceptRect({ agent: false, ready: true }, { rect })).toBeNull();
  });

  // 잡는 결함: Esc가 한 번에 두 겹을 닫거나 읽기 모드에서도 무언가를 닫는다(spec/02 5.2절).
  it('closes one layer per Esc: session picker, then panel, then agent mode', () => {
    expect(escapeTarget({ picker: true, panel: true, agent: true })).toBe('picker');
    expect(escapeTarget({ picker: false, panel: true, agent: true })).toBe('panel');
    expect(escapeTarget({ picker: false, panel: false, agent: true })).toBe('agent');
    expect(escapeTarget({ picker: false, panel: false, agent: false })).toBeNull();
  });
});

describe('보낼 세션 후보', () => {
  // 잡는 결함: 끝난 세션·셸·다른 폴더(접두사만 같은 폴더 포함)의 세션이 후보에 든다(spec/02 5.2절). 일반 페이지는 폴더 조건이 없다.
  it('keeps running harness sessions whose cwd contains the page', () => {
    const all = [
      session({ sessionId: 'a', cwd: '/repo' }),
      session({ sessionId: 'b', cwd: '/repo/docs' }),
      session({ sessionId: 'closed', running: false }),
      session({ sessionId: 'shell', model: null }),
      session({ sessionId: 'other', cwd: '/repo/do' }), // 접두사만 같은 폴더
      session({ sessionId: 'inner', cwd: '/repo/docs/deep' }),
    ];
    expect(fileCandidates(all, '/repo/docs/a.html').map((s) => s.sessionId)).toEqual(['a', 'b']);
    expect(webCandidates(all).map((s) => s.sessionId)).toEqual(['a', 'b', 'other', 'inner']);
  });

  it('writes the doc path relative to the session cwd, absolute when outside it', () => {
    expect(docRelativePath('/repo', '/repo/docs/a.html')).toBe('docs/a.html');
    expect(docRelativePath('/repo/', '/repo/a.html')).toBe('a.html');
    expect(docRelativePath('/repo', '/other/a.html')).toBe('/other/a.html');
  });
});

describe('패널 배치와 하단 바', () => {
  // 잡는 결함: 가장자리 요소를 눌렀을 때 패널이 뷰어 밖으로 나가거나, 배율을 곱하지 않아 요소와 어긋난다(spec/02 5.2·5.3절).
  it('places the panel under the element scaled by zoom and keeps it inside the stage', () => {
    const base = { frame: { left: 0, top: 0 }, stage: { width: 800, height: 600 }, panel: { width: 296, height: 170 } };
    expect(placePanel({ ...base, rect, zoom: 100 })).toEqual({ x: 10, y: 66 });
    expect(placePanel({ ...base, rect, zoom: 200 })).toEqual({ x: 20, y: 126 });
    expect(placePanel({ ...base, rect: { x: 790, y: 590, w: 5, h: 5 }, zoom: 100 })).toEqual({ x: 800 - 296 - 4, y: 600 - 170 - 4 });
    expect(placePanel({ ...base, rect: { x: -50, y: -50, w: 1, h: 1 }, zoom: 100 })).toEqual({ x: 4, y: 4 });
  });

  it('shows the page width as tab width divided by zoom', () => {
    expect(pageWidth(800, 100)).toBe(800);
    expect(pageWidth(800, 50)).toBe(1600);
    expect(pageWidth(800, 200)).toBe(400);
  });

  // 잡는 결함: 기동 중·서버 실패에 이동·배율이 켜져 있거나, 대상 없음에서 뒤로가 막히거나, 패널이 열린 채 이동할 수 있다(spec/02 5.3절).
  it('enables the bar buttons per page state', () => {
    const two = navStepAt(['/a.html', '/b.html']);
    const input = { pageState: '' as const, panelOpen: false, nav: two, ready: true, zoom: 100 };
    expect(barEnabled(input)).toEqual({ back: true, fwd: false, reload: true, zoomOut: true, zoom: true, zoomIn: true });
    expect(barEnabled({ ...input, panelOpen: true })).toMatchObject({ back: false, fwd: false, reload: false });
    expect(barEnabled({ ...input, pageState: 'loading' })).toEqual({ back: false, fwd: false, reload: false, zoomOut: false, zoom: false, zoomIn: false });
    expect(barEnabled({ ...input, pageState: 'serverError' })).toMatchObject({ back: false, reload: false, zoom: false });
    expect(barEnabled({ ...input, pageState: 'missing' })).toEqual({ back: true, fwd: false, reload: false, zoomOut: false, zoom: false, zoomIn: false });
    expect(barEnabled({ ...input, zoom: 25 })).toMatchObject({ zoomOut: false, zoomIn: true });
    expect(barEnabled({ ...input, zoom: 200 })).toMatchObject({ zoomOut: true, zoomIn: false });
    expect(barEnabled({ ...input, nav: { ...two, off: true } })).toMatchObject({ reload: false });
  });
});

function navStepAt(urls: string[]): NavState {
  let s: NavState = { stack: [], idx: -1, off: false, expect: null };
  for (const url of urls) s = navStep(s, { k: 'at', url, full: true }).s;
  return s;
}

describe('registeredPath', () => {
  // 잡는 결함: 실제 뿌리와 이름만 앞부분이 같은 폴더(`/real/repo2`)까지 등록 뿌리 아래로 바꾸거나, 실제 뿌리 밖을 가리키는 파일을 억지로 뿌리 아래로 옮긴다.
  it('maps only paths under the real root back to the registered root', () => {
    expect(registeredPath('/real/repo/docs/a.html', '/real/repo', '/link/repo')).toBe('/link/repo/docs/a.html');
    expect(registeredPath('/real/repo/docs/a.html', '/real/repo/', '/link/repo/')).toBe('/link/repo/docs/a.html');
    expect(registeredPath('/real/repo2/a.html', '/real/repo', '/link/repo')).toBe('/real/repo2/a.html');
    expect(registeredPath('/elsewhere/a.html', '/real/repo', '/link/repo')).toBe('/elsewhere/a.html');
    expect(registeredPath('/real/repo/a.html', null, '/link/repo')).toBe('/real/repo/a.html');
  });
});
