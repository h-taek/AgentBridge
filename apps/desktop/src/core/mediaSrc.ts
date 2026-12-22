// 그림 · 영상 · 소리 · PDF의 주소. 이 기기 파일은 asset 프로토콜로 웹 엔진이 디스크에서 바로 읽고, 원격 파일은 앱 프로토콜(`abremote`,
// src-tauri/src/remote/media.rs)이 그 호스트에서 받아 넘긴다(spec/03 14.1절).
import { convertFileSrc } from '@tauri-apps/api/core';
import { LOCAL, splitRef } from './ref';

export function mediaSrc(ref: string): string {
  const { device, path } = splitRef(ref);
  if (device === LOCAL) return convertFileSrc(path);
  return `abremote://localhost/${encodeURIComponent(device)}/${encodeURIComponent(path)}`;
}
