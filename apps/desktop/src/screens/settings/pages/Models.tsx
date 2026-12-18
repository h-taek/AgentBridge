// 모델 페이지(목업 09 #p-model): 모델표. 등급만 고친다(models.set). 점수는 읽기만 한다.
import { For, Show } from 'solid-js';
import { TIERS } from '../model';
import type { Harness, ModelRow, ModelTier } from '@agentbridge/ui/protocol';
import { t } from '../../../i18n';
import { toast } from '../../../overlays';
import { Select } from '../../../ui/controls';
import { HARNESS_NAME } from '../model';
import { messageOf, models, setTier } from '../data';
import { Section } from '../parts';

const score = (v: number | undefined) => (v === undefined ? '—' : String(v));

export function Models() {
  type Line = { harness: Harness; row: ModelRow; error?: undefined } | { harness: Harness; row?: undefined; error: string };
  // 오류 줄을 맨 위에, 모델 줄은 하니스 순서로 묶고 그 안에서 이름 역순(새 버전이 위)으로 둔다. 등급이 off인 모델은 구분선 아래로 모은다.
  const lines = () => {
    const all = models()?.harnesses ?? [];
    const order = all.map((h) => h.harness);
    const errors: Line[] = all.flatMap((h): Line[] => (h.error ? [{ harness: h.harness, error: h.error }] : []));
    const rows = all
      .flatMap((h) => (h.error ? [] : h.models.map((m) => ({ harness: h.harness, row: m }))))
      .sort((a, b) => order.indexOf(a.harness) - order.indexOf(b.harness) || b.row.id.localeCompare(a.row.id, undefined, { numeric: true }));
    return { on: [...errors, ...rows.filter((r) => r.row.tier !== 'off')], off: rows.filter((r) => r.row.tier === 'off') };
  };
  const change = async (harness: Harness, id: string, tier: ModelTier) => {
    try {
      await setTier(harness, id, tier);
    } catch (e) {
      void toast({ kind: 'error', message: t('settings.save.failed', { error: messageOf(e) }) });
    }
  };
  const line = (r: Line) => (
    <Show
      when={r.row}
      fallback={
        <tr>
          <td colSpan={6} class="warn">
            {HARNESS_NAME[r.harness]} · {t('settings.models.harnessError', { error: r.error ?? '' })}
          </td>
        </tr>
      }
    >
      {(_) => {
        const m = r.row!;
        return (
          <tr data-probe={`settings.models.row.${m.id}`}>
            <td>
              <span class="mid">{m.id}</span>
              <Show when={!m.score}>
                <em class="dim">{t('settings.models.noScore')}</em>
              </Show>
            </td>
            <td>{HARNESS_NAME[r.harness]}</td>
            <td>
              <Select<ModelTier>
                options={TIERS.map((v) => ({ value: v, label: v }))}
                value={(m.tier ?? '') as ModelTier}
                onChange={(v) => void change(r.harness, m.id, v)}
              />
            </td>
            <td class="n">{score(m.score?.coding)}</td>
            <td class="n">{score(m.score?.reasoning)}</td>
            <td class="n">{score(m.score?.agent)}</td>
          </tr>
        );
      }}
    </Show>
  );
  return (
    <Section title={t('settings.row.tier')}>
      <p class="note">{t('settings.tier.note')}</p>
      <Show when={models()?.scoresError}>
        <p class="warn">{t('settings.models.scoresError', { error: models()!.scoresError! })}</p>
      </Show>
      <table class="mt" data-probe="settings.models.table">
        <thead>
          <tr>
            <th>{t('settings.col.model')}</th>
            <th>{t('settings.col.harness')}</th>
            <th>{t('settings.col.tier')}</th>
            <th class="n">{t('settings.col.coding')}</th>
            <th class="n">{t('settings.col.reasoning')}</th>
            <th class="n">{t('settings.col.agent')}</th>
          </tr>
        </thead>
        <tbody>
          <For each={lines().on} fallback={<tr><td colSpan={6} class="empty">{t('settings.models.empty')}</td></tr>}>
            {(r) => line(r)}
          </For>
          <Show when={lines().off.length > 0}>
            <tr class="sep" data-probe="settings.models.offSep">
              <td colSpan={6} />
            </tr>
            <For each={lines().off}>{(r) => line(r)}</For>
          </Show>
        </tbody>
      </table>
    </Section>
  );
}
