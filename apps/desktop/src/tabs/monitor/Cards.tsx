// 모니터 카드 다섯 종류(spec/02 6.9절 표, 목업 10 모니터). 그림은 SVG로 직접 그린다(의존 없음).
// 머리: 제목 · 진행 막대는 오른쪽에 값 / 최댓값. 아래: 진행 막대 'NN% · 단위·설명', 도넛·꺾은선·막대의 범례. 맨 아래: 마지막 변경 시각.
import { For, Show, createMemo } from 'solid-js';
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

const fmt = (n: number) => new Intl.NumberFormat(language(), { maximumFractionDigits: 2 }).format(n);

function Updated(props: { iso: string; now: number }) {
  const text = createMemo(() => {
    const a = ago(props.iso, props.now);
    if (!a) return '';
    if (a.kind === 'now') return t('monitor.time.now');
    if (a.kind === 'minutes') return t('monitor.time.minutes', [a.n]);
    if (a.kind === 'hours') return t('monitor.time.hours', [a.n]);
    return new Intl.DateTimeFormat(language(), { year: 'numeric', month: 'numeric', day: 'numeric' }).format(a.date);
  });
  return (
    <div class="mfoot" data-probe="monitor.card.updated" title={props.iso}>
      {text()}
    </div>
  );
}

function ProgressCard(props: { item: Extract<MonitorItem, { kind: 'progress' }> }) {
  const pct = () => Math.round(progressRatio(props.item.value, props.item.max) * 100);
  return (
    <>
      <div class="mt" data-probe="monitor.card.head">
        <span class="ttl">{props.item.title}</span>
        <span class="aside">{`${fmt(props.item.value)} / ${fmt(props.item.max)}`}</span>
      </div>
      <div class="pbar" data-probe="monitor.card.progress" role="progressbar" aria-valuenow={pct()} aria-valuemin={0} aria-valuemax={100}>
        <i style={{ width: `${pct()}%` }} />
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
            <Show
              when={it.line}
              fallback={<i class="sw" style={{ background: it.color }} />}
            >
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
  return (
    <>
      <div class="mt" data-probe="monitor.card.head">
        <span class="ttl">{props.item.title}</span>
      </div>
      <div class="donut" data-probe="monitor.card.donut">
        <svg viewBox="0 0 100 100" aria-hidden="true">
          <circle cx="50" cy="50" r={DONUT_R} class="bg" />
          <For each={view().arcs}>
            {(arc) => (
              <circle
                cx="50"
                cy="50"
                r={DONUT_R}
                class="arc"
                stroke={arc.color}
                stroke-dasharray={`${arc.length} ${DONUT_C - arc.length}`}
                stroke-dashoffset={-arc.start}
              />
            )}
          </For>
        </svg>
        <b>{view().approx ?? fmt(view().total)}</b>
      </div>
      <Legend
        items={view().arcs.map((arc, i) => ({ color: SHADES[i % SHADES.length], label: arc.label, value: arc.value }))}
      />
    </>
  );
}

function LineCard(props: { item: Extract<MonitorItem, { kind: 'line' }> }) {
  const range = createMemo(() => lineRange(props.item.series));
  const paths = createMemo(() =>
    props.item.series.map((s: MonitorSeries, i) => ({
      label: s.label,
      ...seriesStyle(i),
      points: s.points.map(([x, y]) => mapPoint(x, y, range().x, range().y).join(',')).join(' '),
    })),
  );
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
        <For each={paths()}>
          {(p) => (
            <Show when={p.points !== ''}>
              <polyline points={p.points} stroke={p.color} stroke-dasharray={p.dash} />
            </Show>
          )}
        </For>
      </svg>
      <Legend items={paths().map((p) => ({ color: p.color, label: p.label, dash: p.dash, line: true }))} />
    </>
  );
}

function BarCard(props: { item: Extract<MonitorItem, { kind: 'bar' }> }) {
  const bars = createMemo(() => props.item.bars as LabelValue[]);
  const ratios = createMemo(() => barRatios(bars().map((b) => b.value)));
  // 막대가 많으면 값과 이름 글자를 줄 수 없다. 열 개 이하에서만 그리고, 나머지는 막대에 마우스를 올려 본다.
  const labelled = () => bars().length <= 10;
  return (
    <>
      <div class="mt" data-probe="monitor.card.head">
        <span class="ttl">{props.item.title}</span>
      </div>
      <svg class="bars" data-probe="monitor.card.bars" viewBox={`0 0 ${BAR_W} ${BAR_H}`} aria-hidden="true">
        <For each={bars()}>
          {(b, i) => {
            const slot = () => BAR_W / Math.max(1, bars().length);
            const h = () => ratios()[i()] * (BAR_BASE - BAR_TOP);
            const x = () => i() * slot() + slot() * 0.2;
            const w = () => slot() * 0.6;
            const value = () => (props.item.unit ? `${fmt(b.value)} ${props.item.unit}` : fmt(b.value));
            return (
              <g>
                <title>{`${b.label}: ${value()}`}</title>
                <rect x={x()} y={BAR_BASE - h()} width={w()} height={h()} rx="3" />
                <Show when={labelled()}>
                  <text x={x() + w() / 2} y={BAR_BASE - h() - 3}>{fmt(b.value)}</text>
                  <text x={x() + w() / 2} y={BAR_BASE + 12}>{b.label.slice(0, 6)}</text>
                </Show>
              </g>
            );
          }}
        </For>
      </svg>
      <Show when={props.item.unit}>
        <div class="msub" data-probe="monitor.card.sub">{props.item.unit}</div>
      </Show>
    </>
  );
}

/** 카드 하나. 목록의 순서를 그대로 따른다(화면이 정렬하지 않는다). */
export function MonitorCard(props: { item: MonitorItem; now: number }) {
  return (
    <section
      class="mc"
      classList={{ wide: props.item.kind === 'progress' }}
      data-probe="monitor.card"
      data-kind={props.item.kind}
      aria-label={props.item.title}
    >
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
      <Updated iso={props.item.updatedAt} now={props.now} />
    </section>
  );
}
