// 운영체제마다 다른 화면 규칙(spec/03 15.2절).
import type { Platform } from '../protocol/Platform.ts';

export type Os = Platform['os'];

/**
 * 이 화면이 도는 기기의 운영체제. 창과 키보드의 일에만 쓴다. 세션 · 경로 · 셸의 운영체제는 그 core의 `hello` 답에 있는 `platform`으로
 * 안다(원격 기기는 다를 수 있다).
 */
export const hostOs: Os = /^win/i.test(globalThis.navigator?.platform ?? '') ? 'windows' : 'macos';

export * as path from './path.ts';

export * as keys from './keys.ts';
