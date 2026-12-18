// 모니터 카드 다섯 종류(spec/02 6.9절 표, 목업 10 모니터). 그림은 SVG로 직접 그린다(의존 없음).
// 머리: 제목 · 진행 막대는 오른쪽에 값 / 최댓값. 아래: 진행 막대 'NN% · 단위·설명', 도넛·꺾은선·막대의 범례. 맨 아래: 마지막 변경
// 시각(갱신 명령이 있으면 주기도)과 갱신 실패 문구. 카드는 칸 크기를 채우고 그림은 남는 높이에 맞춘다.
// 항목의 `color`는 그림의 칠과 범례 표시에만 쓴다(글자 색은 바꾸지 않는다). 값이 바뀌면 그림과 숫자가 이어서 움직인다(tween).
import { For, Index, Show, createMemo } from 'solid-js';
import type { LabelValue, MonitorItem, MonitorSeries } from '@agentbridge/ui/protocol';
import { language, t } from '../../i18n';
import {
  BAR_BASE,
  BAR_H,
  BAR_TOP,
  BAR_W,
  LINE_H,
  LINE_PAD,
  LINE_W,
  ago,
  barRatios,
  donutArcs,
  lineRange,
  mapPoint,
  progressRatio,
  seriesStyle,
  DONUT_C,
  DONUT_R,
  SHADES,
} from './model';
import { tweened } from './tween';

const fmt = (n: number) => new Intl.NumberFormat(language(), { maximumFractionDigits: 2 }).format(n);
/** 막대 · 진행 막대의 기본 칠. */
const FILL = '#e6e6e6';

function Footer(props: { item: MonitorItem; now: number }) {
  const text = createMemo(() => {
    const a = ago(props.item.updatedAt, props.now);
    if (!a) return '';
    if (a.kind === 'now') return t('monitor.time.now');
    if (a.kind === 'minutes') return t('monitor.time.minutes', [a.n]);
    if (a.kind === 'hours') return t('monitor.time.hours', [a.n]);
    return new Intl.DateTimeFormat(language(), { year: 'numeric', month: 'numeric', day: 'numeric' }).format(a.date);
  });
  const every = () => (props.item.watch ? t('monitor.every', [props.item.watch.every]) : '');
  return (
    <>
      <Show when={props.item.error}>
        {(e) => (
          <div class="merr" data-probe="monitor.card.error" title={e()}>
            {t('monitor.watchFailed', [e()])}
          </div>
        )}
      </Show>
      <div class="mfoot" data-probe="monitor.card.updated" title={props.item.watch?.cmd ?? props.item.updatedAt}>
        {every() ? `${text()} · ${every()}` : text()}
      </div>
    </>
  );
}

function ProgressCard(props: { item: Extract<MonitorItem, { kind: 'progress' }> }) {
  // eslint-disable-next-line solid/reactivity -- tweened가 이 함수를 효과 안에서 읽는다
  const shown = tweened(() => [props.item.value, props.item.max]);
  const pct = () => Math.round(progressRatio(shown()[0], shown()[1]) * 100);
  return (
    <>
      <div class="mt" data-probe="monitor.card.head">
        <span class="ttl">{props.item.title}</span>
        <span class="aside">{`${fmt(shown()[0])} / ${fmt(shown()[1])}`}</span>
      </div>
      <div class="pbar" data-probe="monitor.card.progress" role="progressbar" aria-valuenow={pct()} aria-valuemin={0} aria-valuemax={100}>
        <i style={{ width: `${progressRatio(shown()[0], shown()[1]) * 100}%`, background: props.item.color ?? FILL }} />
      </div>
      <div class="msub" data-probe="monitor.card.sub">
        {props.item.label ? `${pct()}% · ${props.item.label}` : `${pct()}%`}
      </div>
    </>
  );
}

function TextCard(props: { item: Extract<MonitorItem, { kind: 'text' }> }) {
  return (
    <>
      <div class="mt" data-probe="monitor.card.head">
        <span class="ttl">{props.item.title}</span>
      </div>
      <div class="mlog" data-probe="monitor.card.text">
        {props.item.text}
      </div>
    </>
  );
}

