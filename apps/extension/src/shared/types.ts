// 화면이 쓰는 core 타입은 packages/ui의 protocol(Rust에서 생성)에서 가져온다.
import type { Harness } from '@agentbridge/ui/protocol';
export type { Harness as CliKind, Ir as IR, TurnRecord } from '@agentbridge/ui/protocol';

export const CLI_DISPLAY_NAME: Record<Harness, string> = {
  claude: 'Claude',
  codex: 'Codex',
  agy: 'Antigravity',
};
