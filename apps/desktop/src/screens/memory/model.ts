// 기억 목록의 순수 규칙(spec/02 6.5절, 목업 08): 제목 변환과 묶음 나누기.
import type { MemoryEntry, MemoryType } from '@agentbridge/ui/protocol';

export type GroupKey = 'pinned' | MemoryType;

export interface MemoryGroup {
  key: GroupKey;
  entries: MemoryEntry[];
}

/** 유형 묶음 순서. 문구 시험(memory.group.*)이 이 목록을 그대로 가져다 쓴다. */
export const TYPE_ORDER: MemoryType[] = ['user', 'feedback', 'project', 'reference'];

/** 목록 제목은 기억 이름에서 하이픈을 공백으로 바꾼 것이다(목업 08). */
export function titleOf(name: string): string {
  return name.replace(/-/g, ' ');
}

/** 고정 묶음을 맨 앞에 두고 유형 묶음을 순서대로 잇는다. 고정된 기억은 유형 묶음에 다시 넣지 않는다. 빈 묶음은 뺀다. */
export function groupEntries(entries: readonly MemoryEntry[]): MemoryGroup[] {
  const groups: MemoryGroup[] = [];
  const pinned = entries.filter((e) => e.pinned);
  if (pinned.length > 0) groups.push({ key: 'pinned', entries: pinned });
  for (const type of TYPE_ORDER) {
    const rows = entries.filter((e) => !e.pinned && e.type === type);
    if (rows.length > 0) groups.push({ key: type, entries: rows });
  }
  return groups;
}
