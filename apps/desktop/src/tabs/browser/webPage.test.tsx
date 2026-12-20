// 일반 웹 페이지(자식 웹뷰): 보일 때 만들기, 오버레이가 덮을 때 사진으로 바꾸기, 짚은 요소 받기, 웹 프로세스 죽음. 백엔드 명령은 가짜다.
import { render } from 'solid-js/web';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createSignal } from 'solid-js';

const m = vi.hoisted(() => ({
  calls: [] as string[],
  handler: null as null | ((e: unknown) => void),
  snapshot: vi.fn(),
  navigate: vi.fn(),
  setPick: vi.fn(),
  pushRecord: vi.fn(),
  resetRecords: vi.fn(),
  grant: vi.fn(),
  owner: undefined as { sessionId: string } | undefined,
  open: vi.fn(),
  closeView: vi.fn(),
  state: { sessions: {} as Record<string, unknown[]> },
  setOverlay: null as null | ((v: boolean) => void),
  setDialog: null as null | ((v: object | undefined) => void),
  setRects: null as null | ((r: Array<{ x: number; y: number; width: number; height: number }>) => void),
  /** 켜 두면 자리 잡기(setBounds)가 풀어 줄 때까지 끝나지 않는다(빠른 탭 전환을 흉내 낸다). */
  gate: null as null | Promise<void>,
  seqs: [] as Array<[string, number]>,
  toast: vi.fn(),
  history: vi.fn(),
  /** browser_state가 답하는 웹뷰 상태. */
  page: null as unknown,
}));

