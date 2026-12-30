// 파일 안 찾기 · 바꾸기 창(목업 11 '편집기 찾기')과 줄 이동 창. 찾기 · 바꾸기 동작은 Monaco의 찾기 모델 그대로이고 창만 그린다.
// 편집기에서는 글 위 오른쪽에 뜨고, 노트북 셀에서는 셀 안 위쪽에 자리를 차지한다(find.css).
import { FindModelBoundToEditorModel, MATCHES_LIMIT } from 'monaco-editor/editor/contrib/find/browser/findModel.js';
import { FindReplaceState, type FindQuery } from 'monaco-editor/editor/contrib/find/browser/findState.js';
import { createRenderEffect, createSignal, Show, type JSX } from 'solid-js';
import { render } from 'solid-js/web';
import { matches } from '../../commands/registry';
import { t } from '../../i18n';
import '../../overlays/overlays.css';
import { Chevron } from '../../ui/chevron';
import { Icon } from '../../ui/icons';
import { isHuge, replaceEverywhere } from './monaco/large';
import type { Editor } from './monaco/setup';
import './find.css';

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

export interface Find {
  open(): boolean;
  close(): boolean;
  /** 다음 · 이전 결과로 간다. 찾던 글이 없으면 창을 연다. */
  next(): void;
  previous(): void;
  /** 줄 번호를 받아 그 줄로 간다(⌥⌘G). */
  gotoLine(): void;
  /** 편집기에 초점이 있을 때의 단축키(setup.ts의 onKeys). */
  keys: Record<string, () => boolean | void>;
}

/** 편집기 하나의 찾기. 창은 `place`에 뜬다. */
export function createFind(editor: Editor, place: HTMLElement): Find {
  const state = new FindReplaceState();
  let shown: { dom: HTMLElement; focus(): void; dispose(): void } | null = null;
  let closeLine: (() => void) | null = null;

  /** 편집기에서 고른 글(한 줄, 100자까지)이 찾는 글이 된다. */
  const seed = () => {
    const at = editor.getSelection();
    if (!at || at.isEmpty() || at.startLineNumber !== at.endLineNumber || at.endColumn - at.startColumn > 100) return;
    state.change({ searchString: editor.getModel()!.getValueInRange(at), isRegex: false }, false);
  };
  const find: Find = {
    open() {
      seed();
      shown ??= panel(editor, state, place, () => find.close());
      shown.focus();
      return true;
    },
    close() {
      if (!shown) return false;
      const { dom, dispose } = shown;
      const inside = dom.contains(document.activeElement);
      shown = null;
      dispose();
      editor.getContainerDomNode().classList.remove('on-match');
      if (inside) editor.focus();
      return true;
    },
    next: () => step((m) => m.moveToNextMatch()),
    previous: () => step((m) => m.moveToPrevMatch()),
    gotoLine() {
      closeLine ??= linePanel(editor, place, () => {
        closeLine?.();
        closeLine = null;
        editor.focus();
      });
    },
    // ⇧⌘G는 앱의 '경로로 열기'라 넣지 않는다.
    keys: {
      'Cmd+F': () => find.open(),
      'Cmd+G': () => find.next(),
      F3: () => find.next(),
      'Shift+F3': () => find.previous(),
      'Alt+Cmd+G': () => find.gotoLine(),
      Escape: () => find.close(),
    },
  };
  const step = (move: (model: FindModelBoundToEditorModel) => void) => {
    if (!state.searchString) return void find.open();
    if (shown) return move(models.get(shown.dom)!);
    const model = new FindModelBoundToEditorModel(editor, state);
    move(model);
    model.dispose();
  };
  // 문서를 떼었다 다시 붙이면(setup.ts showMoreOnClick) 결과 표시가 지워진다. 창을 새로 만들어 다시 찾는다.
  editor.onDidChangeModel(() => {
    if (!shown || !editor.getModel()) return;
    shown.dispose();
    shown = panel(editor, state, place, () => find.close());
  });
  editor.onDidDispose(() => {
    shown?.dispose();
    closeLine?.();
    state.dispose();
  });
  return find;
}

