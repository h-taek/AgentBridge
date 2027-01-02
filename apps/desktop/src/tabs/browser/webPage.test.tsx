// 일반 웹 페이지(자식 웹뷰): 보일 때 만들기, 보이는 동안 앱 화면에 구멍 내기, 짚은 요소 받기, 웹 프로세스 죽음. 백엔드 명령은 가짜다.
import { render } from 'solid-js/web';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createSignal } from 'solid-js';

const m = vi.hoisted(() => ({
  calls: [] as string[],
  handler: null as null | ((e: unknown) => void),
  setHole: vi.fn(),
  clearHole: vi.fn(),
  navigate: vi.fn(),
  setPick: vi.fn(),
  pushRecord: vi.fn(),
  resetRecords: vi.fn(),
  grant: vi.fn(),
  awake: false,
  live: (() => false) as () => boolean,
  owner: undefined as { sessionId: string } | undefined,
  open: vi.fn(),
  move: vi.fn(),
  /** 페이지가 새 창으로 열어 웹뷰가 이미 있는 탭이다. */
  born: false,
  closeView: vi.fn(),
  state: { sessions: {} as Record<string, unknown[]> },
  setDialog: null as null | ((v: object | undefined) => void),
  /** 켜 두면 자리 잡기(setBounds)가 풀어 줄 때까지 끝나지 않는다(빠른 탭 전환을 흉내 낸다). */
  gate: null as null | Promise<void>,
  seqs: [] as Array<[string, number]>,
  /** 연 페이지가 바로 그려진다. */
  paints: true,
  toast: vi.fn(),
  history: vi.fn(),
  /** browser_state가 답하는 웹뷰 상태. */
  page: null as unknown,
}));

vi.mock('./api', () => ({
  subscribe: async () => undefined,
  onAnyEvent: () => undefined,
  onEvents: (_id: string, fn: (e: unknown) => void) => {
    m.handler = fn;
    return () => undefined;
  },
  open: (o: unknown) => {
    m.calls.push('open');
    if (m.paints) queueMicrotask(() => m.handler?.({ type: 'painted', id: 't-1' }));
    return m.open(o);
  },
  isBorn: () => m.born,
  takeBorn: () => {
    const was = m.born;
    m.born = false;
    return was;
  },
  move: m.move,
  setBounds: async (_id: string, _b: unknown, seq: number) => {
    m.calls.push('bounds');
    m.seqs.push(['bounds', seq]);
    await m.gate;
  },
  setVisible: async (_id: string, v: boolean, live: boolean, seq: number) => {
    m.calls.push(v ? 'show' : live ? 'live' : 'hide');
    m.seqs.push([v ? 'show' : live ? 'live' : 'hide', seq]);
  },
  navigate: m.navigate,
  call: m.setPick,
  reload: async () => undefined,
  history: m.history,
  state: async () => m.page,
  close: m.closeView,
}));
vi.mock('./pickerScript', () => ({ worldScript: async () => 'WORLD', pageScript: () => 'PAGE' }));
vi.mock('./agent/owners', () => ({ onCut: () => () => undefined, agentTabId: () => 't1', grant: m.grant, ownerOf: () => m.owner, isAwake: () => m.awake, isLive: () => m.live() }));
vi.mock('./agent/ownersStore', () => ({ loadOwners: () => Promise.resolve() }));
vi.mock('./agent/dialog', () => {
  const [dialog, setDialog] = createSignal<object | undefined>();
  m.setDialog = setDialog;
  return { dialogOf: () => dialog(), startDialogEvents: async () => {}, onDialog: () => () => {}, answerDialog: async () => {} };
});
vi.mock('./agent/records', () => ({ pushRecord: m.pushRecord, resetRecords: m.resetRecords }));
vi.mock('./MoreMenu', () => ({ MoreMenu: () => null }));
vi.mock('../../overlays', () => ({ toast: m.toast }));
vi.mock('./layer', () => ({ setHole: m.setHole, clearHole: m.clearHole }));
vi.mock('../../core/client', () => ({ request: vi.fn(async () => ({})), on: () => () => undefined, onReady: () => () => undefined }));
vi.mock('../../state/store', () => ({ state: m.state }));

const { WebPage } = await import('./WebPage');

