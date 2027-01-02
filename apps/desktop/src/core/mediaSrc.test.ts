import { expect, it, vi } from 'vitest';
import { mediaSrc } from './mediaSrc';

vi.mock('@tauri-apps/api/core', () => ({ convertFileSrc: () => 'abmedia://localhost/' }));

// 잡는 결함: 원격 파일의 주소에서 호스트가 빠져 이 기기의 같은 경로 파일이 보인다.
it('a remote file keeps its host in the address', () => {
  window.__ERGANE_MEDIA_KEY__ = 'k';
  expect(mediaSrc('ssh://my%20mac/w/가 #.png').split('?')[0]).toBe(
    `abmedia://localhost/k/ssh/my%20mac/${encodeURIComponent('/w/가 #.png')}`,
  );
});
