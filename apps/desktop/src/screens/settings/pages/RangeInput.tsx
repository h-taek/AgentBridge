// 정수 입력 칸. 범위 안의 정수일 때만 확정한다(Enter 또는 칸을 떠날 때). 범위 밖이면 경고만 보이고 저장하지 않는다.
import { Show, createSignal } from 'solid-js';
import { t } from '../../../i18n';
import { parseRange } from '../model';

export function RangeInput(props: {
  probe: string;
  value: number;
  min: number;
  max: number;
  disabled?: boolean;
  onCommit: (n: number) => void;
}) {
  const [draft, setDraft] = createSignal<string | null>(null);
  const shown = () => draft() ?? String(props.value);
  const invalid = () => draft() !== null && parseRange(draft()!, props.min, props.max) === null;
  const commit = () => {
    const d = draft();
    setDraft(null);
    if (d === null) return;
    const n = parseRange(d, props.min, props.max);
    if (n !== null && n !== props.value) props.onCommit(n);
  };
  return (
    <span class="num-wrap">
      <input
        class="num"
        type="text"
        inputmode="numeric"
        data-probe={props.probe}
        value={shown()}
        disabled={props.disabled}
        classList={{ bad: invalid() }}
        onInput={(e) => setDraft(e.currentTarget.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === 'Enter') e.currentTarget.blur();
          if (e.key === 'Escape') setDraft(null);
        }}
      />
      <Show when={invalid()}>
        <em class="warn">{t('settings.range.hint', { min: props.min, max: props.max })}</em>
      </Show>
    </span>
  );
}
