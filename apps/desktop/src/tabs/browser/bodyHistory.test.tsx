import { createStore } from 'solid-js/store';
import { onCleanup } from 'solid-js';
import { render } from 'solid-js/web';
import { expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({ viewer: null as any, removed: vi.fn(), update: vi.fn(), navigate: vi.fn(async () => undefined) }));
vi.mock('@tauri-apps/api/path', () => ({ homeDir: async () => '/home' }));
vi.mock('../../panels/files/roots', () => ({ rootsOf: () => ['/repo'] }));
vi.mock('../../state/actions', () => ({ findTab: () => ({ path: '/repo' }) }));
vi.mock('../../state/store', () => ({ state: {}, closeTab: vi.fn(), focusTab: vi.fn(), openFileTab: vi.fn(), setTabData: (...args: unknown[]) => m.update(...args) }));
vi.mock('./FileViewer', () => ({ FileViewer: (props: unknown) => { m.viewer = props; onCleanup(m.removed); return <div data-probe="viewer" />; } }));
vi.mock('./WebPage', () => ({ WebPage: () => <div data-probe="web" /> }));
vi.mock('./api', () => ({ navigate: m.navigate, isBorn: () => false }));
const { BrowserBody } = await import('./Body');

it('keeps the same viewer when its page leaves the server and returns', async () => {
  const [tab, setTab] = createStore({ id: 't', kind: 'browser' as const, title: '', data: { address: '/repo/a.html' } });
  m.update.mockImplementation((_id: string, data: { address: string }) => setTab('data', 'address', data.address));
  const host = document.createElement('div');
  const dispose = render(() => <BrowserBody tab={tab} visible focused />, host);
  const viewer = host.querySelector('[data-probe="viewer"]');
  m.viewer.onLeave('https://example.com/');
  expect(tab.data.address).toBe('https://example.com/');
  expect(host.querySelector('[data-probe="viewer"]')).toBe(viewer);
  expect(m.removed).not.toHaveBeenCalled();
  m.viewer.onSubmit('https://example.com/next');
  await vi.waitFor(() => expect(m.navigate).toHaveBeenCalledWith('t', 'https://example.com/next'));
  m.viewer.onPage('/repo/a.html');
  expect(tab.data.address).toBe('/repo/a.html');
  expect(host.querySelector('[data-probe="viewer"]')).toBe(viewer);
  dispose();
});

// 잡는 결함: 에이전트가 초점을 옮기지 않고 연 빈 탭의 주소 칸이 사용자가 치던 글을 가로챈다. 사용자가 연 새 탭은 바로 주소를 칠 수 있다.
it('focuses the empty address bar only in the focused tab', () => {
  const host = document.body.appendChild(document.createElement('div'));
  const tab = { id: 't', kind: 'browser' as const, title: '', data: { address: '' } };
  const shown = (focused: boolean) => {
    const dispose = render(() => <BrowserBody tab={tab} visible focused={focused} />, host);
    const got = document.activeElement instanceof HTMLInputElement;
    dispose();
    return got;
  };
  expect(shown(false)).toBe(false);
  expect(shown(true)).toBe(true);
  host.remove();
});