vi.mock('./api', () => ({
  subscribe: async () => undefined,
  onEvents: (_id: string, fn: (e: unknown) => void) => {
    m.handler = fn;
    return () => undefined;
  },
  open: (o: unknown) => {
    m.calls.push('open');
    return m.open(o);
  },
  setBounds: async (_id: string, _b: unknown, seq: number) => {
    m.calls.push('bounds');
    m.seqs.push(['bounds', seq]);
    await m.gate;
  },
  setVisible: async (_id: string, v: boolean, seq: number) => {
    m.calls.push(v ? 'show' : 'hide');
    m.seqs.push([v ? 'show' : 'hide', seq]);
  },
  snapshot: (...a: unknown[]) => {
    m.calls.push('snapshot');
    return m.snapshot(...a);
  },
  navigate: m.navigate,
  call: m.setPick,
  reload: async () => undefined,
  history: m.history,
  state: async () => m.page,
  close: m.closeView,
}));
vi.mock('./pickerScript', () => ({ worldScript: async () => 'WORLD', pageScript: () => 'PAGE' }));
vi.mock('./agent/owners', () => ({ agentTabId: () => 't1', grant: m.grant, ownerOf: () => m.owner }));
vi.mock('./agent/dialog', () => {
  const [dialog, setDialog] = createSignal<object | undefined>();
  m.setDialog = setDialog;
  return { dialogOf: () => dialog(), startDialogEvents: async () => {}, onDialog: () => () => {}, answerDialog: async () => {} };
});
vi.mock('./agent/records', () => ({ pushRecord: m.pushRecord, resetRecords: m.resetRecords }));
vi.mock('./MoreMenu', () => ({ MoreMenu: () => null }));
vi.mock('../../overlays', () => {
  const FULL = { x: 0, y: 0, width: 5000, height: 5000 };
  const [rects, setRects] = createSignal<Array<{ x: number; y: number; width: number; height: number }>>([]);
  m.setRects = setRects;
  m.setOverlay = (on) => setRects(on ? [FULL] : []);
  // 실제 구현처럼 오버레이 사각형이 웹뷰 자리와 겹칠 때만 참이다.
  const overlayCovers = (r: { x: number; y: number; width: number; height: number }) =>
    rects().some((o) => o.x < r.x + r.width && o.x + o.width > r.x && o.y < r.y + r.height && o.y + o.height > r.y);
  return { overlayCovers, toast: m.toast };
});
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
  m.seqs.length = 0;
  m.gate = null;
  m.handler = null;
  m.snapshot.mockReset().mockResolvedValue('UE5H');
  m.navigate.mockReset().mockResolvedValue(undefined);
  m.setPick.mockReset().mockResolvedValue(undefined);
  m.open.mockReset().mockResolvedValue(undefined);
  m.closeView.mockReset().mockResolvedValue(undefined);
  m.toast.mockReset();
  m.history.mockReset().mockResolvedValue(undefined);
  m.page = { url: 'https://example.com/a', title: '예', canGoBack: true, canGoForward: false, loading: false, progress: 1 };
  m.state.sessions = { [WS]: [session] };
  m.setOverlay!(false);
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

  // 잡는 결함: 에이전트가 백그라운드에 연 탭의 웹뷰가 없어 곧바로 read·click을 할 수 없다.
  it('opens an owned hidden tab with usable fallback bounds', async () => {
    setVisible(false);
    m.owner = { sessionId: 's1' };
    vi.mocked(Element.prototype.getBoundingClientRect).mockReturnValue({ ...STAGE, width: 0, height: 0 });
    await mount();
    expect(m.open).toHaveBeenCalledWith(expect.objectContaining({
      visible: false, bounds: { x: 0, y: 0, width: 1280, height: 800 },
    }));
  });

  // 잡는 결함: 메뉴·확인 창 같은 오버레이가 웹뷰에 가려진다(8.1절 4). 사진 없이 숨기면 빈 칸이 되고, 닫힌 뒤 사진이 남으면 페이지가 멈춰 보인다.
  it('swaps in a snapshot while an overlay is open and restores the live webview after', async () => {
    await mount();
    m.calls.length = 0;
    m.setOverlay!(true);
    await flush();
    expect(m.calls).toEqual(['snapshot', 'hide']);
    expect(host.querySelector<HTMLImageElement>('[data-probe="browser.shot"]')?.src).toBe('data:image/png;base64,UE5H');

    m.calls.length = 0;
    m.setOverlay!(false);
    await flush();
    expect(m.calls).toEqual(['bounds', 'show']);
    expect(host.querySelector('[data-probe="browser.shot"]')).toBeNull();
  });

  it('경고창에서 사진이 멈춰도 마지막 사진을 깔고 웹뷰를 숨긴다', async () => {
    await mount();
    m.setOverlay!(true);
    await flush();
    m.setOverlay!(false);
    await flush();
    m.calls.length = 0;
    let finish!: (value: string) => void;
    m.snapshot.mockImplementationOnce(() => new Promise<string>((resolve) => { finish = resolve; }));
    m.setDialog!({ id: 'd', tab: 't-1', kind: 'alert', message: '메시지' });
    await vi.waitFor(() => expect(m.calls).toContain('hide'), { timeout: 1200, interval: 30 });
    expect(host.querySelector<HTMLImageElement>('[data-probe="browser.shot"]')?.src).toBe('data:image/png;base64,UE5H');
    finish('TEFURQ==');
    await flush();
    expect(host.querySelector<HTMLImageElement>('[data-probe="browser.shot"]')?.src).toBe('data:image/png;base64,UE5H');
  });

  // 잡는 결함: 사용량 툴팁 같은 오버레이가 화면 어디에 뜨든 웹뷰를 사진으로 바꿔 입력 초점을 잃게 한다(실제로 겹칠 때만 바꿔야 한다).
  // 알림이 웹뷰 밑에 깔려 안 보인다(알림 자리와 겹치면 바꿔야 한다).
  it('swaps in a snapshot only for an overlay that actually overlaps the webview', async () => {
    await mount();
    m.calls.length = 0;
    m.setRects!([{ x: 5, y: 700, width: 120, height: 30 }]); // 창 아래쪽 구석의 툴팁
    await flush();
    expect(m.calls).toEqual([]);
    expect(host.querySelector('[data-probe="browser.shot"]')).toBeNull();

    m.setRects!([{ x: 400, y: 300, width: 340, height: 60 }]); // 웹뷰 오른쪽 아래와 겹치는 알림
    await flush();
    expect(m.calls).toEqual(['snapshot', 'hide']);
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
  it('asks the app to focus its tab when the page reports being pressed', async () => {
    const onFocus = vi.fn();
    await mount(vi.fn(), onFocus);
    m.handler!({ type: 'world', id: 't-1', msg: { ab: 'focus' } });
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
    m.handler!({ type: 'world', id: 't-1', msg: { ab: 'pick', el, rect, ref: 'ref_2' } });
    expect(panel.hidden).toBe(false);

    host.querySelector<HTMLElement>('[data-probe="browser.panel.send"]')!.click();
    await flush();
    expect(request).toHaveBeenCalledWith('session.sendPrompt', {
      sessionId: 's1',
      text: '<agentbridge-element>\n문서: https://example.com/a\n선택자: h1\n태그: h1\n텍스트: 제목\n참조: t1 ref_2\n</agentbridge-element>',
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
  it('covers a failed load with the error and its address, and retries that address', async () => {
    await mount();
    m.calls.length = 0;
    m.handler!({ type: 'failed', id: 't-1', domain: 'NSURLErrorDomain', code: -1009, message: 'system text', url: 'https://down.example/x' });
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
    expect(m.closeView).toHaveBeenCalledWith('t-1');
  });

  // 잡는 결함: 요소를 하나 받은 뒤에도 과녁이 켜진 채라 같은 모드에서 위조 선택이 계속 들어온다. 한 번 켠 동안 선택은 하나다.
  it('turns the picking mode off after one element, keeping the panel open', async () => {
    await mount();
    host.querySelector<HTMLElement>('[data-probe="browser.top.target"]')!.click();
    host.querySelector<HTMLElement>('.pk-opt')!.click();
    m.handler!({ type: 'world', id: 't-1', msg: { ab: 'pick', el, rect, ref: 'ref_2' } });
    expect(m.setPick).toHaveBeenLastCalledWith('t-1', 'agent', 'window.__abHost(msg)', { msg: { ab: 'mode', mode: 'read' } });
    expect(host.querySelector<HTMLElement>('[data-probe="browser.panel"]')!.hidden).toBe(false);
    expect(host.querySelector('[data-probe="browser.top.target"]')!.getAttribute('aria-pressed')).toBe('false');

    // 다시 짚으려면 다시 켠다. 켜는 순간 앞 요소의 패널은 닫혀 웹뷰를 가리던 것이 풀린다.
    host.querySelector<HTMLElement>('[data-probe="browser.top.target"]')!.click();
    expect(m.setPick).toHaveBeenLastCalledWith('t-1', 'agent', 'window.__abHost(msg)', { msg: { ab: 'mode', mode: 'agent' } });
    expect(host.querySelector<HTMLElement>('[data-probe="browser.panel"]')!.hidden).toBe(true);
  });

  // 잡는 결함: 패널이 남은 채 과녁을 다시 켜면 웹뷰가 계속 사진으로 덮여 새로 짚을 페이지를 볼 수 없다.
  it('uncovers the page when the target is switched on again after a pick', async () => {
    await mount();
    host.querySelector<HTMLElement>('[data-probe="browser.top.target"]')!.click();
    host.querySelector<HTMLElement>('.pk-opt')!.click();
    m.handler!({ type: 'world', id: 't-1', msg: { ab: 'pick', el, rect, ref: 'ref_2' } });
    await flush();
    expect(host.querySelector('[data-probe="browser.shot"]')).not.toBeNull(); // 패널이 떠 있는 동안은 가린다
    host.querySelector<HTMLElement>('[data-probe="browser.top.target"]')!.click();
    await flush();
    expect(host.querySelector('[data-probe="browser.shot"]')).toBeNull();
    expect(m.calls.at(-1)).not.toBe('hide');
  });

  // 잡는 결함: 백엔드는 요소를 받아 모드를 껐는데 화면이 그 요소를 거절(모양·확인 전)하면 화면의 과녁만 켜진 채 남는다.
  it('turns the target off even when the screen rejects the element the backend consumed', async () => {
    await mount();
    host.querySelector<HTMLElement>('[data-probe="browser.top.target"]')!.click();
    host.querySelector<HTMLElement>('.pk-opt')!.click();
    m.handler!({ type: 'world', id: 't-1', msg: { ab: 'pick', el: { line: 'x' }, rect } });
    expect(host.querySelector<HTMLElement>('[data-probe="browser.panel"]')!.hidden).toBe(true);
    expect(host.querySelector('[data-probe="browser.top.target"]')!.getAttribute('aria-pressed')).toBe('false');
    expect(m.setPick).toHaveBeenLastCalledWith('t-1', 'agent', 'window.__abHost(msg)', { msg: { ab: 'mode', mode: 'read' } });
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
