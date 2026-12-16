// 자리표시 탭(시험용). 탭 종류를 채우는 배치(D3 이후) 전에 탭 줄·그룹·분할·복원을 확인하려고 둔다.
// 검사 통로에서 `(await import('/src/state/store.ts')).openTab(<경로>, { id: 'p1', kind: 'placeholder', title: 'x', data: {} })`로 연다.
import { defineTabKind } from '../registry';
import { PlaceholderBody } from './Body';

export default defineTabKind<Record<string, unknown>>({
  id: 'placeholder',
  icon: 'file',
  title: (tab) => tab.title,
  Body: PlaceholderBody,
  serialize: (data) => data,
  restore: (json) => (typeof json === 'object' && json !== null ? (json as Record<string, unknown>) : null),
});
