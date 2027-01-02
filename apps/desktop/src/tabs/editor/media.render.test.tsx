// 그림 · 영상 보기(media.tsx)를 그려서 본다.
import { createSignal } from 'solid-js';
import { render } from 'solid-js/web';
import { expect, it, vi } from 'vitest';


vi.mock('@tauri-apps/api/core', async (original) => ({
  ...await original<typeof import('@tauri-apps/api/core')>(),
  convertFileSrc: (_path: string, protocol: string) => `${protocol}://localhost/`,
}));

vi.mock('../../panels/files/api', () => ({ onFsChanges: () => () => undefined, fsRead: vi.fn() }));

const { MediaView } = await import('./media');

// 잡는 결함: 탭을 다른 칸이나 창으로 옮기면(같은 경로를 담은 새 탭 객체가 온다) 파일 주소가 새로 만들어져, 재생하던 영상과 보던 PDF가
// 처음부터 다시 불러와진다. 경로가 정말 바뀌었는데 옛 파일을 계속 보인다.
it('loads the file again only when the path changes', () => {
  const [tab, setTab] = createSignal({ path: '/ws/a.mp4' });
  const host = document.createElement('div');
  const dispose = render(() => <MediaView path={tab().path} kind="video" />, host);
  const src = () => host.querySelector('video')!.src;
  const first = src();
  setTab({ path: '/ws/a.mp4' });
  expect(src()).toBe(first);
  setTab({ path: '/ws/b.mp4' });
  expect(src()).not.toBe(first);
  dispose();
});
