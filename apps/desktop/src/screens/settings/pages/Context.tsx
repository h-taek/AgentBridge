// 컨텍스트 페이지(목업 09 #p-ctx): core 설정. 깨진 파일이면 모든 입력을 막는다(명세 7절 •2).
// 우선순위는 칩을 끌어 순서를 바꾸고, 고정이면 하니스 하나만 고르는 줄이 보인다.
import { For, Show, createSignal, onCleanup } from 'solid-js';
import type { Harness, RefineModel, RefinePolicy, AssistantDetail, SettingsPatch } from '@ergane/ui/protocol';
import { t } from '../../../i18n';
import { toast } from '../../../overlays';
import { Select } from '../../../ui/controls';
import { coreErrors, coreFailure, coreValues, messageOf, saveCore } from '../data';
import { DETAILS, HARNESSES, harnessName, isWholeFileBroken, moveItem, POLICIES, REFINE_MODELS, SNAPSHOT_RANGE } from '../model';
import { Row, Section } from '../parts';
import { RangeInput } from './RangeInput';
import { dragWithPointer } from '../../../shell/drag';
import { winOf } from '../../../ui/windows';

/** core 설정을 쓰고, 실패하면 알린다. */
export async function save(patch: SettingsPatch): Promise<void> {
  try {
    await saveCore(patch);
  } catch (e) {
    void toast({ kind: 'error', message: t('settings.save.failed', { error: messageOf(e) }) });
  }
}

/** 우선순위 칩. 끌어 놓은 칩을 놓은 칩 자리로 옮기고 그 순서를 core에 쓴다. */
function PriorityChips(props: { order: Harness[]; disabled: boolean }) {
  const [dragging, setDragging] = createSignal<Harness | null>(null);
  let stop: (() => void) | undefined;
  onCleanup(() => stop?.());
  const start = (e: PointerEvent, from: Harness) => {
    if (props.disabled || e.button !== 0) return;
    stop?.();
    const chip = e.currentTarget as HTMLElement;
    const group = chip.parentElement;
    const win = winOf(chip);
    setDragging(from);
    stop = dragWithPointer(e, () => {}, (up) => {
      setDragging(null);
      const hit = up && win.document.elementFromPoint(up.clientX, up.clientY)?.closest<HTMLElement>('[data-harness]');
      if (!hit || !group?.contains(hit) || props.disabled) return;
      const target = props.order.findIndex((h) => h === hit.dataset.harness);
      if (target < 0 || props.order[target] === from || !props.order.includes(from)) return;
      void save({ 'refine.priorityOrder': moveItem(props.order, from, target) });
    });
  };
  return (
    <div class="order" data-probe="settings.priority">
      <For each={props.order}>
        {(h, i) => (
          <span
            class="chip"
            classList={{ drag: dragging() === h, off: props.disabled }}
            data-harness={h}
            data-probe={`settings.priority.${h}`}
            onPointerDown={(e) => start(e, h)}
          >
            <em>{i() + 1}</em>
            {harnessName(h)}
          </span>
        )}
      </For>
    </div>
  );
}

export function Context() {
  const broken = () => isWholeFileBroken(coreErrors());
  const err = (key: string) => coreErrors().find((e) => e.key === key)?.message;
  const values = () => coreValues();
  const policy = () => values()?.['refine.policy'] ?? 'active';
  const policyOptions = () => POLICIES.map((p) => ({ value: p, label: t(`settings.policy.${p}`) }));
  const modelOptions = () => REFINE_MODELS.map((m) => ({ value: m, label: m === 'default' ? t('settings.refineModel.default') : m }));
  const harnessOptions = () => HARNESSES.map((h) => ({ value: h, label: harnessName(h) }));
  const detailOptions = () => DETAILS.map((d) => ({ value: d, label: t(`settings.detail.${d}`) }));
  return (
    <Show
      when={values()}
      fallback={
        <Show when={coreFailure()} fallback={<p class="dim">{t('settings.core.waiting')}</p>}>
          <p class="warn">{t('settings.core.error', { error: coreFailure()! })}</p>
        </Show>
      }
    >
      <Show when={broken()}>
        <p class="warn banner">{t('settings.broken')}</p>
      </Show>
      <Section title={t('settings.section.summary')}>
        <Row id="policy" name={t('settings.row.policy')} desc={t('settings.row.policy.desc')} disabled={broken()}>
          <Select<RefinePolicy>
            options={policyOptions()}
            value={policy()}
            disabled={broken()}
            onChange={(v) => void save({ 'refine.policy': v })}
          />
        </Row>
        <Show when={policy() === 'priority'}>
          <Row id="priority" name={t('settings.row.priority')} desc={t('settings.row.priority.desc')} disabled={broken()}>
            <PriorityChips order={values()!['refine.priorityOrder']} disabled={broken()} />
          </Row>
        </Show>
        <Show when={policy() === 'fixed'}>
          <Row id="fixedHarness" name={t('settings.row.fixedHarness')} desc={t('settings.row.fixedHarness.desc')} disabled={broken()}>
            <Select<Harness>
              options={harnessOptions()}
              value={values()!['refine.fixedCli']}
              disabled={broken()}
              onChange={(v) => void save({ 'refine.fixedCli': v })}
            />
          </Row>
        </Show>
        {/* 이 설정을 모르는 옛 core(원격 기기)에는 값이 없다. */}
        <Show when={policy() !== 'off' && values()!['refine.model']}>
          <Row id="refineModel" name={t('settings.row.refineModel')} desc={t('settings.row.refineModel.desc')} disabled={broken()}>
            <Select<RefineModel>
              options={modelOptions()}
              value={values()!['refine.model']}
              disabled={broken()}
              onChange={(v) => void save({ 'refine.model': v })}
            />
          </Row>
        </Show>
      </Section>
      <Section title={t('settings.section.history')}>
        <Row id="detail" name={t('settings.row.detail')} desc={t('settings.row.detail.desc')} disabled={broken()}>
          <Select<AssistantDetail>
            options={detailOptions()}
            value={values()!['turns.assistantDetail']}
            disabled={broken()}
            onChange={(v) => void save({ 'turns.assistantDetail': v })}
          />
        </Row>
        <Row
          id="snapshots"
          name={t('settings.row.snapshots')}
          desc={t('settings.row.snapshots.desc')}
          warn={err('memory.maxArchiveSnapshots')}
          disabled={broken()}
        >
          <RangeInput
            probe="settings.input.snapshots"
            value={values()!['memory.maxArchiveSnapshots']}
            min={SNAPSHOT_RANGE.min}
            max={SNAPSHOT_RANGE.max}
            disabled={broken()}
            onCommit={(n) => void save({ 'memory.maxArchiveSnapshots': n })}
          />
        </Row>
      </Section>
    </Show>
  );
}
