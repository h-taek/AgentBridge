import type { Platform } from '../protocol/Platform.ts';

/** 화면의 운영체제와 별개로 PTY가 도는 core의 platform을 넘긴다. */
export function xtermPtyOptions(platform?: Platform): { windowsPty?: { backend: 'conpty'; buildNumber?: number } } {
  if (platform?.os !== 'windows') return {};
  return { windowsPty: { backend: 'conpty', buildNumber: platform.build } };
}
