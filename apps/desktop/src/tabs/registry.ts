// 탭 종류 등록부(계획 3.5절). `src/tabs/<종류>/index.ts`가 `export default defineTabKind({...})`를 내보내면 여기서 모은다.
// 새 종류를 더할 때 이 파일을 고치지 않는다.
//
// 종류 모듈은 store를 불러 쓰고 store는 이 파일을 부르므로 순환 import가 된다. 그래서 `defineTabKind`는 아무것도 하지 않는
// 함수 선언이고(순환 중에도 부를 수 있다), 표는 처음 찾을 때 만든다.
import type { Component } from 'solid-js';
import type { Harness } from '@agentbridge/ui/protocol';
import type { Tab, TabKindId } from '../state/model';

export interface TabKind<D = unknown> {
  id: TabKindId;
  /** ui/icons의 아이콘 이름. */
  icon: string;
  title(tab: Tab & { data: D }): string;
  /** `visible`: 탭이 화면에 보인다. `focused`: 초점 그룹의 고른 탭이고 가운데가 탭 화면이다. */
  Body: Component<{ tab: Tab & { data: D }; visible: boolean; focused: boolean }>;
  serialize(data: D): unknown;
  /** 되살릴 수 없으면 null(탭을 버린다). */
  restore(json: unknown): D | null;
  /** false면 닫지 않는다(세션 탭의 닫기 확인). 앱 설정 '닫기 전 확인'이 꺼져 있으면 부르지 않는다. */
  beforeClose?(tab: Tab & { data: D }): Promise<boolean>;
  /** 창 닫기·탭 여럿 닫기 확인에 모을 줄(작업 중인 세션). 없으면 null. harness가 있으면 줄 앞에 하니스 점을 그린다. */
  quitItem?(tab: Tab & { data: D }): Promise<{ label: string; workspace: string; harness?: Harness } | null>;
  /**
   * 닫으면 사라질, 저장하지 못한 수정(편집기 탭의 바깥 변경 띠). 없으면 null. 앱 설정 '닫기 전 확인'과 상관없이 탭 하나·여럿·창
   * 닫기에서 모아 묻는다(VS Code처럼 저장 못 한 수정은 늘 묻는다).
   */
  discardItem?(tab: Tab & { data: D }): Promise<{ label: string; workspace: string } | null>;
  /**
   * 닫기 확정 직전에 동기로 부른다. 마지막 discardItem 뒤에 새 수정이 생겼으면 true — 닫기 흐름이 discardItem을 다시 모아
   * 저장을 마친 뒤 닫는다(워크스페이스를 닫으면 뿌리가 풀려 그 뒤의 쓰기는 거절된다).
   */
  changedSinceDiscard?(tab: Tab & { data: D }): boolean;
}

export function defineTabKind<D>(kind: TabKind<D>): TabKind<D> {
  return kind;
}

const modules = import.meta.glob<{ default: TabKind<never> }>('./*/index.ts', { eager: true });
let table: Map<string, TabKind<never>> | null = null;

function kinds(): Map<string, TabKind<never>> {
  if (!table) {
    table = new Map();
    for (const m of Object.values(modules)) table.set(m.default.id, m.default);
  }
  return table;
}

export function getTabKind(id: TabKindId): TabKind<never> | undefined {
  return kinds().get(id);
}

export function allTabKinds(): TabKind<never>[] {
  return [...kinds().values()];
}

/** 시험이 가짜 종류를 넣을 때 쓴다. 같은 id면 바꾼다. */
export function registerTabKind<D>(kind: TabKind<D>): void {
  kinds().set(kind.id, kind as unknown as TabKind<never>);
}