function Legend(props: { items: { color: string; label: string; value?: number; dash?: string; line?: boolean }[] }) {
  return (
    <div class="mlegend" data-probe="monitor.card.legend">
      <For each={props.items}>
        {(it) => (
          <span class="lg">
            <Show when={it.line} fallback={<i class="sw" style={{ background: it.color }} />}>
              <svg class="lsw" width="16" height="6" aria-hidden="true">
                <line x1="0" y1="3" x2="16" y2="3" stroke={it.color} stroke-width="2" stroke-dasharray={it.dash} />
              </svg>
            </Show>
            {it.label}
            <Show when={it.value !== undefined}>
              <span class="lv"> {fmt(it.value!)}</span>
            </Show>
          </span>
        )}
      </For>
    </div>
  );
}

function DonutCard(props: { item: Extract<MonitorItem, { kind: 'donut' }> }) {
  const view = createMemo(() => donutArcs(props.item.slices));
  const color = (i: number) => props.item.slices[i]?.color ?? SHADES[i % SHADES.length];
  // 조각마다 [길이, 시작]과 맨 끝에 합계를 함께 움직인다.
  // eslint-disable-next-line solid/reactivity -- tweened가 이 함수를 효과 안에서 읽는다
  const shown = tweened(() => [...view().arcs.flatMap((a) => [a.length, a.start]), view().total]);
  const total = () => shown()[shown().length - 1];
  return (
    <>
      <div class="mt" data-probe="monitor.card.head">
        <span class="ttl">{props.item.title}</span>
      </div>
      <div class="donut" data-probe="monitor.card.donut">
        <svg viewBox="0 0 100 100" aria-hidden="true">
          <circle cx="50" cy="50" r={DONUT_R} class="bg" />
          <Index each={view().arcs}>
            {(_arc, i) => {
              const length = () => shown()[i * 2] ?? 0;
              const start = () => shown()[i * 2 + 1] ?? 0;
              return (
                <circle
                  cx="50"
                  cy="50"
                  r={DONUT_R}
                  class="arc"
                  stroke={color(i)}
                  stroke-dasharray={`${length()} ${DONUT_C - length()}`}
                  stroke-dashoffset={-start()}
                />
              );
            }}
          </Index>
        </svg>
        <b>{view().approx ?? fmt(Number.isFinite(view().total) ? total() : view().total)}</b>
      </div>
      <Legend items={view().arcs.map((arc, i) => ({ color: color(i), label: arc.label, value: arc.value }))} />
    </>
  );
}

function LineCard(props: { item: Extract<MonitorItem, { kind: 'line' }> }) {
  const range = createMemo(() => lineRange(props.item.series));
  const styles = createMemo(() =>
    props.item.series.map((s: MonitorSeries, i) => ({ label: s.label, ...seriesStyle(i), color: s.color ?? seriesStyle(i).color })),
  );
  // 그림 위 좌표를 모두 이어 붙여 움직인다(점 수가 바뀌면 바로 놓는다).
  // eslint-disable-next-line solid/reactivity -- tweened가 이 함수를 효과 안에서 읽는다
  const coords = tweened(() =>
    props.item.series.flatMap((s) => s.points.flatMap(([x, y]) => mapPoint(x, y, range().x, range().y))),
  );
  const points = (si: number) => {
    let at = 0;
    for (let k = 0; k < si; k++) at += props.item.series[k].points.length * 2;
    const n = props.item.series[si]?.points.length ?? 0;
    const c = coords();
    const out: string[] = [];
    for (let j = 0; j < n; j++) out.push(`${c[at + j * 2]},${c[at + j * 2 + 1]}`);
    return out.join(' ');
  };
  const yTop = () => fmt(range().y.max);
  const yBottom = () => fmt(range().y.min);
  return (
    <>
      <div class="mt" data-probe="monitor.card.head">
        <span class="ttl">{props.item.title}</span>
      </div>
      <svg class="line" data-probe="monitor.card.line" viewBox={`0 0 ${LINE_W} ${LINE_H}`} aria-hidden="true">
        <text x="0" y={LINE_PAD.top + 3} class="ax">{yTop()}</text>
        <text x="0" y={LINE_H - LINE_PAD.bottom} class="ax">{yBottom()}</text>
        <Show when={props.item.yLabel}>
          <text x={LINE_PAD.left} y={LINE_PAD.top + 3} class="ax" text-anchor="start" dx="4">{props.item.yLabel}</text>
        </Show>
        <Show when={props.item.xLabel}>
          <text x={LINE_W} y={LINE_H - 2} class="ax" text-anchor="end">{props.item.xLabel}</text>
        </Show>
        <Index each={styles()}>
          {(st, i) => (
            <Show when={points(i) !== ''}>
              <polyline points={points(i)} stroke={st().color} stroke-dasharray={st().dash} />
            </Show>
          )}
        </Index>
      </svg>
      <Legend items={styles().map((p) => ({ color: p.color, label: p.label, dash: p.dash, line: true }))} />
    </>
  );
}

