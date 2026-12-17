// 사용량 페이지(목업 09 #p-acct): 하니스마다 요금제와 5시간 · 주간 잔량, 회복 시각. 읽기만 한다.
import { For, Show, createSignal, onCleanup, onMount, type Accessor } from 'solid-js';
import type { UsageSnapshot, UsageWindow } from '@agentbridge/ui/protocol';
import { t } from '../../../i18n';
import { usage } from '../data';
import { HARNESSES, HARNESS_NAME } from '../model';
import { Row, Section } from '../parts';

const MINUTE = 60_000;

/** 회복까지 남은 시간을 한 줄 글로. 일 · 시간 · 분 중 큰 단위 둘만 쓴다. */
export function resetText(ms: number): string {
  const minutes = Math.max(0, Math.floor(ms / MINUTE));
  const days = Math.floor(minutes / 1440);
  const hours = Math.floor((minutes % 1440) / 60);
  const mins = minutes % 60;
  if (days >= 1) return t('settings.usage.resets.d', { d: days, h: hours });
  if (hours >= 1) return t('settings.usage.resets.hm', { h: hours, m: mins });
  return t('settings.usage.resets.m', { m: mins });
}

function windowValue(w: UsageWindow, now: number): string {
  const left = Math.round(Math.min(100, Math.max(0, 100 - w.usedPercent)));
  const text = t('settings.usage.left', { p: left });
  return w.resetsAt == null ? text : `${text} · ${resetText(w.resetsAt - now)}`;
}

function Block(props: { snap: UsageSnapshot; now: Accessor<number> }) {
  return (
    <Section title={HARNESS_NAME[props.snap.cli]}>
      <Show when={props.snap.planName}>
        <Row id={`plan.${props.snap.cli}`} name={props.snap.planName!} />
      </Show>
      <Show
        when={props.snap.status === 'ok'}
        fallback={<Row id={`status.${props.snap.cli}`} name={t(`settings.usage.status.${props.snap.status}`)} />}
      >
        <For each={props.snap.windows}>
          {(w) => (
            <Row id={`${props.snap.cli}.${w.id}`} name={t(w.id === 'session' ? 'settings.row.session' : 'settings.row.weekly')}>
              <span class="v">{windowValue(w, props.now())}</span>
            </Row>
          )}
        </For>
      </Show>
    </Section>
  );
}

/** 회복까지 남은 시간은 시간이 흐르면 줄어야 하므로 1분마다 현재 시각을 다시 잡는다. */
const TICK_MS = 60_000;

export function Usage() {
  const [now, setNow] = createSignal(Date.now());
  onMount(() => {
    const id = setInterval(() => setNow(Date.now()), TICK_MS);
    onCleanup(() => clearInterval(id));
  });
  const list = () => HARNESSES.flatMap((h) => usage().filter((s) => s.cli === h));
  return (
    <Show when={list().length > 0} fallback={<p class="dim">{t('settings.usage.empty')}</p>}>
      <For each={list()}>{(s) => <Block snap={s} now={now} />}</For>
    </Show>
  );
}
