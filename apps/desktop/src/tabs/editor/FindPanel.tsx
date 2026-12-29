// 파일 안 찾기 · 바꾸기 창(목업 11 '편집기 찾기'). 찾기 · 바꾸기 동작은 @codemirror/search 그대로이고 창만 그린다(createPanel).
// 창의 위치(편집기는 오른쪽 위에 뜨고, 노트북 셀은 셀 안 자리를 차지한다)는 cm.ts의 테마가 정한다.
import { closeSearchPanel, findNext, findPrevious, getSearchQuery, replaceAll, replaceNext, SearchQuery, setSearchQuery } from '@codemirror/search';
import type { EditorState } from '@codemirror/state';
import { runScopeHandlers, type EditorView, type Panel, type ViewUpdate } from '@codemirror/view';
import { batch, createRenderEffect, createSignal, Show, type JSX } from 'solid-js';
import { render } from 'solid-js/web';
import { t } from '../../i18n';
import '../../overlays/overlays.css';
import { Chevron } from '../../ui/chevron';
import { Icon } from '../../ui/icons';
import './find.css';

/** 세는 결과 수의 위(VS Code와 같다). 넘으면 '19999+'. */
const MAX_COUNT = 19999;
/** 이보다 큰 문서는 결과를 세지 않는다(전체를 훑어야 한다. 문자열 찾기는 1M 글자에 60ms쯤). */
const MAX_COUNT_DOC = 5_000_000;
/** 이보다 큰 문서는 입력이 멈춘 뒤에 센다. */
const LATER_COUNT_DOC = 200_000;

/** 결과의 자리. null이면 세지 않았다. */
type Hits = { from: number[]; to: number[]; more: boolean } | null;

function collect(state: EditorState, query: SearchQuery): Hits {
  if (state.doc.length > MAX_COUNT_DOC) return null;
  const hits = { from: [] as number[], to: [] as number[], more: false };
  if (!query.valid) return hits;
  const cursor = query.getCursor(state);
  for (let next = cursor.next(); !next.done; next = cursor.next()) {
    if (hits.from.length === MAX_COUNT) return { ...hits, more: true };
    hits.from.push(next.value.from);
    hits.to.push(next.value.to);
  }
  return hits;
}

/** 결과가 달라지는 조건이 같다(바꿀 글은 결과를 바꾸지 않는다). */
const sameSearch = (a: SearchQuery, b: SearchQuery) =>
  a.search === b.search && a.caseSensitive === b.caseSensitive && a.regexp === b.regexp && a.wholeWord === b.wholeWord;

type QueryPatch = Partial<Pick<SearchQuery, 'search' | 'replace' | 'caseSensitive' | 'regexp' | 'wholeWord'>>;

function Toggle(props: { on: boolean; title: string; onClick: () => void; children: JSX.Element }) {
  return (
    <button type="button" class="tg" classList={{ on: props.on }} aria-pressed={props.on} aria-label={props.title} title={props.title} onClick={() => props.onClick()}>
      {props.children}
    </button>
  );
}

function Action(props: { off?: boolean; title: string; name: string; onClick: () => void }) {
  return (
    // disabled를 쓰지 않는다: 누른 단추가 꺼지면(모두 바꾸기 → 결과 0) 초점이 창 밖으로 나가 Esc가 듣지 않는다.
    <button type="button" class="ic" classList={{ off: props.off }} aria-disabled={props.off} aria-label={props.title} title={props.title} onClick={() => props.onClick()}>
      <Icon name={props.name} size={15} />
    </button>
  );
}

