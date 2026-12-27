// 사용량 줄(spec/02 5.1절, 목업 01 .sfoot .unit). 하니스마다 고리 하나와 잔량 숫자, 툴팁은 따로 그린다.
// 결과는 메모리에만 둔다. core가 5분마다 갱신하고 바뀌면 usage.changed를 보낸다.
import colors from '@ergane/assets/colors.json';
import type { Harness, UsageSnapshot } from '@ergane/ui/protocol';
import { For, Show, createEffect, createMemo, createSignal, on as track, onCleanup } from 'solid-js';
import { on, onReady, request } from '../core/client';
import { deviceOf } from '../core/ref';
import { t } from '../i18n';
import { state } from '../state/store';
import { openPopover } from '../overlays';
import { meters, type Meter } from './usageModel';

const COLORS = colors as Record<Harness, string>;
const NAMES: Record<Harness, string> = { claude: 'Claude', codex: 'Codex', agy: 'Antigravity', opencode: 'OpenCode', hermes: 'Hermes' };
const R = 7;
const CIRC = 2 * Math.PI * R;

const [snapshots, setSnapshots] = createSignal<UsageSnapshot[]>([]);

/** 초점 프로젝트의 기기 것을 보인다. */
const focusDevice = () => deviceOf(state.focusPath);

async function load(method: 'usage.get' | 'usage.refresh'): Promise<void> {
  try {
    const device = focusDevice();
    const { snapshots } = await request(method, {}, device);
    if (device === focusDevice()) setSnapshots(snapshots);
  } catch {
    // 조회 실패는 core가 하니스마다 status로 알린다. 요청 자체가 실패하면 지난 값을 둔다.
  }
}

/** 세션 목록 머리글 새로고침과 같은 일: 사용량을 바로 다시 조회한다. */
export const refreshUsage = () => load('usage.refresh');

function humanize(ms: number): string {
  const minutes = Math.floor(ms / 60_000);
  const hours = Math.floor(minutes / 60);
  const days = Math.floor(hours / 24);
  if (days >= 1) return t('shell.usage.dh', [days, hours % 24]);
  if (hours >= 1) return t('shell.usage.hm', [hours, minutes % 60]);
  return t('shell.usage.m', [minutes]);
}

function Tooltip(props: { m: Meter }) {
  const tip = () => props.m.tooltip;
  const line = () => {
    const { session, weekly } = tip();
    if (session !== null && weekly !== null) return t('shell.usage.both', [Math.round(session), Math.round(weekly)]);
    if (session !== null) return t('shell.usage.session', [Math.round(session)]);
    if (weekly !== null) return t('shell.usage.weekly', [Math.round(weekly)]);
    return t('shell.usage.unavailable');
  };
  return (
    <div class="usage-tip">
      <div class="h">{NAMES[props.m.harness] ?? props.m.harness}</div>
      <div>{line()}</div>
      <Show when={tip().resetsInMs !== null}>
        <div>{t('shell.usage.resetsIn', [humanize(tip().resetsInMs!)])}</div>
      </Show>
    </div>
  );
}

export function UsageStrip() {
  createEffect(
    track(createMemo(focusDevice), (_, before) => {
      // 다른 기기의 숫자를 남기지 않는다.
      if (before !== undefined) setSnapshots([]);
      void load('usage.get');
    }),
  );
  const offs = [on('usage.changed', () => void load('usage.get')), onReady(() => void load('usage.get'))];
  onCleanup(() => offs.forEach((off) => off()));
  const list = () => meters(snapshots(), Date.now());
  return (
    <Show when={list().length > 0}>
      {/* 데스크톱은 숫자를 늘 고리 옆에 둔다(spec/02 5.1절). */}
      <div class="usage">
        <For each={list()}>
          {(m) => {
            let el!: HTMLSpanElement;
            let close: (() => void) | null = null;
            const show = () => {
              close?.();
              close = openPopover(el.getBoundingClientRect(), () => <Tooltip m={m} />);
            };
            const hide = () => {
              close?.();
              close = null;
            };
            onCleanup(hide);
            return (
              <span
                ref={el}
                class="unit"
                classList={{ warn: m.warn, dim: m.dim }}
                data-harness={m.harness}
                onMouseEnter={show}
                onMouseLeave={hide}
              >
                <svg class="ring" viewBox="0 0 20 20" aria-hidden="true" data-probe="shell.left.usage">
                  <circle cx="10" cy="10" r={R} />
                  <Show when={m.fill > 0}>
                    <circle
                      cx="10"
                      cy="10"
                      r={R}
                      style={{ stroke: COLORS[m.harness] ?? 'var(--fg)' }}
                      stroke-dasharray={`${(m.fill * CIRC).toFixed(2)} ${CIRC.toFixed(2)}`}
                      transform="rotate(-90 10 10)"
                    />
                  </Show>
                </svg>
                <span class="num">{m.percent === null ? '—' : `${m.percent}%`}</span>
              </span>
            );
          }}
        </For>
      </div>
    </Show>
  );
}
