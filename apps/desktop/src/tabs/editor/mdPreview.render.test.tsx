// md 미리보기가 문서 옆 그림을 백엔드로 읽어 그리는 일.
import { render } from 'solid-js/web';
import { describe, expect, it, vi } from 'vitest';

const h = vi.hoisted(() => ({ read: vi.fn(async (p: string) => `data:image/png;base64,${btoa(p)}`) }));
vi.mock('../../panels/files/api', () => ({ fsReadImage: h.read }));

const { MdPreview } = await import('./mdPreview');

describe('md preview images', () => {
  // 잡는 결함: 상대 경로 그림을 앱 주소 기준으로 찾아 깨진 그림이 크게 남거나, 웹 그림까지 디스크에서 찾는다.
  it('loads images next to the document through the backend and leaves web images alone', async () => {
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
    expect(h.read).toHaveBeenCalledTimes(1);
    expect(h.read).toHaveBeenCalledWith('/ws/packages/hero.png');
    expect(local.getAttribute('src')).toBe(`data:image/png;base64,${btoa('/ws/packages/hero.png')}`);
    expect(web.getAttribute('src')).toBe('https://img.shields.io/x.svg');
    dispose();
  });
});
