// core 뷰어의 파일 확인과 자식 웹뷰 연결. 웹뷰 백엔드와 core는 가짜다.
import { render } from 'solid-js/web';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({ request: vi.fn(), fsList: vi.fn(), realPath: vi.fn(), reload: vi.fn(), changed: null as null | ((p: { viewerId: string }) => void), props: null as any, picker: null as any, state: { sessions: {} as Record<string, unknown[]> } }));
vi.mock('../../core/client', () => ({ request: m.request, on: (_name: string, fn: typeof m.changed) => { m.changed = fn; return () => undefined; }, onReady: () => () => undefined }));
vi.mock('../../panels/files/api', () => ({ fsRealPath: m.realPath, fsList: m.fsList }));
vi.mock('../../state/store', () => ({ state: m.state }));
vi.mock('./api', () => ({ reload: m.reload }));
vi.mock('./WebPage', async () => {
  const { createPicker } = await import('./picker');
  return { WebPage: (props: any) => {
    m.props = props;
    m.picker = createPicker({ candidates: () => props.candidates(), ready: () => true, onMode: () => undefined, build: (...args) => props.buildPrompt(...args), check: (p) => props.acceptPick(p) });
    return <div data-probe="mock.webpage">{props.extraRight}</div>;
  } };
});
const { FileViewer } = await import('./FileViewer');
const origin = 'http://127.0.0.1:5555';
let host: HTMLElement;
let dispose: (() => void) | undefined;
let onPage: ReturnType<typeof vi.fn<(file: string) => void>>;
let onLeave: ReturnType<typeof vi.fn<(url: string) => void>>;
async function flush() { for (let i = 0; i < 12; i++) await Promise.resolve(); }
async function mount() {
  host = document.createElement('div'); document.body.append(host); onPage = vi.fn<(file: string) => void>(); onLeave = vi.fn<(url: string) => void>();
  dispose = render(() => <FileViewer tabId="t1" workspacePath="/repo" file="/repo/docs/a.html" root="/repo" visible focused onSubmit={() => undefined} onPage={onPage} onSource={() => undefined} onLeave={onLeave} />, host);
  await flush();
}
beforeEach(() => {
  m.props = null; m.changed = null; m.request.mockReset(); m.realPath.mockReset().mockResolvedValue('/repo');
  m.reload.mockReset().mockResolvedValue(undefined); m.fsList.mockReset().mockResolvedValue([{ path: '/repo/docs/a.html' }]);
  m.state.sessions = { '/repo': [{ sessionId: 's1', model: 'claude', running: true, cwd: '/repo' }] };
  m.request.mockImplementation(async (method: string, params: { url?: string }) => {
    if (method === 'viewer.open') return { viewerId: 'v1', url: `${origin}/docs/a.html` };
    if (method === 'viewer.resolve') return { file: `/repo${params.url}` };
    return {};
  });
});
afterEach(() => { dispose?.(); dispose = undefined; host.remove(); });