export function findPanel(view: EditorView): Panel {
  let current = getSearchQuery(view.state);
  const [query, setQuery] = createSignal(current);
  const [hits, setHits] = createSignal<Hits>(null);
  const [selection, setSelection] = createSignal(view.state.selection.main);
  const [readOnly, setReadOnly] = createSignal(view.state.readOnly);
  const [replacing, setReplacing] = createSignal(false);

  let timer: ReturnType<typeof setTimeout> | undefined;
  const count = () => {
    clearTimeout(timer);
    if (view.state.doc.length <= LATER_COUNT_DOC) setHits(collect(view.state, current));
    else timer = setTimeout(() => setHits(collect(view.state, current)), 200);
  };

  const commit = (patch: QueryPatch) => {
    const { search, replace, caseSensitive, regexp, wholeWord } = current;
    const next = new SearchQuery({ search, replace, caseSensitive, regexp, wholeWord, ...patch });
    if (!next.eq(current)) view.dispatch({ effects: setSearchQuery.of(next) });
  };

  const status = () => {
    const found = hits();
    if (!query().search || !found) return '';
    if (found.from.length === 0) return t('editor.find.none');
    const { from, to } = selection();
    const at = found.from.indexOf(from);
    const total = found.more ? `${MAX_COUNT}+` : found.from.length;
    return t('editor.find.count', [at >= 0 && found.to[at] === to ? at + 1 : '?', total]);
  };
  const off = () => !query().valid || hits()?.from.length === 0;

  let findInput!: HTMLInputElement;
  let replaceInput: HTMLInputElement | undefined;

  const dom = document.createElement('div');
  dom.className = 'ov fnd';
  dom.setAttribute('data-probe', 'tab.editor.find');
  dom.addEventListener('keydown', (e) => {
    if (runScopeHandlers(view, e, 'search-panel')) e.preventDefault();
    else if (e.keyCode === 13 && e.target === findInput) {
      e.preventDefault();
      (e.shiftKey ? findPrevious : findNext)(view);
    } else if (e.keyCode === 13 && e.target === replaceInput) {
      e.preventDefault();
      replaceNext(view);
    }
  });
  // 단추를 눌러도 초점은 입력 칸에 남는다(맥 웹 엔진은 단추에 초점을 주지 않아 Enter · Esc가 끊긴다).
  dom.addEventListener('mousedown', (e) => {
    if ((e.target as Element).closest('button')) e.preventDefault();
  });

  // 입력 칸의 값은 다를 때만 쓴다(치는 중에 다시 쓰면 커서와 한글 조합이 깨진다).
  const bind = (el: HTMLInputElement, value: () => string) => {
    createRenderEffect(() => {
      const next = value();
      if (el.value !== next) el.value = next;
    });
  };

  const dispose = render(
    () => (
      <>
        <Show when={!readOnly()}>
          <button
            type="button"
            class="ex"
            classList={{ open: replacing() }}
            aria-expanded={replacing()}
            aria-label={t('editor.find.toggleReplace')}
            title={t('editor.find.toggleReplace')}
            onClick={() => {
              // 접으면 사라지는 칸에 초점이 있으면 찾기 칸으로 옮긴다(초점이 창 밖으로 나가면 Esc가 듣지 않는다).
              if (view.root.activeElement === replaceInput) findInput.focus();
              setReplacing((v) => !v);
            }}
          >
            <Chevron dir={replacing() ? 'down' : 'right'} kind="toggle" />
          </button>
        </Show>
        <div class="rw">
          <span class="in ovfield">
            <input
              ref={(el) => {
                findInput = el;
                bind(el, () => query().search);
              }}
              type="text"
              {...{ 'main-field': 'true' }}
              placeholder={t('editor.find.find')}
              aria-label={t('editor.find.find')}
              spellcheck={false}
              autocomplete="off"
              autocorrect="off"
              autocapitalize="off"
              onInput={(e) => commit({ search: e.currentTarget.value })}
            />
            <Toggle on={query().caseSensitive} title={t('editor.find.matchCase')} onClick={() => commit({ caseSensitive: !current.caseSensitive })}>
              Aa
            </Toggle>
            <Toggle on={query().wholeWord} title={t('editor.find.wholeWord')} onClick={() => commit({ wholeWord: !current.wholeWord })}>
              <u>ab</u>
            </Toggle>
            <Toggle on={query().regexp} title={t('editor.find.regexp')} onClick={() => commit({ regexp: !current.regexp })}>
              .*
            </Toggle>
          </span>
          <span class="n" aria-live="polite">
            {status()}
          </span>
          <span class="sp" />
          <Action name="arrow-up" title={t('editor.find.previous')} off={off()} onClick={() => findPrevious(view)} />
          <Action name="arrow-down" title={t('editor.find.next')} off={off()} onClick={() => findNext(view)} />
          <Action name="x" title={t('editor.find.close')} onClick={() => closeSearchPanel(view)} />
        </div>
        <Show when={replacing() && !readOnly()}>
          <div class="rw">
            <span class="in ovfield">
              <input
                ref={(el) => {
                  replaceInput = el;
                  bind(el, () => query().replace);
                }}
                type="text"
                placeholder={t('editor.find.replace')}
                aria-label={t('editor.find.replace')}
                spellcheck={false}
                autocomplete="off"
                autocorrect="off"
                autocapitalize="off"
                onInput={(e) => commit({ replace: e.currentTarget.value })}
              />
            </span>
            <Action name="replace" title={t('editor.find.replace')} off={off()} onClick={() => replaceNext(view)} />
            <Action name="replace-all" title={t('editor.find.replaceAll')} off={off()} onClick={() => replaceAll(view)} />
          </div>
        </Show>
      </>
    ),
    dom,
  );

  return {
    dom,
    top: true,
    mount() {
      count();
      findInput.select();
    },
    update(update: ViewUpdate) {
      const next = getSearchQuery(update.state);
      const stale = update.docChanged || !sameSearch(next, current);
      current = next;
      batch(() => {
        setQuery(next);
        setSelection(update.state.selection.main);
        setReadOnly(update.state.readOnly);
        if (stale) count();
      });
    },
    destroy() {
      clearTimeout(timer);
      dispose();
    },
  };
}
