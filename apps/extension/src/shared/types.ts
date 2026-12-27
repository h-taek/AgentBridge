// 화면이 쓰는 core 타입은 packages/ui의 protocol(Rust에서 생성)에서 가져온다.
import type { Harness } from '@ergane/ui/protocol';
export type { Harness as CliKind } from '@ergane/ui/protocol';

export const CLI_DISPLAY_NAME: Record<Harness, string> = {
  claude: 'Claude',
  codex: 'Codex',
  agy: 'Antigravity',
  opencode: 'OpenCode',
  hermes: 'Hermes',
};
/** 하니스 표시 이름. 모르는 하니스(새 core가 더한 값)는 받은 값 그대로(spec/03 2.2절). */
export const cliDisplayName = (h: string): string => CLI_DISPLAY_NAME[h as Harness] ?? h;
