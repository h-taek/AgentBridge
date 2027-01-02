// 그림 · 영상 · 소리 · PDF의 주소. 앱 프로토콜(`abmedia`, src-tauri/src/media.rs)이 이 기기 파일은 디스크에서, 원격 파일은 그 호스트에서
// 읽어 넘긴다(spec/03 14절).
import { convertFileSrc } from '@tauri-apps/api/core';
import { LOCAL, splitRef } from './ref';

declare global {
  interface Window {
    /** 앱 화면만 아는 열쇠. 백엔드가 이 문서에만 알린다. 열쇠가 없는 요청은 거절된다. */
    __ERGANE_MEDIA_KEY__?: string;
  }
}

/** 이 문서가 뜬 시각에서 시작해 부를 때마다 는다(창을 다시 불러와도 앞에서 쓴 값과 겹치지 않는다). */
let stamp = Date.now();

/**
 * 부를 때마다 다른 주소를 준다. 웹 엔진은 같은 주소의 그림을 기억해 두고 파일을 다시 읽지 않아(research/13), 같은 이름으로 바뀐
 * 파일이 옛 그림으로 보인다. 한 번 보이는 동안은 받은 주소를 쥐고 쓰고, 파일이 바뀌면 다시 부른다.
 */
export function mediaSrc(ref: string): string {
  const { device, path } = splitRef(ref);
  const place = device === LOCAL ? 'local' : `ssh/${encodeURIComponent(device)}`;
  const base = convertFileSrc('', 'abmedia');
  return `${base}${window.__ERGANE_MEDIA_KEY__}/${place}/${encodeURIComponent(path)}?v=${stamp++}`;
}
