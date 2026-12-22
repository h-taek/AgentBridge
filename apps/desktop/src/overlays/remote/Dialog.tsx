// 원격 연결 창들의 틀. 확인 창(host.tsx의 ConfirmLayer)과 같은 면 · 자리이고 안에 입력 칸을 둔다.
import { onCleanup, onMount, type JSX } from 'solid-js';
import { holdOverlay } from '..';

export function Dialog(props: { title: string; probe: string; onClose: () => void; onSubmit?: () => void; children: JSX.Element }) {
  let box!: HTMLDivElement;
  const release = holdOverlay();
  const before = document.activeElement as HTMLElement | null;
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'Escape' && !e.isComposing) props.onClose();
    else if (e.key === 'Enter' && !e.isComposing && !(e.target instanceof HTMLButtonElement)) props.onSubmit?.();
    else if (e.key === 'Tab') {
      // Tab 초점을 창 안에 가둔다.
      const all = [...box.querySelectorAll<HTMLElement>('input, button')].filter((x) => !(x as HTMLButtonElement).disabled);
      const i = all.indexOf(document.activeElement as HTMLElement);
      all[e.shiftKey ? (i <= 0 ? all.length - 1 : i - 1) : (i + 1) % all.length]?.focus();
    } else {
      // 창 밖(뒤 화면)으로 가는 키와 앱 단축키를 막는다.
      e.stopPropagation();
      if (!box.contains(e.target as Node)) e.preventDefault();
      return;
    }
    e.preventDefault();
    e.stopPropagation();
  };
  const place = () => {
    const h = box.offsetHeight;
    box.style.top = `${Math.max(8, Math.min(window.innerHeight * 0.32 - h / 2, window.innerHeight - h - 8))}px`;
  };
  window.addEventListener('keydown', onKey, true);
  window.addEventListener('resize', place);
  onMount(() => {
    place();
    (box.querySelector<HTMLElement>('input') ?? box.querySelector<HTMLElement>('button.pri'))?.focus();
  });
  onCleanup(() => {
    window.removeEventListener('keydown', onKey, true);
    window.removeEventListener('resize', place);
    release();
    before?.focus?.();
  });
  return (
    <>
      <div class="scr" />
      <div ref={box} class="ov dlg remote" role="dialog" aria-modal="true" aria-label={props.title} data-probe={props.probe}>
        <h4>{props.title}</h4>
        {props.children}
      </div>
    </>
  );
}