describe('FileViewer', () => {
  it('opens and closes the viewer server for the child webview', async () => {
    await mount();
    expect(m.request).toHaveBeenCalledWith('viewer.open', { root: '/repo', file: '/repo/docs/a.html' });
    expect(host.querySelector('iframe')).toBeNull();
    expect(host.querySelector('[data-probe="mock.webpage"]')).not.toBeNull();
    dispose!(); dispose = undefined;
    expect(m.request).toHaveBeenCalledWith('viewer.close', { viewerId: 'v1' }, '');
  });
  it('does not allow an unconfirmed page element to be sent', async () => {
    await mount();
    m.props.onNavigationStart(`${origin}/docs/a.html`);
    m.props.onNavigationFinished(`${origin}/docs/a.html`);
    await flush();
    const picked = { nav: m.props.pickNavigation() };
    expect(m.props.acceptPick(picked)).toBeNull();
    m.props.onNavigationStart(`${origin}/docs/b.html`);
    expect(m.props.acceptPick(picked)).toBeTruthy();
    const unresolved = { nav: m.props.pickNavigation() };
    m.request.mockRejectedValueOnce(new Error('not served'));
    m.props.onNavigationFinished(`${origin}/docs/b.html`);
    await flush();
    expect(m.props.acceptPick(unresolved)).toBeTruthy();
    m.picker.choose('s1', true);
    m.picker.pick({ ...unresolved, el: { line: 1, lineIsAncestor: false, selector: 'p', tag: 'p', text: 'x' }, rect: { x: 0, y: 0, w: 1, h: 1 } });
    await m.picker.send('');
    expect(m.request).not.toHaveBeenCalledWith('session.sendPrompt', expect.anything());
    expect(onPage).toHaveBeenCalledTimes(1);
  });
  it('keeps the newest confirmed page when older confirmations arrive late', async () => {
    await mount();
    const pending: Array<(value: unknown) => void> = [];
    m.request.mockImplementation((method: string) => method === 'viewer.resolve' ? new Promise((resolve) => pending.push(resolve)) : Promise.resolve({}));
    m.props.onNavigationFinished(`${origin}/docs/first.html`);
    m.props.onNavigationFinished(`${origin}/docs/second.html`);
    pending[1]({ file: '/repo/docs/second.html' }); await flush();
    pending[0]({ file: '/repo/docs/first.html' }); await flush();
    expect(onPage.mock.calls).toEqual([['/repo/docs/second.html']]);
  });
  it('maps a resolved real path back to the registered workspace', async () => {
    m.realPath.mockResolvedValue('/real/repo');
    await mount();
    m.request.mockResolvedValueOnce({ file: '/real/repo/docs/b.html' });
    m.props.onNavigationFinished(`${origin}/docs/b.html`); await flush();
    expect(onPage).toHaveBeenCalledWith('/repo/docs/b.html');
  });
  it('reloads a changed file and shows a missing file', async () => {
    await mount(); m.changed!({ viewerId: 'v1' }); await flush();
    expect(m.reload).toHaveBeenCalledWith('t1');
    m.fsList.mockResolvedValue([]); m.changed!({ viewerId: 'v1' }); await flush();
    expect(host.querySelector('[data-state="missing"]')).not.toBeNull();
  });
  it('defers a changed file until agent mode ends', async () => {
    await mount();
    m.props.onModeChange(true);
    m.changed!({ viewerId: 'v1' }); await flush();
    expect(m.reload).not.toHaveBeenCalled();
    expect(host.querySelector('[data-probe="browser.top.fresh"]')).not.toBeNull();
    m.props.onModeChange(false);
    expect(host.querySelector('[data-probe="browser.top.fresh"]')).toBeNull();
    await flush();
    expect(m.reload).toHaveBeenCalledTimes(1);
  });
  it('turns an outside navigation into a web tab', async () => {
    await mount();
    m.props.onPageChanged('https://example.com/path');
    m.props.onNavigationFinished('https://example.com/path');
    expect(onLeave.mock.calls).toEqual([['https://example.com/path']]);
    m.props.onNavigationStart(`${origin}/docs/a.html`);
    m.props.onNavigationFinished(`${origin}/docs/a.html`);
    await flush();
    expect(onPage).toHaveBeenCalledWith('/repo/docs/a.html');
    expect(m.request).not.toHaveBeenCalledWith('viewer.close', expect.anything(), expect.anything());
    expect(host.querySelector('[data-probe="mock.webpage"]')).not.toBeNull();
  });
  it('allows retry after a viewer server error', async () => {
    m.request.mockRejectedValueOnce(new Error('offline'));
    await mount();
    expect(host.querySelector('[data-state="serverError"]')).not.toBeNull();
    host.querySelector<HTMLElement>('[data-probe="browser.state.retry"]')!.click(); await flush();
    expect(host.querySelector('[data-probe="mock.webpage"]')).not.toBeNull();
  });
});
