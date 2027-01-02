// 끌기(분할선·오른쪽 패널 폭). 누른 요소가 포인터를 잡아(setPointerCapture) 창 밖·다른 웹뷰 위로 가도 움직임을 받고,
// 놓기·취소·포인터를 잃음·창이 초점을 잃음 중 무엇이 먼저 와도 구독을 모두 정리한다.
import { winOf } from '../ui/windows';

export function dragWithPointer(e: PointerEvent, onMove: (ev: PointerEvent) => void, finish?: (up: PointerEvent | null) => void): () => void {
  e.preventDefault();
  const el = e.currentTarget as HTMLElement;
  const id = e.pointerId;
  const win = winOf(el);
  try {
    el.setPointerCapture?.(id);
  } catch {
    // 잡지 못해도 요소 위 움직임은 받는다.
  }
  const move = (ev: Event) => onMove(ev as PointerEvent);
  let ended = false;
  const end = (ev?: Event) => {
    if (ended) return;
    ended = true;
    el.removeEventListener('pointermove', move);
    el.removeEventListener('pointerup', end);
    el.removeEventListener('pointercancel', end);
    el.removeEventListener('lostpointercapture', end);
    win.removeEventListener('blur', end);
    try {
      if (el.hasPointerCapture?.(id)) el.releasePointerCapture(id);
    } catch {
      // 이미 놓였다.
    }
    finish?.(ev?.type === 'pointerup' ? ev as PointerEvent : null);
  };
  el.addEventListener('pointermove', move);
  el.addEventListener('pointerup', end);
  el.addEventListener('pointercancel', end);
  el.addEventListener('lostpointercapture', end);
  win.addEventListener('blur', end);
  return end;
}
