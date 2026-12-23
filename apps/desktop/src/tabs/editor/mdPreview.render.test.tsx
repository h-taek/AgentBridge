// md 미리보기가 문서 옆 그림을 asset 프로토콜로 그리는 일.
import { render } from 'solid-js/web';
import { describe, expect, it, vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({ convertFileSrc: (p: string) => `asset://localhost/${encodeURIComponent(p)}` }));

let changed: (c: { changes: { path: string }[] }) => void = () => undefined;
vi.mock('../../panels/files/api', () => ({
  onFsChanges: (fn: typeof changed) => {
    changed = fn;
    return () => undefined;
  },
}));

const { MdPreview } = await import('./mdPreview');

describe('md preview images', () => {
  // 잡는 결함: 상대 경로 그림을 앱 주소 기준으로 찾아 깨진 그림이 크게 남거나, 웹 그림까지 디스크에서 찾는다. 같은 이름으로 바뀐
  // 그림을 앞과 같은 주소로 불러 웹 엔진이 기억해 둔 옛 그림이 보인다.
  it('loads images next to the document from disk and leaves web images alone', async () => {
    const el = document.createElement('div');
    const dispose = render(
      () => (
        <MdPreview
          source={'<img src="packages/hero.png" width="960">\n\n![b](https://img.shields.io/x.svg)'}
          path="/ws/README.md"
          onScroll={() => undefined}
        />
      ),
      el,
    );
    await new Promise((r) => setTimeout(r, 0));
    const [local, web] = [...el.querySelectorAll('img')];
    const first = local.getAttribute('src')!;
    expect(first.split('?')[0]).toBe(`asset://localhost/${encodeURIComponent('/ws/packages/hero.png')}`);
    expect(web.getAttribute('src')).toBe('https://img.shields.io/x.svg');
    changed({ changes: [{ path: '/ws/packages/other.png' }] });
    expect(local.getAttribute('src')).toBe(first);
    changed({ changes: [{ path: '/ws/packages/hero.png' }] });
    expect(local.getAttribute('src')).not.toBe(first);
    dispose();
  });
});
