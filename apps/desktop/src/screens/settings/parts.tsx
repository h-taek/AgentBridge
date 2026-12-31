// 설정 페이지의 공통 조각(목업 09): 소제목 묶음, '이름 · 한 줄 설명 | 오른쪽 값이나 조작' 줄, 경고 글, 펼치는 글.
import { Show, createSignal, type JSX } from 'solid-js';
import { t } from '../../i18n';

export function Section(props: { title: string; children: JSX.Element }) {
  return (
    <section class="ssec">
      <h3>{props.title}</h3>
      {props.children}
    </section>
  );
}

export function Row(props: { id: string; name: string; desc?: string; warn?: string; disabled?: boolean; children?: JSX.Element }) {
  return (
    <div class="srow" data-probe={`settings.row.${props.id}`} classList={{ off: props.disabled }}>
      <div class="sl">
        <b>{props.name}</b>
        <Show when={props.desc}>
          <small>{props.desc}</small>
        </Show>
        <Show when={props.warn}>
          <em class="warn">{props.warn}</em>
        </Show>
      </div>
      <div class="sc">{props.children}</div>
    </div>
  );
}

/** 긴 글을 '전문 보기'로 펼친다. 본문이 없으면 안내를 보인다(고지 파일이 아직 안 만들어진 빌드). */
export function Expand(props: { id: string; body: string | undefined; missing: string }) {
  const [open, setOpen] = createSignal(false);
  return (
    <div class="expand" data-probe={`settings.expand.${props.id}`}>
      <button type="button" class="btn" onClick={() => setOpen(!open())}>
        {open() ? t('settings.less') : t('settings.more')}
      </button>
      <Show when={open()}>
        <pre class="fulltext">{props.body ?? t(props.missing)}</pre>
      </Show>
    </div>
  );
}
