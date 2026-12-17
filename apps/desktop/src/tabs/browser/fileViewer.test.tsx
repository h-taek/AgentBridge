// 워크스페이스 HTML 뷰어: core 뷰어 서버 열기·닫기, iframe 메시지 검증, 현재 페이지 확인, 요소 보내기, 파일 변경. core·파일 감시는 가짜다.
import { render } from 'solid-js/web';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({
  request: vi.fn(),
  changed: null as null | ((p: { viewerId: string }) => void),
  fsList: vi.fn(),
  realPath: vi.fn(),
  state: { sessions: {} as Record<string, unknown[]> },
  toast: vi.fn(),
}));

vi.mock('../../core/client', () => ({
  request: m.request,
  on: (method: string, fn: (p: { viewerId: string }) => void) => {
    if (method === 'viewer.fileChanged') m.changed = fn;
    return () => undefined;
  },
  onReady: () => () => undefined,
}));
vi.mock('../../panels/files/api', () => ({ fsList: m.fsList }));
vi.mock('../../state/store', () => ({ state: m.state }));
vi.mock('./api', () => ({ realPath: m.realPath }));

vi.stubGlobal(
  'ResizeObserver',
  class {
    observe() {}
    disconnect() {}
  },
);

const { FileViewer } = await import('./FileViewer');

const WS = '/repo';
const ORIGIN = 'http://127.0.0.1:5555';
const session = { sessionId: 's1', model: 'claude', running: true, activity: 'idle', title: '작업', cwd: WS };
const el = { line: 7, lineIsAncestor: false, selector: '#a', tag: 'p', text: '글' };
const rect = { x: 1, y: 2, w: 3, h: 4 };

let dispose: (() => void) | null = null;
let host: HTMLElement;
let onPage: ReturnType<typeof vi.fn<(file: string) => void>>;
let onLeave: ReturnType<typeof vi.fn<(url: string) => void>>;

async function flush() {
  for (let i = 0; i < 5; i++) await Promise.resolve();
}

async function mount() {
  onPage = vi.fn<(file: string) => void>();
  onLeave = vi.fn<(url: string) => void>();
  host = document.createElement('div');
  document.body.append(host);
  dispose = render(
    () => (
      <FileViewer
        workspacePath={WS}
        file="/repo/docs/a.html"
        root={WS}
        visible
        focused
        onSubmit={() => undefined}
        onPage={onPage}
        onSource={() => undefined}
        onLeave={onLeave}
      />
    ),
    host,
  );
  await flush();
  return host.querySelector('iframe') as HTMLIFrameElement;
}

/** iframe 안 짚기 스크립트가 보낸 것처럼 메시지를 넣는다. */
function fromFrame(frame: HTMLIFrameElement, data: unknown, origin = ORIGIN, source: Window | null = frame.contentWindow) {
  window.dispatchEvent(new MessageEvent('message', { data, origin, source }));
}

/** 새 문서가 떴다: 짚기 스크립트의 준비 신호와 iframe 로드가 함께 온다. */
function navigateTo(frame: HTMLIFrameElement, url: string) {
  fromFrame(frame, { ab: 'ready', url });
  frame.dispatchEvent(new Event('load'));
}

beforeEach(() => {
  m.toast.mockReset();
  m.realPath.mockReset().mockImplementation(async (path: string) => path);
  m.request.mockReset();
  m.state.sessions = { [WS]: [session] };
  m.fsList.mockResolvedValue([{ path: '/repo/docs/a.html' }]);
  m.request.mockImplementation(async (method: string, params: { url?: string }) => {
    if (method === 'viewer.open') return { viewerId: 'v1', url: `${ORIGIN}/docs/a.html` };
    if (method === 'viewer.resolve') return { file: `/repo${params.url}` };
    return {};
  });
});
afterEach(() => {
  dispose?.();
  dispose = null;
  host.remove();
});

