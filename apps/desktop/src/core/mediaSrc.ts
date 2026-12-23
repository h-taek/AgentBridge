// 그림 · 영상 · 소리 · PDF의 주소. 이 기기 파일은 asset 프로토콜로 웹 엔진이 디스크에서 바로 읽고, 원격 파일은 앱 프로토콜(`abremote`,
// src-tauri/src/remote/media.rs)이 그 호스트에서 받아 넘긴다(spec/03 14.1절).
import { convertFileSrc } from '@tauri-apps/api/core';
import { LOCAL, splitRef } from './ref';

/** 이 문서가 뜬 시각에서 시작해 부를 때마다 는다(창을 다시 불러와도 앞에서 쓴 값과 겹치지 않는다). */
let stamp = Date.now();

/**
 * 부를 때마다 다른 주소를 준다. 웹 엔진은 같은 주소의 그림을 기억해 두고 파일을 다시 읽지 않아(research/13), 같은 이름으로 바뀐
 * 파일이 옛 그림으로 보인다. 한 번 보이는 동안은 받은 주소를 쥐고 쓰고, 파일이 바뀌면 다시 부른다.
 */
export function mediaSrc(ref: string): string {
  const { device, path } = splitRef(ref);
  if (device === LOCAL) return `${convertFileSrc(path)}?v=${stamp++}`;
  return `abremote://localhost/${encodeURIComponent(device)}/${encodeURIComponent(path)}?v=${stamp++}`;
}
