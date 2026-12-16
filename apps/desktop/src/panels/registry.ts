// 오른쪽 패널 쪽 등록부(계획 3.5절). `src/panels/<쪽>/index.ts`가 `export default definePanel({...})`를 내보낸다.
// 아직 등록되지 않은 쪽은 머리의 아이콘 탭만 있고 몸은 비어 있다.
import type { Component } from 'solid-js';

export type PanelId = 'files' | 'git' | 'github';

export interface PanelDef {
  id: PanelId;
  icon: string;
  /** cwd: 초점이 격리 서브 탭이면 그 worktree, 아니면 워크스페이스 폴더. */
  Body: Component<{ workspacePath: string; cwd: string }>;
  /** 패널 아래 막대(40px)의 내용. 파일 쪽만 막대가 있다(목업 01 .rfoot). */
  Foot?: Component<{ workspacePath: string; cwd: string }>;
  /** 머리 아이콘 옆 작은 수(Git의 바뀐 파일 수 등). 없으면 null. */
  badge?: (p: { workspacePath: string; cwd: string }) => string | number | null;
}

export function definePanel(panel: PanelDef): PanelDef {
  return panel;
}

const modules = import.meta.glob<{ default: PanelDef }>('./*/index.ts', { eager: true });
let table: Map<string, PanelDef> | null = null;

export function getPanel(id: PanelId): PanelDef | undefined {
  if (!table) {
    table = new Map();
    for (const m of Object.values(modules)) table.set(m.default.id, m.default);
  }
  return table.get(id);
}