describe('FileViewer', () => {
  // 잡는 결함: 웹뷰 출처를 알리지 않아 짚기 스크립트가 메시지를 못 보내거나, 탭을 닫아도 core 서버가 남는다(spec/02 5.4절).
  it('opens the core viewer with the app origin and closes it when the tab goes away', async () => {
    const frame = await mount();
    expect(m.request).toHaveBeenCalledWith('viewer.open', { root: WS, file: '/repo/docs/a.html', webviewOrigin: location.origin });
    expect(frame.getAttribute('sandbox')).toBe('allow-scripts allow-same-origin allow-forms');
    dispose!();
    dispose = null;
    expect(m.request).toHaveBeenCalledWith('viewer.close', { viewerId: 'v1' });
  });

  // 잡는 결함: 페이지 안의 다른 프레임·다른 출처가 보낸 가짜 짚기 메시지가 패널을 열거나 현재 페이지를 바꾼다.
  it('ignores messages from other windows and origins', async () => {
    const frame = await mount();
    fromFrame(frame, { ab: 'ready', url: '/docs/b.html' }, 'https://evil.example');
    fromFrame(frame, { ab: 'ready', url: '/docs/b.html' }, ORIGIN, window);
    await flush();
    expect(m.request).not.toHaveBeenCalledWith('viewer.resolve', expect.anything());
  });

  // 잡는 결함: 서버가 내보낸 페이지로 확인되기 전에도 요소를 보낼 수 있다. 문서 경로가 현재 페이지가 아닌 처음 파일이거나 세션 폴더 기준이 아니다.
  it('sends an element only after the page is confirmed, with the doc path relative to the session cwd', async () => {
    const frame = await mount();
    navigateTo(frame, '/docs/a.html');
    await flush();
    host.querySelector<HTMLElement>('[data-probe="browser.bar.mode"]')!.click();
    host.querySelector<HTMLElement>('.pk-opt')!.click(); // 세션을 골라 에이전트 모드로 들어간다
    const panel = host.querySelector<HTMLElement>('[data-probe="browser.panel"]')!;

    // 링크로 다른 페이지가 떴지만 아직 확인 전: 짚은 요소를 받지 않는다.
    let confirm!: () => void;
    m.request.mockImplementation(
      (method: string, params: { url?: string }) =>
        method === 'viewer.resolve' ? new Promise((resolve) => (confirm = () => resolve({ file: `/repo${params.url}` }))) : Promise.resolve({}),
    );
    navigateTo(frame, '/docs/b.html#top');
    fromFrame(frame, { ab: 'pick', el, rect });
    expect(panel.hidden).toBe(true);

    confirm();
    await flush();
    expect(m.request).toHaveBeenCalledWith('viewer.resolve', { viewerId: 'v1', url: '/docs/b.html' });
    expect(onPage).toHaveBeenCalledWith('/repo/docs/b.html');

    fromFrame(frame, { ab: 'pick', el, rect });
    expect(panel.hidden).toBe(false);
    const note = host.querySelector<HTMLTextAreaElement>('[data-probe="browser.panel.note"]')!;
    note.value = '고쳐 줘';
    host.querySelector<HTMLElement>('[data-probe="browser.panel.send"]')!.click();
    await flush();
    expect(m.request).toHaveBeenCalledWith('session.sendPrompt', {
      sessionId: 's1',
      text: '<agentbridge-element>\n문서: docs/b.html\n줄: 7\n선택자: #a\n태그: p\n텍스트: 글\n</agentbridge-element>\n고쳐 줘',
    });
    expect(panel.hidden).toBe(true);
  });

  // 잡는 결함: 빠르게 연달아 이동할 때 늦게 온 옛 확인 답이 현재 페이지를 되돌린다(spec/02 5.3절).
  it('applies only the confirmation of the latest navigation', async () => {
    const frame = await mount();
    const late: Array<(v: unknown) => void> = [];
    m.request.mockImplementation(
      (method: string, params: { url?: string }) =>
        method === 'viewer.resolve' ? new Promise((resolve) => late.push(() => resolve({ file: `/repo${params.url}` }))) : Promise.resolve({}),
    );
    navigateTo(frame, '/docs/first.html');
    navigateTo(frame, '/docs/second.html');
    late[1](undefined);
    await flush();
    late[0](undefined);
    await flush();
    expect(onPage).toHaveBeenCalledTimes(1);
    expect(onPage).toHaveBeenCalledWith('/repo/docs/second.html');
  });

  // 잡는 결함: 에이전트 모드에서 파일이 바뀌면 짚던 상태가 날아가거나, 읽기 모드에서는 새로 고치지 않는다. 지운 파일은 대상 없음으로 보여야 한다(spec/02 5.2절).
  it('reloads in read mode, defers in agent mode, and reports a deleted page', async () => {
    const frame = await mount();
    navigateTo(frame, '/docs/a.html');
    await flush();
    const post = vi.spyOn(frame.contentWindow!, 'postMessage');

    m.changed!({ viewerId: 'other' });
    await flush();
    expect(post).not.toHaveBeenCalled(); // 다른 뷰어의 알림

    m.changed!({ viewerId: 'v1' });
    await flush();
    expect(post).toHaveBeenCalledWith({ ab: 'reload' }, ORIGIN);

    post.mockClear();
    host.querySelector<HTMLElement>('[data-probe="browser.bar.mode"]')!.click();
    host.querySelector<HTMLElement>('.pk-opt')!.click();
    post.mockClear();
    m.changed!({ viewerId: 'v1' });
    await flush();
    expect(post).not.toHaveBeenCalledWith({ ab: 'reload' }, ORIGIN);
    expect(host.querySelector('[data-probe="browser.bar.fresh"]')).not.toBeNull();

    m.fsList.mockResolvedValue([]);
    m.changed!({ viewerId: 'v1' });
    await flush();
    expect(host.querySelector('[data-probe="browser.state"]')?.getAttribute('data-state')).toBe('missing');
  });

  // 잡는 결함: 페이지가 로드 없이 준비 신호를 거듭 보내 현재 페이지(탭 제목·세션 후보·문서 경로)를 다른 파일로 바꾼다. 서버 밖 경로(`//host`·`\\`)와
  // 다른 문서의 앵커라 주장하는 hash도 받지 않는다.
  it('does not trust a page claiming its own address without a real load', async () => {
    const frame = await mount();
    fromFrame(frame, { ab: 'ready', url: '/docs/spoof.html' }); // 로드 없이 주장만
    await flush();
    expect(m.request).not.toHaveBeenCalledWith('viewer.resolve', expect.anything());

    frame.dispatchEvent(new Event('load')); // 이제 짝이 맞는다
    await flush();
    expect(onPage).toHaveBeenCalledWith('/repo/docs/spoof.html');

    onPage.mockClear();
    m.request.mockClear();
    for (const bad of ['//evil.example/x.html', '\\evil', '/a\u0000b', 'docs/x.html', 5]) {
      fromFrame(frame, { ab: 'ready', url: bad });
      frame.dispatchEvent(new Event('load'));
    }
    await flush();
    expect(m.request).not.toHaveBeenCalledWith('viewer.resolve', expect.anything());

    // 같은 문서의 앵커만 받고, 다른 문서를 가리키는 hash는 기록에 더하지 않는다.
    fromFrame(frame, { ab: 'hash', url: '/docs/other.html#x' });
    await flush();
    const back = host.querySelector<HTMLElement>('[data-probe="browser.bar.back"]')!;
    expect(back.classList.contains('dis')).toBe(true);
  });

  // 잡는 결함: 브라우저 탭인데 서버 밖으로 가는 링크·양식·스크립트 이동이 막혀 아무 일도 없다(spec/02 6.3절: 따라가고 그 탭은 일반 웹 페이지가 된다).
  // 짚기 스크립트에 따라가기 모드를 말해 주지 않으면 스크립트는 계속 막는다. 웹 주소가 아닌 것(`javascript:`·`file:`)으로는 가지 않는다.
  it('tells each page to follow outside links and turns the tab into a web page when one leaves', async () => {
    const frame = await mount();
    const post = vi.spyOn(frame.contentWindow!, 'postMessage');
    navigateTo(frame, '/docs/a.html');
    await flush();
    expect(post).toHaveBeenCalledWith({ ab: 'nav', external: 'follow' }, ORIGIN);

    fromFrame(frame, { ab: 'external', url: 'javascript:alert(1)' });
    fromFrame(frame, { ab: 'external', url: 'file:///etc/hosts' });
    fromFrame(frame, { ab: 'external', url: 5 });
    expect(onLeave).not.toHaveBeenCalled();

    fromFrame(frame, { ab: 'external', url: 'https://example.com/a?b=1' });
    fromFrame(frame, { ab: 'external', url: 'https://example.com/other' });
    expect(onLeave.mock.calls).toEqual([['https://example.com/a?b=1']]);
  });

  // 잡는 결함: 따라가기 모드를 iframe 로드가 끝난 뒤에야 알려 줘, 페이지가 뜨자마자(로드 전·직후) 서버 밖으로 가는 스크립트 이동이 기본값인 '막지 않음'으로
  // 지나간다(실제로 navtest.html이 2.5초 뒤 바깥 주소로 가도 탭이 바뀌지 않았다). 스크립트가 준비 신호를 보내는 즉시 말해야 한다. 서버 밖 경로의 준비 신호에는 말하지 않는다.
  it('tells the script to follow as soon as it says ready, before the frame load event', async () => {
    const frame = await mount();
    const post = vi.spyOn(frame.contentWindow!, 'postMessage');
    fromFrame(frame, { ab: 'ready', url: '//evil.example/x.html' });
    expect(post).not.toHaveBeenCalled();
    fromFrame(frame, { ab: 'ready', url: '/docs/a.html' }); // load는 아직 오지 않았다
    expect(post).toHaveBeenCalledWith({ ab: 'nav', external: 'follow' }, ORIGIN);
  });

  // 잡는 결함: Navigation API가 없는 웹뷰에서 스크립트 이동이 CSP에 막혀 탭이 빈 화면으로 남는다. 막힌 주소를 신고로 받아 연다.
  it('follows a navigation that the app CSP blocked when the script could not report it', async () => {
    await mount();
    const report = (directive: string, uri: string) =>
      document.dispatchEvent(
        Object.assign(new Event('securitypolicyviolation'), { effectiveDirective: directive, violatedDirective: directive, blockedURI: uri }),
      );
    report('img-src', 'https://example.com/pic.png');
    expect(onLeave).not.toHaveBeenCalled();
    report('frame-src', 'https://example.com/x');
    expect(onLeave).toHaveBeenCalledWith('https://example.com/x');
  });

  // 잡는 결함: 심볼릭 링크로 연 워크스페이스에서 뷰어가 돌려준 실제 경로를 그대로 탭 주소로 써서 등록한 뿌리 밖으로 분류돼 탭이 닫힌다.
  it('reports pages by the registered root path, not the real path the viewer resolves to', async () => {
    m.realPath.mockResolvedValue('/real/repo');
    m.request.mockImplementation(async (method: string, params: { url?: string }) => {
      if (method === 'viewer.open') return { viewerId: 'v1', url: `${ORIGIN}/docs/a.html` };
      if (method === 'viewer.resolve') return { file: `/real/repo${params.url}` };
      return {};
    });
    const frame = await mount();
    navigateTo(frame, '/docs/b.html');
    await flush();
    expect(m.realPath).toHaveBeenCalledWith(WS);
    expect(onPage).toHaveBeenCalledWith('/repo/docs/b.html');
  });
});
