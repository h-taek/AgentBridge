// 가운데 전체를 쓰는 화면 등록부(계획 3.5절). `src/screens/<이름>/index.ts`가 `export default defineScreen({...})`를 내보낸다.
// 아직 등록되지 않은 화면은 공통 틀이 빈 자리로 둔다.
import type { Component } from 'solid-js';
import type { Center } from '../state/model';

export interface ScreenDef {
  id: Exclude<Center, 'tabs'>;
  Body: Component;
}

export function defineScreen(screen: ScreenDef): ScreenDef {
  return screen;
}

const modules = import.meta.glob<{ default: ScreenDef }>('./*/index.ts', { eager: true });
let table: Map<string, ScreenDef> | null = null;

export function getScreen(id: Exclude<Center, 'tabs'>): ScreenDef | undefined {
  if (!table) {
    table = new Map();
    for (const m of Object.values(modules)) table.set(m.default.id, m.default);
  }
  return table.get(id);
}