const WS = '/repo';
const session = { sessionId: 's1', model: 'claude', running: true, activity: 'idle', title: '작업', cwd: '/elsewhere' };
const el = { line: 0, lineIsAncestor: true, selector: 'h1', tag: 'h1', text: '제목' };
const rect = { x: 1, y: 2, w: 3, h: 4 };

let dispose: (() => void) | null = null;
let host: HTMLElement;
const [visible, setVisible] = createSignal(true);

async function flush() {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
}

async function mount(onReport = vi.fn(), onFocus?: () => void) {
  host = document.createElement('div');
  document.body.append(host);
  dispose = render(
    () => (
      <WebPage tabId="t-1" workspacePath={WS} url="https://example.com/a" visible={visible()} focused onSubmit={() => undefined} onReport={onReport} onFocus={onFocus} />
    ),
    host,
  );
  await flush();
  return onReport;
}

// jsdom은 모든 요소의 사각형이 0이다. 웹뷰 자리를 (100,100)에서 400×300으로 둔다.
const STAGE = { left: 100, top: 100, right: 500, bottom: 400, width: 400, height: 300, x: 100, y: 100, toJSON: () => ({}) };
beforeEach(() => {
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue(STAGE);
  m.calls.length = 0;
  m.owner = undefined;
  m.awake = false;
  m.live = () => false;
  m.seqs.length = 0;
  m.gate = null;
  m.handler = null;
  m.setHole.mockReset();
  m.clearHole.mockReset().mockResolvedValue(undefined);
  m.paints = true;
  m.navigate.mockReset().mockResolvedValue(undefined);
  m.setPick.mockReset().mockResolvedValue(undefined);
  m.open.mockReset().mockResolvedValue(undefined);
  m.move.mockReset().mockResolvedValue(undefined);
  m.born = false;
  m.closeView.mockReset().mockResolvedValue(undefined);
  m.toast.mockReset();
  m.history.mockReset().mockResolvedValue(undefined);
  m.page = { url: 'https://example.com/a', title: '예', canGoBack: true, canGoForward: false, loading: false, progress: 1 };
  m.state.sessions = { [WS]: [session] };
  m.setDialog!(undefined);
  setVisible(true);
});
afterEach(() => {
  vi.restoreAllMocks();
  dispose?.();
  dispose = null;
  host.remove();
});

