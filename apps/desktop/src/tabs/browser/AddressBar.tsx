// 주소 칸이 있는 위쪽 바(목업 10 .bbar). 일반 웹 페이지는 ← → ⟳와 과녁을 양옆에 달고, 워크스페이스 HTML은 주소 칸과 소스 단추만 둔다.
import { createSignal, onMount, Show, type JSX } from 'solid-js';
import { t } from '../../i18n';
import { Icon } from '../../ui/icons';

export function AddressBar(props: {
  value: string;
  icon?: 'globe' | 'file';
  onSubmit: (text: string) => void;
  left?: JSX.Element;
  right?: JSX.Element;
  /** 주소를 읽지 못했다는 안내. 입력 칸 아래에 붉게 뜬다. */
  error?: string;
  /** 처음부터 입력 칸에 초점을 둔다(빈 탭). */
  autofocus?: boolean;
  /** 불러오는 중이면 0~1, 아니면 null. 바 아래 모서리에 진행 막대를 그린다(spec/02 6.3절). */
  progress?: number | null;
}) {
  const [draft, setDraft] = createSignal<string | null>(null);
  let input!: HTMLInputElement;
  onMount(() => {
    if (props.autofocus) input.focus();
  });
  const shown = () => draft() ?? props.value;

  const finish = (apply: boolean) => {
    const text = draft();
    setDraft(null);
    if (apply && text !== null && text.trim() !== '') props.onSubmit(text);
  };

  return (
    <div class="bbar-wrap">
      <div class="bbar" data-probe="browser.top">
        {props.left}
        <span class="url" data-probe="browser.top.url">
          <Icon name={props.icon ?? 'globe'} size={13} />
          <input
            ref={input}
            type="text"
            spellcheck={false}
            autocapitalize="off"
            autocomplete="off"
            value={shown()}
            placeholder={t('browser.addressPlaceholder')}
            aria-label={t('browser.address')}
            onFocus={() => input.select()}
            onInput={(e) => setDraft(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.isComposing) return;
              if (e.key === 'Enter') {
                e.preventDefault();
                finish(true);
                input.blur();
              } else if (e.key === 'Escape') {
                e.preventDefault();
                e.stopPropagation();
                finish(false);
                input.blur();
              }
            }}
            onBlur={() => finish(false)}
          />
        </span>
        {props.right}
      </div>
      <Show when={props.progress != null}>
        <div class="bbar-progress" data-probe="browser.top.progress" style={{ width: `${Math.round(props.progress! * 1000) / 10}%` }} />
      </Show>
      <Show when={props.error}>
        <div class="bbar-err ovf" role="alert" data-probe="browser.top.error">
          {props.error}
        </div>
      </Show>
    </div>
  );
}
