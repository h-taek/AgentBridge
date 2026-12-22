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
vi.mock('./api', () => ({ navigate: m.navigate }));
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
