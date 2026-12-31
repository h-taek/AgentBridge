// 세션 상태 점. 익스텐션 esbuild가 굽는 media/dots/*.svg와 같은 도형·색(@ergane/assets/colors.json)이다.
// 노는 상태는 채운 원, 진행 중은 도는 3/4 호, 완료는 링 안 체크, 실패는 링 안 X, 모름은 링 안 물음표, 닫힌 세션은 흐린 원.
import colors from '@ergane/assets/colors.json';
import type { Harness, SessionActivity } from '@ergane/ui/protocol';
import { Match, Switch } from 'solid-js';
import { everyWindow } from './windows';

const COLORS = colors as Record<Harness, string>;
const R = 6;
/** 하니스 색. 모르는 하니스(새 core가 더한 값)는 기본 글자색(spec/03 2.2절). */
export const harnessColor = (h: Harness) => COLORS[h] ?? 'var(--fg)';

// 도는 점은 모두 같은 순간에 움직인다. 뜬 시각대로 두면 점마다 다른 때에 움직여 창을 다시 합성하는 횟수가 점 수만큼 는다(research 13 20절).
everyWindow((w) => {
  w.document.addEventListener('animationstart', (e) => {
    if (e.animationName !== 'dot-spin') return;
    for (const a of (e.target as Element).getAnimations()) a.startTime = 0;
  });
});

export function StatusDot(props: { harness: Harness; activity: SessionActivity; closed?: boolean; size?: number }) {
  const color = () => harnessColor(props.harness);
  const ring = () => <circle cx="8" cy="8" r={R} fill="none" stroke={color()} stroke-width="1.3" />;
  return (
    <svg
      class="dot"
      classList={{ spin: !props.closed && props.activity === 'running' }}
      width={props.size ?? 16}
      height={props.size ?? 16}
      viewBox="0 0 16 16"
      data-activity={props.closed ? 'closed' : props.activity}
      aria-hidden="true"
    >
      <g transform="translate(8,8) scale(0.75) translate(-8,-8)" opacity={props.closed ? 0.4 : 1}>
        <Switch fallback={<circle cx="8" cy="8" r={R} fill={color()} />}>
          <Match when={!props.closed && props.activity === 'running'}>
            <path
              d={`M8 ${8 - R} A${R} ${R} 0 1 1 ${8 - R} 8`}
              fill="none"
              stroke={color()}
              stroke-width="2"
              stroke-linecap="round"
            />
          </Match>
          <Match when={!props.closed && props.activity === 'done'}>
            {ring()}
            <path
              d="M5.0 8.3 L6.9 10.2 L11.0 6.0"
              fill="none"
              stroke={color()}
              stroke-width="2.1"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </Match>
          <Match when={!props.closed && props.activity === 'failed'}>
            {ring()}
            <path d="M5.7 5.7 L10.3 10.3 M10.3 5.7 L5.7 10.3" fill="none" stroke={color()} stroke-width="2.1" stroke-linecap="round" />
          </Match>
          <Match when={!props.closed && props.activity === 'unknown'}>
            {ring()}
            <path d="M6.0 6.3 a2.05 2.05 0 1 1 2.0 2.05 v1.0" fill="none" stroke={color()} stroke-width="1.9" stroke-linecap="round" />
            <circle cx="8" cy="11.4" r="1" fill={color()} />
          </Match>
        </Switch>
      </g>
    </svg>
  );
}