describe('WebPage', () => {
  // 잡는 결함: 보이지 않는 탭(되살린 탭)이 웹뷰를 미리 만들어 자원을 쓰거나, 처음 주소·짚기 스크립트 없이 만든다(계획 4.4절).
  it('creates the webview on first visibility with the address and the pick script', async () => {
    setVisible(false);
    await mount();
    expect(m.open).not.toHaveBeenCalled();
    setVisible(true);
    await flush();
    expect(m.open).toHaveBeenCalledWith(expect.objectContaining({ id: 't-1', url: 'https://example.com/a', worldScript: 'WORLD', pageScript: 'PAGE' }));
  });

  // 잡는 결함: 페이지가 새 창으로 연 탭이 웹뷰를 또 만들어, 원래 페이지와 이어진 웹뷰가 화면에 나오지 않는다. 뒤에 열려도 바로 넘겨받는다.
  it('takes over the webview of a page-opened tab instead of creating one', async () => {
    setVisible(false);
    m.born = true;
    await mount();
    expect(m.open).not.toHaveBeenCalled();
    expect(m.calls).toEqual(['hide']);
    setVisible(true);
    await flush();
    m.handler!({ type: 'painted', id: 't-1' });
    expect(m.setHole).toHaveBeenCalled();
  });

  // 잡는 결함: 에이전트가 백그라운드에 연 탭의 웹뷰가 없어 곧바로 read·click을 할 수 없다.
  // 잡는 결함: 탭 자리가 화면 화소에 어긋난 채 구멍을 내, 웹 페이지 가장자리에 반쯤 칠해진 가는 선이 보인다. 화소 비율 2라 0.5 단위다.
  it('aligns the page to device pixels', async () => {
    vi.stubGlobal('devicePixelRatio', 2);
    vi.mocked(Element.prototype.getBoundingClientRect).mockReturnValue({ ...STAGE, left: 100.2, top: 60.3, width: 400.2, height: 339.8 });
    await mount();
    expect(m.open).toHaveBeenCalledWith(expect.objectContaining({ bounds: { x: 100, y: 60.5, width: 400.5, height: 339.5 } }));
    vi.unstubAllGlobals();
  });

  it('opens a hidden tab the agent uses with usable fallback bounds', async () => {
    setVisible(false);
    m.awake = true;
    vi.mocked(Element.prototype.getBoundingClientRect).mockReturnValue({ ...STAGE, width: 0, height: 0 });
    await mount();
    expect(m.open).toHaveBeenCalledWith(expect.objectContaining({
      visible: false, bounds: { x: 0, y: 0, width: 1280, height: 800 },
    }));
  });

  // 잡는 결함: 웹뷰가 보이는데 앱 화면 바탕에 그 자리 구멍을 내지 않아 페이지가 앱 바탕 밑에 가려 어둡게 보이거나, 숨긴 뒤에도 구멍이
  // 남아 창 뒤가 비친다. 위에 뜬 면(경고창 등)이 생겨도 웹뷰를 숨기지 않는다 — 면은 앱 화면이 웹뷰 위에 그린다.
  // 기대값 출처: spec/03 데스크톱 절(브라우저 탭 웹뷰는 앱 화면 아래, 패널이 떠도 숨기지 않는다).
  it('cuts its place out of the app while shown and keeps the live webview under overlays', async () => {
    await mount();
    expect(m.setHole).toHaveBeenLastCalledWith(window, 't-1', expect.objectContaining({ x: 100, y: 100, width: 400, height: 300 }));
    m.calls.length = 0;
    m.setDialog!({ id: 'd', tab: 't-1', kind: 'alert', message: '메시지' });
    await flush();
    expect(m.calls).not.toContain('hide');
    setVisible(false);
    await flush();
    expect(m.clearHole).toHaveBeenCalledWith('t-1');
    expect(m.calls).toContain('hide');
  });

  // 잡는 결함: 새 탭의 페이지가 그려지기 전에 구멍을 내 빈 웹뷰(시스템이 밝은 모드면 흰색)가 번쩍인다.
  it('does not uncover a new tab before its page has painted', async () => {
    m.paints = false;
    await mount();
    expect(m.calls).toContain('show');
    expect(m.setHole).not.toHaveBeenCalled();
    m.handler!({ type: 'painted', id: 't-1' });
    expect(m.setHole).toHaveBeenLastCalledWith(window, 't-1', expect.objectContaining({ x: 100, y: 100, width: 400, height: 300 }));
  });

  // 잡는 결함: 구멍이 닫힌 장이 나오기 전에 웹뷰를 숨기거나 닫아, 뚫린 구멍으로 창 바탕이 한 장 비친다.
  it('puts the webview away only after its hole has closed', async () => {
    await mount();
    let closed!: () => void;
    m.clearHole.mockReturnValue(new Promise<void>((r) => (closed = r)));
    setVisible(false);
    await flush();
    expect(m.calls).not.toContain('hide');
    closed();
    await flush();
    expect(m.calls).toContain('hide');

    m.clearHole.mockReturnValue(new Promise<void>((r) => (closed = r)));
    dispose!();
    dispose = null;
    await flush();
    expect(m.closeView).not.toHaveBeenCalled();
    closed();
    await flush();
    expect(m.closeView).toHaveBeenCalledWith('t-1');
  });

  // 잡는 결함: 탭을 빠르게 바꿀 때 자리 잡기를 기다리던 앞 요청이 뒤늦게 이미 숨긴 웹뷰를 다시 보이게 한다. 뒤 요청의 번호가 더 커서
  // 백엔드도 앞 요청을 버릴 수 있다.
  it('does not show the webview again after a newer request hid it', async () => {
    await mount();
    setVisible(false);
    await flush();
    let release!: () => void;
    m.gate = new Promise<void>((r) => (release = r));
    m.calls.length = 0;
    m.seqs.length = 0;
    setVisible(true); // 자리 잡기에서 멈춘다
    await flush();
    setVisible(false); // 다른 탭으로 바뀐다
    await flush();
    release();
    await flush();
    expect(m.calls).toEqual(['bounds', 'hide']);
    const [bounds, hide] = m.seqs;
    expect(hide[1]).toBeGreaterThan(bounds[1]);
  });

  // 잡는 결함: 웹 페이지를 눌러도 앱이 그 탭·워크스페이스로 초점을 옮기지 않는다(자식 웹뷰 위의 클릭은 앱 화면이 받지 못한다).
  // 에이전트의 클릭도 페이지에는 누름이라, 페이지가 알린 초점으로는 옮기지 않는다(탭이 앞으로 튀어나온다).
  it('focuses its tab when the user presses the page, not when the page says so', async () => {
    const onFocus = vi.fn();
    await mount(vi.fn(), onFocus);
    m.handler!({ type: 'world', id: 't-1', msg: { ab: 'focus' } });
    expect(onFocus).not.toHaveBeenCalled();
    m.handler!({ type: 'pressed', id: 't-1' });
    expect(onFocus).toHaveBeenCalledTimes(1);
  });

  // 잡는 결함: 읽기 모드에서 페이지가 보낸 요소 정보가 패널을 연다. 에이전트 모드에서는 요소를 받고 세션에 보낼 글에 페이지 주소가 들어가야 한다(spec/02 6.3절).
  it('takes picked elements only in agent mode and sends the page address as the document', async () => {
    const { request } = await import('../../core/client');
    await mount();
    m.handler!({ type: 'world', id: 't-1', msg: { ab: 'pick', el, rect, ref: 'ref_2' } });
    const panel = host.querySelector<HTMLElement>('[data-probe="browser.panel"]')!;
    expect(panel.hidden).toBe(true);

    host.querySelector<HTMLElement>('[data-probe="browser.top.target"]')!.click();
    host.querySelector<HTMLElement>('.pk-opt')!.click();
    expect(m.setPick).toHaveBeenLastCalledWith('t-1', 'agent', 'window.__abHost(msg)', { msg: { ab: 'mode', mode: 'agent' } });
    // 과녁을 켠 채 페이지를 새로 불러오면 새 페이지에서도 켠다.
    m.setPick.mockClear();
    m.handler!({ type: 'load', id: 't-1', phase: 'started', url: 'https://example.com/a' });
    m.handler!({ type: 'load', id: 't-1', phase: 'finished', url: 'https://example.com/a' });
    expect(m.setPick).toHaveBeenCalledWith('t-1', 'agent', 'window.__abHost(msg)', { msg: { ab: 'mode', mode: 'agent' } });
    // 과녁을 켠 채 화면 크기를 바꾸면 페이지가 새 배율로 테두리를 그린다.
    m.handler!({ type: 'layout', id: 't-1', x: 0, y: 0, zoom: 0.35 });
    expect(m.setPick).toHaveBeenLastCalledWith('t-1', 'agent', 'window.__abHost(msg)', { msg: { ab: 'scale', scale: 0.35 } });
    m.handler!({ type: 'world', id: 't-1', msg: { ab: 'pick', el, rect, ref: 'ref_2' } });
    expect(panel.hidden).toBe(false);

    host.querySelector<HTMLElement>('[data-probe="browser.panel.send"]')!.click();
    await flush();
    expect(request).toHaveBeenCalledWith('session.sendPrompt', {
      sessionId: 's1',
      text: '<ergane-element>\n문서: https://example.com/a\n선택자: h1\n태그: h1\n텍스트: 제목\n참조: t1 ref_2\n</ergane-element>',
    });
    expect(m.grant).toHaveBeenCalledWith('t-1', { sessionId: 's1' });
  });

  // 잡는 결함: 웹 프로세스가 죽었는데 안내 없이 빈 화면이 남거나, '다시 불러오기'가 마지막 주소로 가지 않는다(8.1절 6).
  it('hides the dead webview and reloads the last address on request', async () => {
    await mount();
    m.calls.length = 0;
    m.handler!({ type: 'dead', id: 't-1' });
    await flush();
    expect(host.querySelector('[data-probe="browser.state"]')?.getAttribute('data-state')).toBe('dead');
    expect(m.calls).toContain('hide');
    host.querySelector<HTMLElement>('[data-probe="browser.state.retry"]')!.click();
    expect(m.navigate).toHaveBeenCalledWith('t-1', 'https://example.com/a');
    await flush();
    expect(host.querySelector('[data-probe="browser.state"]')).toBeNull();
  });

  // 잡는 결함: 이동이 실패해도 앞 페이지가 그대로 보여 끊긴 줄 모르거나, 다시 불러오기가 열려던 주소가 아니라 앞 페이지를 다시 연다
  // (spec/02 6.3절).
  it.each([
    { domain: 'NSURLErrorDomain', code: -1009, message: 'system text' },
    { domain: 'WebView2', code: 11, message: '' },
  ])('covers a failed load with the error and its address, and retries that address ($domain)', async ({ domain, code, message }) => {
    await mount();
    m.calls.length = 0;
    m.handler!({ type: 'failed', id: 't-1', domain, code, message, url: 'https://down.example/x' });
    await flush();
    const box = host.querySelector('[data-probe="browser.state"]')!;
    expect(box.getAttribute('data-state')).toBe('loadFailed');
    // 자주 나는 연결 오류는 웹 엔진의 시스템 언어 문구가 아니라 앱 언어(시험은 영어)의 문구다.
    expect(box.textContent).toContain('The Internet connection appears to be offline.');
    expect(box.textContent).not.toContain('system text');
    expect(m.calls).toContain('hide');
    expect(host.querySelector<HTMLInputElement>('[data-probe="browser.top.url"] input')!.value).toBe('https://down.example/x');
    host.querySelector<HTMLElement>('[data-probe="browser.state.retry"]')!.click();
    expect(m.navigate).toHaveBeenCalledWith('t-1', 'https://down.example/x');
    await flush();
    expect(host.querySelector('[data-probe="browser.state"]')).toBeNull();
  });

  // 잡는 결함: 실패 화면에서 뒤로를 누르면 웹뷰 기록이 한 번 더 뒤로 가 실패 전 페이지를 건너뛰거나, 다음 이동이 시작돼도 실패 화면이
  // 남는다(Safari: 뒤로는 실패 전 페이지).
  it('leaves the failure for the page before it on back, and on the next navigation', async () => {
    await mount();
    m.handler!({ type: 'failed', id: 't-1', message: '오류', url: 'https://down.example/x' });
    await flush();
    host.querySelector<HTMLElement>('[data-probe="browser.top.back"]')!.click();
    await flush();
    expect(host.querySelector('[data-probe="browser.state"]')).toBeNull();
    expect(m.history).not.toHaveBeenCalled();

    m.handler!({ type: 'failed', id: 't-1', message: '오류', url: 'https://down.example/x' });
    await flush();
    m.handler!({ type: 'navStart', id: 't-1' });
    await flush();
    expect(host.querySelector('[data-probe="browser.state"]')).toBeNull();
  });

  // 잡는 결함: 불러오는 동안 진행 막대가 없어 되는지 모르거나, 다 불러온 뒤에도 막대가 남는다(spec/02 6.3절).
  it('shows the load progress under the address bar until the page has loaded', async () => {
    await mount();
    const bar = () => host.querySelector<HTMLElement>('[data-probe="browser.top.progress"]');
    // 첫 페이지를 다 불러온 막대가 걷힐 때까지 기다린다.
    await new Promise((r) => setTimeout(r, 300));
    expect(bar()).toBeNull();
    m.page = { url: 'https://example.com/b', title: '', canGoBack: true, canGoForward: false, loading: true, progress: 0.5 };
    m.handler!({ type: 'navStart', id: 't-1' });
    await new Promise((r) => setTimeout(r, 150));
    expect(bar()?.style.width).toBe('50%');
    m.page = { url: 'https://example.com/b', title: '', canGoBack: true, canGoForward: false, loading: false, progress: 1 };
    await new Promise((r) => setTimeout(r, 150));
    expect(bar()?.style.width).toBe('100%');
    await new Promise((r) => setTimeout(r, 300));
    expect(bar()).toBeNull();
  });

  // 잡는 결함: 탭을 닫아도 자식 웹뷰가 남아 화면 위에 떠 있다.
  it('closes the webview when the tab goes away', async () => {
    await mount();
    dispose!();
    dispose = null;
    await flush();
    expect(m.closeView).toHaveBeenCalledWith('t-1');
  });

  // 잡는 결함: 에이전트가 다루는 탭이 가려지면 웹뷰를 숨겨 페이지가 화면을 그리지 않고, 에이전트의 화면 사진에 내용이 빠진다. 반대로
  // 에이전트가 손을 뗀 뒤에도 가려진 페이지가 계속 돈다. 기대값 출처: spec/02 6.10절 '가려진 탭의 페이지'.
  it('keeps a covered page drawing while an agent works in it and stops it afterwards', async () => {
    const [live, setLive] = createSignal(true);
    m.live = live;
    await mount();
    m.calls.length = 0;
    setVisible(false);
    await flush();
    expect(m.calls).toEqual(['live']);
    setLive(false);
    await flush();
    expect(m.calls).toEqual(['live', 'hide']);
  });

  // 잡는 결함: 탭이 보이기 시작해 자리 잡기를 기다리는 사이 탭을 닫으면, 닫힌 뒤에 구멍을 내 지울 곳 없는 구멍이 창에 남는다. 남은
  // 구멍은 다른 탭의 구멍과 겹쳐 페이지 위에 검은 면과 선을 만든다.
  it('does not cut a hole for a tab closed while it was being shown', async () => {
    await mount();
    setVisible(false);
    await flush();
    let release!: () => void;
    m.gate = new Promise<void>((r) => (release = r));
    setVisible(true); // 자리 잡기에서 멈춘다
    await flush();
    dispose!();
    dispose = null;
    m.setHole.mockClear();
    release();
    await flush();
    expect(m.setHole).not.toHaveBeenCalled();
  });

  // 잡는 결함: 패널이 열린 채 과녁이 꺼져 다른 요소를 다시 짚지 못하거나, 패널을 닫아도 과녁이 켜진 채 남는다. 켜진 과녁을 누르면
  // 패널도 닫혀야 한다. 패널이 열린 채 다른 요소를 짚으면 패널이 그 요소로 옮겨 간다.
  // 기대값 출처: spec/02 6.3절(과녁은 패널이 열린 동안 켜져 있고 패널이 닫히면 함께 꺼진다).
  it('keeps the target on while the panel is open and turns both off together', async () => {
    await mount();
    const target = () => host.querySelector('[data-probe="browser.top.target"]')!.getAttribute('aria-pressed');
    const panel = () => host.querySelector<HTMLElement>('[data-probe="browser.panel"]')!;
    host.querySelector<HTMLElement>('[data-probe="browser.top.target"]')!.click();
    host.querySelector<HTMLElement>('.pk-opt')!.click();
    m.handler!({ type: 'world', id: 't-1', msg: { ab: 'pick', el, rect, ref: 'ref_2' } });
    await flush();
    expect(panel().hidden).toBe(false);
    expect(target()).toBe('true');

    m.handler!({ type: 'world', id: 't-1', msg: { ab: 'pick', el: { ...el, selector: 'h2', tag: 'h2' }, rect, ref: 'ref_3' } });
    await flush();
    expect(panel().hidden).toBe(false);
    expect(panel().textContent).toContain('h2');

    panel().querySelector<HTMLElement>('.pk-x')!.click();
    expect(panel().hidden).toBe(true);
    expect(target()).toBe('false');
    expect(m.setPick).toHaveBeenLastCalledWith('t-1', 'agent', 'window.__abHost(msg)', { msg: { ab: 'mode', mode: 'read' } });

    host.querySelector<HTMLElement>('[data-probe="browser.top.target"]')!.click();
    m.handler!({ type: 'world', id: 't-1', msg: { ab: 'pick', el, rect, ref: 'ref_2' } });
    await flush();
    host.querySelector<HTMLElement>('[data-probe="browser.top.target"]')!.click();
    expect(panel().hidden).toBe(true);
    expect(target()).toBe('false');
  });

  // 잡는 결함: 기록이 격리 공간에서 전달되지 않거나 다른 호스트의 기록이 남는다.
  it('records world messages and clears them after a host change', async () => {
    await mount();
    const rec = { type: 'console', text: 'message' };
    m.handler!({ type: 'world', id: 't-1', msg: { type: 'rec', rec } });
    expect(m.pushRecord).toHaveBeenCalledWith('t-1', rec);
    m.page = { url: 'https://other.example/', title: '', canGoBack: true, canGoForward: false, loading: false, progress: 1 };
    m.handler!({ type: 'title', id: 't-1' });
    await flush();
    expect(m.resetRecords).toHaveBeenCalledWith('t-1');
    m.resetRecords.mockClear();
    dispose?.();
    expect(m.resetRecords).toHaveBeenCalledWith('t-1');
  });
});
