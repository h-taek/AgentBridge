// 브라우저 탭 전용 선 아이콘(목업 10의 i-back·i-fwd·i-target, 눈 모양 미리보기). 공통 아이콘(ui/icons)에 없는 것만 둔다.
import type { JSX } from 'solid-js';

// 값은 함수다: 한 번 만든 JSX 노드는 한 자리에만 붙는다(ui/icons.tsx와 같다).
const PATHS: Record<string, () => JSX.Element> = {
  back: () => <path d="M15 6l-6 6 6 6" />,
  fwd: () => <path d="M9 6l6 6-6 6" />,
  target: () => (
    <>
      <circle cx="12" cy="12" r="7.5" />
      <circle cx="12" cy="12" r="2.5" />
    </>
  ),
  minus: () => <path d="M5 12h14" />,
  plus: () => <path d="M12 5v14M5 12h14" />,
  preview: () => (
    <>
      <path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z" />
      <circle cx="12" cy="12" r="2.8" />
    </>
  ),
};

export function BrowserIcon(props: { name: 'back' | 'fwd' | 'target' | 'preview' | 'minus' | 'plus'; size?: number }) {
  const size = () => props.size ?? 15;
  return (
    <svg class="i" width={size()} height={size()} viewBox="0 0 24 24" aria-hidden="true">
      {PATHS[props.name]?.()}
    </svg>
  );
}
