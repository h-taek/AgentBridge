import { describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({
  commands: [] as Array<{ id: string; when: () => boolean; run: () => unknown }>,
  zoom: vi.fn(),
  workspace: { focusGroupId: 'g', groups: { g: { activeTabId: 't', tabs: [{ id: 't', kind: 'browser', data: { address: '/repo/a.html' } }] } } },
}));
vi.mock('../../commands/registry', () => ({ registerCommand: (command: typeof m.commands[number]) => m.commands.push(command) }));
vi.mock('../../state/actions', () => ({ activePath: () => '/repo', focusedView: () => m.workspace }));
vi.mock('../../state/store', () => ({ state: { focusPath: '/repo' } }));
vi.mock('./open', () => ({ openBrowserTab: vi.fn() }));
vi.mock('./siteZoom', () => ({ VIEWER_SITE: '127.0.0.1', siteOf: () => null, stepSiteZoom: m.zoom }));
await import('./commands');

describe('workspace HTML zoom shortcuts', () => {
  it('uses the shared viewer host for the focused file tab', () => {
    for (const [id, step] of [['browser.zoomIn', 1], ['browser.zoomOut', -1], ['browser.zoomReset', 0]] as const) {
      const command = m.commands.find((item) => item.id === id)!;
      expect(command.when()).toBe(true);
      command.run();
      expect(m.zoom).toHaveBeenLastCalledWith('127.0.0.1', step);
    }
  });
});