/** 떠 있는 창의 찾기 모델. */
const models = new WeakMap<HTMLElement, FindModelBoundToEditorModel>();

function panel(editor: Editor, state: FindReplaceState, place: HTMLElement, close: () => void) {
  const model = new FindModelBoundToEditorModel(editor, state);
  /** 고른 자리가 몇 번째 결과인가. 결과가 아니면 0이다. */
  const position = () => {
    const selection = editor.getSelection()!;
    const touched = model._decorations.getCurrentMatchesPosition(selection);
    // 앞 결과와 맞닿아 있으면 그 앞 결과의 번호가 온다.
    return touched && ([touched, touched + 1].find((n) => model._decorations.getDecorationRangeAt(n - 1)?.equalsRange(selection)) ?? 0);
  };
  const read = () => ({
    search: state.searchString,
    replace: state.replaceString,
    caseSensitive: state.matchCase,
    wholeWord: state.wholeWord,
    regexp: state.isRegex,
    total: state.matchesCount,
    at: position(),
    readOnly: editor.getRawOptions().readOnly ?? false,
  });
  const [now, setNow] = createSignal(read());
  const [replacing, setReplacing] = createSignal(false);
  const update = () => {
    if (!editor.getModel()) return;
    setNow(read());
    // 고른 것이 찾은 결과면 '같은 글' 표시가 찾기 결과의 칠과 겹치지 않게 감춘다(monaco.css).
    editor.getContainerDomNode().classList.toggle('on-match', now().at !== 0);
  };
  const off = [state.onFindReplaceStateChange(update), editor.onDidChangeCursorSelection(update), editor.onDidChangeConfiguration(update)];

  const commit = (patch: Partial<FindQuery>) => state.change(patch, false);
  const status = () => {
    const { search, total, at } = now();
    if (!search) return '';
    if (total === 0) return t('editor.find.none');
    return t('editor.find.count', [at || '?', total >= MATCHES_LIMIT ? `${MATCHES_LIMIT}+` : total]);
  };
  const none = () => now().total === 0;
  const replaceAll = () => {
    if (!isHuge(editor.getModel()!)) return model.replaceAll();
    // Monaco는 큰 문서의 글 전체를 글자 하나로 꺼내지 못한다.
    const pattern = model._getReplacePattern();
    replaceEverywhere(
      editor,
      (scope) => model._findMatches([scope], pattern.hasReplacementPatterns, 2 ** 30),
      (m) => pattern.buildReplaceString(m.matches, false),
    );
  };

  let findInput!: HTMLInputElement;
  let replaceInput: HTMLInputElement | undefined;

  const dom = document.createElement('div');
  dom.className = 'ov fnd';
  dom.setAttribute('data-probe', 'tab.editor.find');
  models.set(dom, model);
  dom.addEventListener('keydown', (e) => {
    // 입력기가 처리하는 키(조합 중의 Enter 등)는 건드리지 않는다.
    if (e.keyCode === 229) return;
    const field = e.target === findInput || e.target === replaceInput;
    if (matches('Escape', e)) close();
    else if (field && matches('Enter', e)) {
      if (e.target === replaceInput) model.replace();
      else model.moveToNextMatch();
    } else if (e.target === findInput && matches('Shift+Enter', e)) model.moveToPrevMatch();
    else if (matches('Cmd+G', e) || matches('F3', e)) model.moveToNextMatch();
    else if (matches('Shift+F3', e)) model.moveToPrevMatch();
    else if (matches('Cmd+F', e)) findInput.select();
    else return;
    e.preventDefault();
    e.stopPropagation();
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
        <Show when={!now().readOnly}>
          <button
            type="button"
            class="ex"
            classList={{ open: replacing() }}
            aria-expanded={replacing()}
            aria-label={t('editor.find.toggleReplace')}
            title={t('editor.find.toggleReplace')}
            onClick={() => {
              // 접으면 사라지는 칸에 초점이 있으면 찾기 칸으로 옮긴다(초점이 창 밖으로 나가면 Esc가 듣지 않는다).
              if (document.activeElement === replaceInput) findInput.focus();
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
                bind(el, () => now().search);
              }}
              type="text"
              {...{ 'main-field': 'true' }}
              placeholder={t('editor.find.find')}
              aria-label={t('editor.find.find')}
              spellcheck={false}
              autocomplete="off"
              autocorrect="off"
              autocapitalize="off"
              onInput={(e) => commit({ searchString: e.currentTarget.value })}
            />
            <Toggle on={now().caseSensitive} title={t('editor.find.matchCase')} onClick={() => commit({ matchCase: !state.matchCase })}>
              Aa
            </Toggle>
            <Toggle on={now().wholeWord} title={t('editor.find.wholeWord')} onClick={() => commit({ wholeWord: !state.wholeWord })}>
              <u>ab</u>
            </Toggle>
            <Toggle on={now().regexp} title={t('editor.find.regexp')} onClick={() => commit({ isRegex: !state.isRegex })}>
              .*
            </Toggle>
          </span>
          <span class="n" aria-live="polite">
            {status()}
          </span>
          <span class="sp" />
          <Action name="arrow-up" title={t('editor.find.previous')} off={none()} onClick={() => model.moveToPrevMatch()} />
          <Action name="arrow-down" title={t('editor.find.next')} off={none()} onClick={() => model.moveToNextMatch()} />
          <Action name="x" title={t('editor.find.close')} onClick={() => close()} />
        </div>
        <Show when={replacing() && !now().readOnly}>
          <div class="rw">
            <span class="in ovfield">
              <input
                ref={(el) => {
                  replaceInput = el;
                  bind(el, () => now().replace);
                }}
                type="text"
                placeholder={t('editor.find.replace')}
                aria-label={t('editor.find.replace')}
                spellcheck={false}
                autocomplete="off"
                autocorrect="off"
                autocapitalize="off"
                onInput={(e) => commit({ replaceString: e.currentTarget.value })}
              />
            </span>
            <Action name="replace" title={t('editor.find.replace')} off={none()} onClick={() => model.replace()} />
            <Action name="replace-all" title={t('editor.find.replaceAll')} off={none()} onClick={replaceAll} />
          </div>
        </Show>
      </>
    ),
    dom,
  );

  place.append(dom);

  return {
    dom,
    focus: () => {
      findInput.focus();
      findInput.select();
    },
    dispose() {
      off.forEach((o) => o.dispose());
      model.dispose();
      dispose();
      dom.remove();
    },
  };
}

