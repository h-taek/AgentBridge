// 꺾쇠 선 아이콘(spec/02 6.1절). 여닫는 꺾쇠(묶음 머리·폴더·줄)는 18px, 드롭다운·아이콘 단추 안 꺾쇠는 14px다.
export type ChevronDir = 'down' | 'right' | 'up' | 'left';

const D: Record<ChevronDir, string> = {
  down: 'M7 10l5 5 5-5',
  right: 'M10 7l5 5-5 5',
  up: 'M7 14l5-5 5 5',
  left: 'M14 7l-5 5 5 5',
};

export function Chevron(props: { dir: ChevronDir; kind: 'toggle' | 'dropdown'; class?: string }) {
  const size = () => (props.kind === 'toggle' ? 18 : 14);
  return (
    <svg
      class={`i chev ${props.class ?? ''}`}
      data-chevron={props.kind}
      width={size()}
      height={size()}
      viewBox="0 0 24 24"
      aria-hidden="true"
    >
      <path d={D[props.dir]} />
    </svg>
  );
}
