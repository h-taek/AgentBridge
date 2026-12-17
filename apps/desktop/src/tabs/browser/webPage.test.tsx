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
  open: vi.fn(),
  closeView: vi.fn(),
  state: { sessions: {} as Record<string, unknown[]> },
  setOverlay: null as null | ((v: boolean) => void),
  toast: vi.fn(),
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
  setBounds: async () => {
    m.calls.push('bounds');
  },
  setVisible: async (_id: string, v: boolean) => {
    m.calls.push(v ? 'show' : 'hide');
  },
  snapshot: (...a: unknown[]) => {
    m.calls.push('snapshot');
    return m.snapshot(...a);
  },
  navigate: m.navigate,
  setPick: m.setPick,
  reload: async () => undefined,
  history: async () => undefined,
  state: async () => ({ url: 'https://example.com/a', title: '예', canGoBack: false, canGoForward: false, loading: false }),
  close: m.closeView,
}));
vi.mock('./pickerScript', () => ({ loadPickerScript: async () => 'SCRIPT' }));
vi.mock('../../overlays', () => {
  const [overlayOpen, set] = createSignal(false);
  m.setOverlay = set;
  return { overlayOpen, toast: m.toast };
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

async function mount(onReport = vi.fn()) {
  host = document.createElement('div');
  document.body.append(host);
  dispose = render(
    () => (
      <WebPage tabId="t-1" workspacePath={WS} url="https://example.com/a" visible={visible()} focused onSubmit={() => undefined} onReport={onReport} />
    ),
    host,
  );
  await flush();
  return onReport;
}

beforeEach(() => {
  m.calls.length = 0;
  m.handler = null;
  m.snapshot.mockReset().mockResolvedValue('UE5H');
  m.navigate.mockReset().mockResolvedValue(undefined);
  m.setPick.mockReset().mockResolvedValue(undefined);
  m.open.mockReset().mockResolvedValue(undefined);
  m.closeView.mockReset().mockResolvedValue(undefined);
  m.toast.mockReset();
  m.state.sessions = { [WS]: [session] };
  m.setOverlay!(false);
  setVisible(true);
});
afterEach(() => {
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
    expect(m.open).toHaveBeenCalledWith(expect.objectContaining({ id: 't-1', url: 'https://example.com/a', pickScript: 'SCRIPT' }));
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

  // 잡는 결함: 읽기 모드에서 페이지가 보낸 요소 정보가 패널을 연다. 에이전트 모드에서는 요소를 받고 세션에 보낼 글에 페이지 주소가 들어가야 한다(spec/02 6.3절).
  it('takes picked elements only in agent mode and sends the page address as the document', async () => {
    const { request } = await import('../../core/client');
    await mount();
    m.handler!({ type: 'pick', id: 't-1', msg: { ab: 'pick', el, rect } });
    const panel = host.querySelector<HTMLElement>('[data-probe="browser.panel"]')!;
    expect(panel.hidden).toBe(true);

    host.querySelector<HTMLElement>('[data-probe="browser.top.target"]')!.click();
    host.querySelector<HTMLElement>('.pk-opt')!.click();
    expect(m.setPick).toHaveBeenLastCalledWith('t-1', true);
    m.handler!({ type: 'pick', id: 't-1', msg: { ab: 'pick', el, rect } });
    expect(panel.hidden).toBe(false);

    host.querySelector<HTMLElement>('[data-probe="browser.panel.send"]')!.click();
    await flush();
    expect(request).toHaveBeenCalledWith('session.sendPrompt', {
      sessionId: 's1',
      text: '<agentbridge-element>\n문서: https://example.com/a\n선택자: h1\n태그: h1\n텍스트: 제목\n</agentbridge-element>',
    });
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
    m.handler!({ type: 'pick', id: 't-1', msg: { ab: 'pick', el, rect } });
    expect(m.setPick).toHaveBeenLastCalledWith('t-1', false);
    expect(host.querySelector<HTMLElement>('[data-probe="browser.panel"]')!.hidden).toBe(false);
    expect(host.querySelector('[data-probe="browser.top.target"]')!.getAttribute('aria-pressed')).toBe('false');

    // 다시 짚으려면 다시 켠다. 켜는 순간 앞 요소의 패널은 닫혀 웹뷰를 가리던 것이 풀린다.
    host.querySelector<HTMLElement>('[data-probe="browser.top.target"]')!.click();
    expect(m.setPick).toHaveBeenLastCalledWith('t-1', true);
    expect(host.querySelector<HTMLElement>('[data-probe="browser.panel"]')!.hidden).toBe(true);
  });

  // 잡는 결함: 패널이 남은 채 과녁을 다시 켜면 웹뷰가 계속 사진으로 덮여 새로 짚을 페이지를 볼 수 없다.
  it('uncovers the page when the target is switched on again after a pick', async () => {
    await mount();
    host.querySelector<HTMLElement>('[data-probe="browser.top.target"]')!.click();
    host.querySelector<HTMLElement>('.pk-opt')!.click();
    m.handler!({ type: 'pick', id: 't-1', msg: { ab: 'pick', el, rect } });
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
    m.handler!({ type: 'pick', id: 't-1', msg: { ab: 'pick', el: { line: 'x' }, rect } });
    expect(host.querySelector<HTMLElement>('[data-probe="browser.panel"]')!.hidden).toBe(true);
    expect(host.querySelector('[data-probe="browser.top.target"]')!.getAttribute('aria-pressed')).toBe('false');
    expect(m.setPick).toHaveBeenLastCalledWith('t-1', false);
  });

  // 잡는 결함: 너무 큰 요소를 짚었는데 말없이 아무 일도 안 일어난다.
  it('tells the user when the picked element was too large', async () => {
    await mount();
    m.handler!({ type: 'pickTooLarge', id: 't-1' });
    expect(m.toast).toHaveBeenCalledWith(expect.objectContaining({ kind: 'warn' }));
  });
});
