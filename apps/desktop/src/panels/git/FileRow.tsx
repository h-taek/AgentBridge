// 파일 줄(목업 05 .gf): 아이콘 · 이름 · 폴더 · +/− 줄 수 · (스테이징 단추) · 상태 글자. 변경 묶음과 Graph의 펼친 커밋이 같이 쓴다.
import { Show, type JSX } from 'solid-js';
import { t } from '../../i18n';
import { Icon } from '../../ui/icons';
import type { Change } from './api';
import { MinusIcon, PlusIcon } from './icons';
import { splitPath, statusClass } from './path';

/** 파일 줄: 아이콘 · 이름 · 폴더 · +/− 줄 수 · (스테이징 단추) · 상태 글자. */
export function FileRow(props: {
  change: Change;
  /** 줄 맨 앞(Graph에서 펼친 커밋의 줄기). */
  lead?: JSX.Element;
  on?: boolean;
  /** 스테이징 단추(줄에 올리면 보인다). 없으면 단추가 없다. */
  action?: { kind: 'stage' | 'unstage'; run: () => void };
  onOpen: () => void;
  probe?: string;
  class?: string;
}) {
  const parts = () => splitPath(props.change.path);
  const c = () => props.change;
  return (
    <div
      class={`gf ${props.class ?? ''}`}
      classList={{ on: props.on, del: c().status === 'D' }}
      data-probe={props.probe ?? 'git.file'}
      data-status={c().status}
      onClick={() => props.onOpen()}
    >
      {props.lead}
      <Icon name="file" size={14} />
      <span class="nm" title={c().origPath ? `${c().origPath} → ${c().path}` : c().path}>{parts().name}</span>
      <span class="pt">{parts().dir}</span>
      <Show when={(c().added ?? 0) > 0 || (c().deleted ?? 0) > 0}>
        <span class="pm">
          <Show when={(c().added ?? 0) > 0}>
            <ins>+{c().added}</ins>
          </Show>
          <Show when={(c().deleted ?? 0) > 0}>
            <del>−{c().deleted}</del>
          </Show>
        </span>
      </Show>
      <Show when={props.action}>
        {(a) => (
          <button
            type="button"
            class="sa"
            data-probe="git.file.action"
            title={t(a().kind === 'stage' ? 'git.action.stage' : 'git.action.unstage')}
            onClick={(e) => {
              e.stopPropagation();
              a().run();
            }}
          >
            {a().kind === 'stage' ? <PlusIcon /> : <MinusIcon />}
          </button>
        )}
      </Show>
      <span class={`s ${statusClass(c().status)}`}>{c().status}</span>
    </div>
  );
}
