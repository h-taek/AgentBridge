// 목록 끝 표시. 스크롤해서 보이면 다음 묶음을 읽는다(무한 스크롤). Git 그래프와 GitHub 묶음이 쓴다.
import { createEffect, onCleanup, onMount } from 'solid-js';

/**
 * @param load 다음 묶음을 읽는다.
 * @param watch 읽기가 끝나 목록이 바뀌었음을 알리는 값. 바뀌면 끝 표시를 다시 재어, 목록이 짧아 끝이 아직 보이면 이어서 읽는다.
 */
export function LoadMore(props: { load: () => Promise<void>; watch: () => unknown; probe?: string; class?: string }) {
  let el!: HTMLDivElement;
  onMount(() => {
    if (typeof IntersectionObserver === 'undefined') return;
    const scroller = (): HTMLElement | null => {
      for (let p = el.parentElement; p; p = p.parentElement) {
        if (/(auto|scroll)/.test(getComputedStyle(p).overflowY)) return p;
      }
      return null;
    };
    const load = async () => {
      // 줄이 붙는 동안 스크롤이 맨 아래에 붙어 따라가면 끝 표시가 계속 보여 남은 묶음을 한꺼번에 읽는다.
      // 읽기 전 스크롤 자리로 되돌려 새 줄이 아래에 붙게 한다.
      const sc = scroller();
      const top = sc?.scrollTop;
      await props.load();
      if (sc && top !== undefined) sc.scrollTop = top;
    };
    const io = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) void load();
    });
    io.observe(el);
    // 관찰을 새로 걸면 첫 판정을 다시 낸다.
    createEffect(() => {
      props.watch();
      io.unobserve(el);
      io.observe(el);
    });
    onCleanup(() => io.disconnect());
  });
  return <div ref={el} class={props.class ?? 'load-more'} data-probe={props.probe} aria-hidden="true" />;
}
