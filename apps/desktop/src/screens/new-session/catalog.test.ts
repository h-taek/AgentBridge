import { beforeEach, describe, expect, it, vi } from 'vitest';

const requests: string[] = [];
let installed = false;
vi.mock('../../core/client', () => ({
  request: vi.fn(async (method: string) => {
    requests.push(method);
    if (method === 'install.harnesses') {
      return { harnesses: ['claude', 'codex', 'agy'].map((harness) => ({ harness, loggedIn: true, path: installed || harness !== 'claude' ? `/bin/${harness}` : undefined })) };
    }
    return { harnesses: [] };
  }),
}));

describe('stillMissing', () => {
  beforeEach(() => {
    requests.length = 0;
    installed = false;
  });

  // 잡는 결함: 앱을 연 채 하니스를 설치해도 처음 받은 설치 상태로 계속 미설치로 막는다.
  it('asks again before blocking and lets a harness installed meanwhile through', async () => {
    const { loadCatalog, stillMissing } = await import('./catalog');
    await loadCatalog();
    expect(await stillMissing('claude')).toBe(true);
    installed = true;
    expect(await stillMissing('claude')).toBe(false);
    // 설치돼 있으면 다시 묻지 않는다.
    requests.length = 0;
    expect(await stillMissing('codex')).toBe(false);
    expect(requests).toEqual([]);
  });
});