function BarCard(props: { item: Extract<MonitorItem, { kind: 'bar' }> }) {
  const bars = createMemo(() => props.item.bars as LabelValue[]);
  // eslint-disable-next-line solid/reactivity -- tweened가 이 함수를 효과 안에서 읽는다
  const ratios = tweened(() => barRatios(bars().map((b) => b.value)));
  // 막대가 많으면 값과 이름 글자를 줄 수 없다. 열 개 이하에서만 그리고, 나머지는 막대에 마우스를 올려 본다.
  const labelled = () => bars().length <= 10;
  return (
    <>
      <div class="mt" data-probe="monitor.card.head">
        <span class="ttl">{props.item.title}</span>
      </div>
      <svg class="bars" data-probe="monitor.card.bars" viewBox={`0 0 ${BAR_W} ${BAR_H}`} aria-hidden="true">
        <Index each={bars()}>
          {(b, i) => {
            const slot = () => BAR_W / Math.max(1, bars().length);
            const h = () => (ratios()[i] ?? 0) * (BAR_BASE - BAR_TOP);
            const x = () => i * slot() + slot() * 0.2;
            const w = () => slot() * 0.6;
            const value = () => (props.item.unit ? `${fmt(b().value)} ${props.item.unit}` : fmt(b().value));
            return (
              <g>
                <title>{`${b().label}: ${value()}`}</title>
                <rect x={x()} y={BAR_BASE - h()} width={w()} height={h()} rx="3" style={{ fill: b().color ?? FILL }} />
                <Show when={labelled()}>
                  <text x={x() + w() / 2} y={BAR_BASE - h() - 3}>{fmt(b().value)}</text>
                  <text x={x() + w() / 2} y={BAR_BASE + 12}>{b().label.slice(0, 6)}</text>
                </Show>
              </g>
            );
          }}
        </Index>
      </svg>
      <Show when={props.item.unit}>
        <div class="msub" data-probe="monitor.card.sub">{props.item.unit}</div>
      </Show>
    </>
  );
}

/** 카드 하나. 칸 크기를 채운다. */
export function MonitorCard(props: { item: MonitorItem; now: number }) {
  return (
    <section class="mc" data-probe="monitor.card" data-kind={props.item.kind} aria-label={props.item.title}>
      <Show when={props.item.kind === 'progress'}>
        <ProgressCard item={props.item as Extract<MonitorItem, { kind: 'progress' }>} />
      </Show>
      <Show when={props.item.kind === 'text'}>
        <TextCard item={props.item as Extract<MonitorItem, { kind: 'text' }>} />
      </Show>
      <Show when={props.item.kind === 'donut'}>
        <DonutCard item={props.item as Extract<MonitorItem, { kind: 'donut' }>} />
      </Show>
      <Show when={props.item.kind === 'line'}>
        <LineCard item={props.item as Extract<MonitorItem, { kind: 'line' }>} />
      </Show>
      <Show when={props.item.kind === 'bar'}>
        <BarCard item={props.item as Extract<MonitorItem, { kind: 'bar' }>} />
      </Show>
      <Footer item={props.item} now={props.now} />
    </section>
  );
}
