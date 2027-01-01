// 익스텐션 세션 탭 웹뷰가 싣는 스크립트(apps/extension/esbuild.mjs가 IIFE로 묶는다). 웹뷰 인라인 스크립트가 전역으로 쓴다.
import { attachInputRules } from './input.ts';
import { attachWindowsClipboard } from './clipboard.ts';
import { xtermPtyOptions } from './pty.ts';
import { layoutToPty, ownsPty } from './layout.ts';
import { partsOf, sendInParts } from './attach.ts';
import { fromFileUrl, isAbsolute, read } from '../platform/path.ts';
import { hostOs } from '../platform/index.ts';

(globalThis as unknown as { ErganeTerminal: unknown }).ErganeTerminal = {
  attachInputRules,
  attachWindowsClipboard,
  xtermPtyOptions,
  layoutToPty,
  ownsPty,
  partsOf,
  sendInParts,
  fromFileUrl, isAbsolute, readPath: read, hostOs,
};
