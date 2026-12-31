// 가려진 터미널의 WebGL 장치. 탭을 옮길 때마다 새로 만들면 셰이더와 글자 그림을 다시 만드느라 전환이 느리다. 최근에 본 것만 남기고
// 오래된 것부터 버린다(WebKit은 한 화면의 장치가 16개를 넘으면 먼저 만든 것을 빼앗는다).
export const KEEP_HIDDEN = 6;

/** 가려진 터미널의 장치를 버리는 함수. 오래전에 가려진 것이 앞이다. */
const hidden = new Set<() => void>();

/** 터미널이 가려졌다. 한도를 넘으면 가장 오래전에 가려진 터미널의 장치를 버린다. */
export function parkWebgl(drop: () => void): void {
  hidden.delete(drop);
  hidden.add(drop);
  for (const oldest of hidden) {
    if (hidden.size <= KEEP_HIDDEN) break;
    hidden.delete(oldest);
    oldest();
  }
}

/** 터미널이 다시 보이거나 장치를 버렸다. */
export function unparkWebgl(drop: () => void): void {
  hidden.delete(drop);
}