/** 줄 이동 창. 줄 번호를 넣고 Enter를 누르면 그 줄로 간다. */
function linePanel(editor: Editor, place: HTMLElement, close: () => void): () => void {
  const dom = document.createElement('div');
  dom.className = 'ov fnd line';
  dom.setAttribute('data-probe', 'tab.editor.line');
  const input = document.createElement('input');
  input.type = 'text';
  input.inputMode = 'numeric';
  input.placeholder = t('editor.gotoLine');
  input.setAttribute('aria-label', input.placeholder);
  input.value = String(editor.getPosition()?.lineNumber ?? '');
  const field = document.createElement('span');
  field.className = 'in ovfield';
  field.append(input);
  dom.append(field);
  input.addEventListener('keydown', (e) => {
    if (matches('Enter', e)) {
      const line = parseInt(input.value, 10);
      if (line > 0) revealLine(editor, line);
    } else if (!matches('Escape', e)) return;
    e.preventDefault();
    e.stopPropagation();
    close();
  });
  input.addEventListener('blur', () => dom.isConnected && close());
  place.append(dom);
  input.focus();
  input.select();
  return () => dom.remove();
}

/** 그 줄 앞에 커서를 놓고 화면 가운데로 보인다. */
export function revealLine(editor: Editor, line: number): void {
  const lineNumber = Math.min(Math.max(1, Math.floor(line)), editor.getModel()!.getLineCount());
  editor.setPosition({ lineNumber, column: 1 });
  editor.revealLineInCenter(lineNumber, 1 /* ScrollType.Immediate */);
}
