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
  const rows = (): Line[] =>
    (models()?.harnesses ?? []).flatMap((h): Line[] =>
      h.error ? [{ harness: h.harness, error: h.error }] : h.models.map((m) => ({ harness: h.harness, row: m })),
    );
  const change = async (id: string, tier: ModelTier) => {
    try {
      await setTier(id, tier);
    } catch (e) {
      void toast({ kind: 'error', message: t('settings.save.failed', { error: messageOf(e) }) });
    }
  };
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
          <For each={rows()} fallback={<tr><td colSpan={6} class="empty">{t('settings.models.empty')}</td></tr>}>
            {(r) => (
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
                          onChange={(v) => void change(m.id, v)}
                        />
                      </td>
                      <td class="n">{score(m.score?.coding)}</td>
                      <td class="n">{score(m.score?.reasoning)}</td>
                      <td class="n">{score(m.score?.agent)}</td>
                    </tr>
                  );
                }}
              </Show>
            )}
          </For>
        </tbody>
      </table>
    </Section>
  );
}
