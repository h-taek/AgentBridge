// 익스텐션 세션 탭 웹뷰가 싣는 스크립트(apps/extension/esbuild.mjs가 IIFE로 묶는다). 웹뷰 인라인 스크립트가 전역으로 쓴다.
import { attachInputRules } from './input.ts';
import { layoutToPty, ownsPty } from './layout.ts';
import { partsOf, sendInParts } from './attach.ts';
import { mentionPath } from './mention.ts';

(globalThis as unknown as { AgentBridgeTerminal: unknown }).AgentBridgeTerminal = {
  attachInputRules,
  layoutToPty,
  mentionPath,
  ownsPty,
  partsOf,
  sendInParts,
};
