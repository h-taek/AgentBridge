// 보드 캐릭터의 세션 모자 (0.10.0). 그리기와 떨어진 순수 데이터라 시험이 바로 부른다.
//
// 같은 하니스의 세션끼리 모자 모양과 색으로 가른다. 세션 id로 정해 탭을 열고 닫아도 같은 모자다.
export interface Hat {
  shape: 'beanie' | 'cap' | 'top' | 'bow';
  color: string;
}
export const HAT_ROWS: Record<Hat['shape'], string[]> = {
  beanie: ['...p...', '.hhhhh.', 'hhhhhhh'],
  cap: ['.hhhh...', 'hhhhhh..', 'hhhhhhhh'],
  top: ['.hhhh.', '.hhhh.', 'hhhhhh'],
  bow: ['hh.hh', 'hhhhh', '.h.h.'],
};
const HAT_SHAPES: Hat['shape'][] = ['beanie', 'cap', 'top', 'bow'];
const HAT_COLORS = ['#4cc9f0', '#f72585', '#ffd166', '#06d6a0', '#9b5de5', '#ff8c42'];
export const HAT_POM = '#f4f4f4';

/** 세션 id로 고르는 모자. 모양 넷 × 색 여섯. */
export function hatFor(sessionId: string): Hat {
  let h = 0;
  for (let i = 0; i < sessionId.length; i++) h = (h * 31 + sessionId.charCodeAt(i)) >>> 0;
  return {
    shape: HAT_SHAPES[h % HAT_SHAPES.length],
    color: HAT_COLORS[Math.floor(h / HAT_SHAPES.length) % HAT_COLORS.length],
  };
}
