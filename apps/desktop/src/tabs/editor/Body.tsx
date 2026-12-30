// 편집기 탭 몸체(목업 10 편집기 .ed, #band는 띠). 파일 상태는 FileDoc(doc.ts), 그리기는 CodeMirror(cm.ts)다.
// - 감시(onFsChanges): 이 파일이나 그 위 폴더의 변경이면 다시 확인한다. core 설정 파일은 workspacePath가 null로 오므로 경로로만 거른다.
// - 탭 경로가 바뀌면(파일 패널의 이름 바꾸기 → renameFileTabs) 새 경로로 다시 붙는다.
// - 닫힐 때(onCleanup)와 앱이 끝나기 전(beforeQuit) 걸린 저장을 바로 한다. 끝나기 전에는 입력을 잠근다.
import { createEffect, createSignal, on, onCleanup, onMount, Show, untrack } from 'solid-js';
import { history } from '@codemirror/commands';
import type { LanguageSupport } from '@codemirror/language';
import { MergeView } from '@codemirror/merge';
import { Compartment, EditorState } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import { homeOf } from '../../core/home';
import { deviceOf, pathOf } from '../../core/ref';
import { t } from '../../i18n';
import { toast } from '../../overlays';
import { fsRead, fsWrite, onFsChanges } from '../../panels/files/api';
import { rootsOf } from '../../panels/files/roots';
import { beforeQuit } from '../../shell/quit';
import { basename, findTab } from '../../state/actions';
import type { Tab } from '../../state/model';
import { state } from '../../state/store';
import { Icon } from '../../ui/icons';
import '../../ui/ui.css';
import { editing, external, lineWrap, lineWrapFor, loadLanguage, look, replaceText } from './cm';
import { MdPreview, isMarkdownFile } from './mdPreview';
import { FileDoc } from './doc';
import { displayPath } from './paths';
import { ViewerSwitch } from '../browser/ViewerSwitch';
import { docs, setDocs } from './docs';
import { createZoomControl, MediaView, mediaKind, ZoomStatus } from './media';
import { NotebookBody } from './notebook/Notebook';
import './editor.css';

export interface EditorTabData {
  path: string;
  line?: number;
}

export { docs };


/** 바뀐 경로가 이 파일이거나 그 위 폴더다. */
const affects = (changed: string, path: string) => changed === path || path.startsWith(`${changed}/`);

export type BodyProps = { tab: Tab & { data: EditorTabData }; visible: boolean; focused: boolean };

/** 편집기 탭 몸체: 그림 · 영상 · 소리 · PDF는 웹 엔진 보기(media.tsx), 그 밖은 글 편집기. 이름 바꾸기로 종류가 바뀌면 다시 만든다. */
export function FileTabBody(props: BodyProps) {
  const kind = () => mediaKind(props.tab.data.path);
  const notebook = () => /\.ipynb$/i.test(props.tab.data.path);
  return (
    <Show when={kind()} keyed fallback={<Show when={notebook()} fallback={<EditorBody {...props} />}><NotebookBody {...props} /></Show>}>
      {(k) => <MediaBody {...props} kind={k} />}
    </Show>
  );
}

export function shownPathOf(tabId: string, path: string): string {
  const ws = findTab(state, tabId)?.path ?? null;
  return displayPath(pathOf(path), ws ? rootsOf(ws).map(pathOf) : [], homeOf(deviceOf(path)));
}

function MediaBody(props: BodyProps & { kind: NonNullable<ReturnType<typeof mediaKind>> }) {
  const zoom = createZoomControl();
  return (
    <div class="ed" data-visible={props.visible}>
      <div class="ui-head" data-probe="tab.editor.head">
        <span class="dp" data-probe="tab.editor.path">
          {shownPathOf(props.tab.id, props.tab.data.path)}
        </span>
        <span class="sp" />
        <Show when={props.kind === 'image'}>
          <ZoomStatus zoom={zoom} />
        </Show>
      </div>
      <MediaView path={props.tab.data.path} kind={props.kind} zoom={zoom} focused={props.focused} />
    </div>
  );
}

export function EditorBody(props: BodyProps) {
  const doc = new FileDoc({ read: fsRead, write: fsWrite }, untrack(() => props.tab.data.path), (message) => {
    void toast({ kind: 'error', message: t('editor.saveFailed', [basename(doc.path), message]) });
  });
  setDocs(untrack(() => props.tab.id), doc);

  let host!: HTMLDivElement;
  let mergeHost!: HTMLDivElement;
  let view: EditorView | null = null;
  let merge: MergeView | null = null;
  const language = new Compartment();
  const locked = new Compartment();
  // md 파일은 렌더한 미리보기가 기본이다. 머리 줄 단추로 원문 편집기로 바꾼다.
  const [source, setSource] = createSignal(false);
  const previewOn = () => isMarkdownFile(props.tab.data.path) && !source();
  /** 미리보기가 그리는 글. 미리보기가 켜져 있는 동안 편집기 문서를 따라간다(바깥 변경으로 다시 읽은 것 포함). */
  const [mdText, setMdText] = createSignal('');
  let previewEl: HTMLDivElement | undefined;
  let support: LanguageSupport | null = null;
  const [comparing, setComparing] = createSignal(false);
  /** 본문이 스크롤돼 머리 줄 아래로 글이 깔리면 머리 아래에 선을 긋는다. */
  const [scrolled, setScrolled] = createSignal(false);
  const trackScroll = (el: HTMLElement) => {
    const on = () => setScrolled(el.scrollTop > 0);
    el.addEventListener('scroll', on, { passive: true });
    on();
  };
  createEffect(
    on(previewOn, (shown) => {
      if (shown && view) setMdText(view.state.doc.toString());
      // 보이는 본문이 바뀌면 머리 아래 선도 그 본문의 스크롤을 따른다.
      queueMicrotask(() => setScrolled(((shown ? previewEl : view?.scrollDOM)?.scrollTop ?? 0) > 0));
    }),
  );

  const workspacePath = () => findTab(state, props.tab.id)?.path ?? null;
  const shownPath = () => shownPathOf(props.tab.id, props.tab.data.path);

  const applyLanguage = (path: string) => {
    // 줄바꿈도 파일 종류를 따른다. 언어 불러오기를 기다리지 않고 바로 바꾼다.
    view?.dispatch({ effects: lineWrap.reconfigure(lineWrapFor(path)) });
    void loadLanguage(path).then((loaded) => {
      if (path !== doc.path) return;
      support = loaded;
      view?.dispatch({ effects: language.reconfigure(loaded ?? []) });
    });
  };

  const goToLine = (line: number | undefined) => {
    if (!view || line === undefined) return;
    const n = Math.min(Math.max(1, Math.floor(line)), view.state.doc.lines);
    const at = view.state.doc.line(n).from;
    view.dispatch({ selection: { anchor: at }, effects: EditorView.scrollIntoView(at, { y: 'center' }) });
  };

  const createView = () => {
    view = new EditorView({
      parent: host,
      state: EditorState.create({
        doc: doc.text,
        extensions: [
          look(),
          lineWrap.of(lineWrapFor(doc.path)),
          editing(() => void doc.saveNow()),
          language.of([]),
          locked.of([]),
          EditorView.updateListener.of((u) => {
            if (u.docChanged && untrack(previewOn)) setMdText(u.state.doc.toString());
            if (u.docChanged && !u.transactions.some((tr) => tr.annotation(external))) doc.edited();
          }),
        ],
      }),
    });
    view.dom.querySelector('.cm-lineNumbers')?.setAttribute('data-probe', 'tab.editor.gutter');
    trackScroll(view.scrollDOM);
    if (untrack(previewOn)) setMdText(view.state.doc.toString());
    // 비교 화면이 떠 있으면 문서의 '지금 내용'은 오른쪽(내 것)이다 — 그 수정도 수정 세대와 저장 여부에 잡힌다.
    doc.attach({
      getText: () => (merge ? merge.b.state.doc.toString() : view!.state.doc.toString()),
      setText: (text) => {
        replaceText(view!, text);
        if (merge) replaceText(merge.b, text);
      },
    });
    applyLanguage(doc.path);
    goToLine(untrack(() => props.tab.data.line));
    if (untrack(() => props.focused)) view.focus();
  };

  const destroyView = () => {
    endCompare();
    doc.attach(null);
    view?.destroy();
    view = null;
  };

  // ─── 비교(merge): 왼쪽 디스크(읽기 전용), 오른쪽 내 것(고칠 수 있음). 닫으면 오른쪽 내용을 편집기에 넣는다. ───

  const buildMerge = (mine: string) => {
    merge?.destroy();
    merge = new MergeView({
      parent: mergeHost,
      a: { doc: doc.theirs() ?? '', extensions: [look(), support ?? [], EditorState.readOnly.of(true), EditorView.editable.of(false)] },
      b: {
        doc: mine,
        extensions: [
          look(),
          support ?? [],
          history(),
          locked.of([]),
          // 오른쪽에서 친 글도 문서의 수정이다(종료 확인 뒤 친 글을 놓치지 않게 수정 세대를 올린다).
          EditorView.updateListener.of((u) => {
            if (u.docChanged && !u.transactions.some((tr) => tr.annotation(external))) doc.edited();
          }),
        ],
      },
    });
    trackScroll(merge.dom);
  };

  function endCompare() {
    if (!merge) {
      setComparing(false);
      return;
    }
    const mine = merge.b.state.doc.toString();
    merge.destroy();
    merge = null;
    setComparing(false);
    if (view) {
      replaceText(view, mine, true);
      setScrolled(view.scrollDOM.scrollTop > 0);
    }
  }

  const toggleCompare = () => {
    if (comparing()) {
      endCompare();
      return;
    }
    if (!view) return;
    setComparing(true);
    buildMerge(view.state.doc.toString());
  };

  // ─── 수명 ───

  onMount(() => {
    void doc.open();
  });

  createEffect(
    on(
      () => doc.status().kind,
      (kind) => {
        if (kind === 'ready' && !view) createView();
        else if (kind !== 'ready' && view) destroyView();
      },
    ),
  );

  createEffect(
    on(
      () => props.tab.data.path,
      (path) => {
        void doc.setPath(path);
        applyLanguage(path);
      },
      { defer: true },
    ),
  );

  // 이미 열린 탭을 줄 번호와 함께 다시 열면(openFileTab이 data를 새로 준다) 그 줄로 간다.
  createEffect(on(() => props.tab.data.line, (line) => goToLine(line), { defer: true }));

  createEffect(
    on(
      () => props.focused,
      (focused) => {
        if (focused) (merge?.b ?? view)?.focus();
      },
      { defer: true },
    ),
  );

  // 띠가 풀리면 비교 화면도 닫는다. 띠가 뜬 채 디스크가 또 바뀌면 왼쪽을 새로 그린다.
  createEffect(() => {
    if (!doc.band()) {
      if (untrack(comparing)) endCompare();
      return;
    }
    doc.theirs();
    if (untrack(comparing) && merge) buildMerge(merge.b.state.doc.toString());
  });

  const offFs = onFsChanges((c) => {
    if (c.changes.some((x) => affects(x.path, doc.path))) void doc.externalChange();
  });
  // 종료 확인을 통과한 순간 입력을 잠그고 그때 내용으로 마지막 저장을 한다(기다리는 동안의 입력이 빠지지 않게).
  const offQuit = beforeQuit(() => {
    const lock = { effects: locked.reconfigure([EditorState.readOnly.of(true), EditorView.editable.of(false)]) };
    view?.dispatch(lock);
    merge?.b.dispatch(lock); // 비교 화면의 오른쪽(내 것)도 잠근다 — 기다리는 동안 친 글이 어디에도 안 남는다.
    return doc.quitFlush();
  });

  // 앱 설정의 편집기 글자 크기·줄 높이(CSS 변수)가 바뀌면 줄 높이를 다시 잰다.
  const remeasure = () => {
    view?.requestMeasure();
    merge?.a.requestMeasure();
    merge?.b.requestMeasure();
  };
  window.addEventListener('ergane:typography', remeasure);
  onCleanup(() => window.removeEventListener('ergane:typography', remeasure));

  onCleanup(() => {
    offFs();
    offQuit();
    void doc.flush();
    destroyView();
    doc.dispose();
    setDocs(props.tab.id, undefined);
  });

  const canOpenAnyway = () => {
    const s = doc.status();
    return s.kind === 'tooLarge' && !s.final;
  };
  const statusText = () => {
    const s = doc.status();
    if (s.kind === 'binary') return t('editor.binary');
    if (s.kind === 'tooLarge') return t(s.final ? 'editor.tooLargeToOpen' : 'editor.tooLarge');
    if (s.kind === 'error') return t('editor.openFailed', [s.message]);
    return '';
  };

  return (
    <div class="ed" data-visible={props.visible}>
      <div class="ui-head" classList={{ scrolled: scrolled() }} data-probe="tab.editor.head">
        <span class="dp" data-probe="tab.editor.path">
          {shownPath()}
        </span>
        <span class="sp" />
        <Show when={isMarkdownFile(props.tab.data.path)}>
          <span
            class="ib"
            role="button"
            aria-pressed={source()}
            title={source() ? t('editor.showPreview') : t('editor.showSource')}
            data-probe="tab.editor.mdmode"
            onClick={() => setSource((v) => !v)}
          >
            <Icon name={source() ? 'book' : 'file'} size={15} />
          </span>
        </Show>
        <ViewerSwitch workspacePath={workspacePath()} path={props.tab.data.path} />
      </div>
      <Show when={doc.band()}>
        <div class="eband" role="alert" data-probe="tab.editor.band">
          <Icon name="alert" size={14} />
          <span class="bt">{t('editor.band')}</span>
          <span class="sp" />
          <button type="button" class="bb" aria-pressed={comparing()} onClick={toggleCompare}>
            {t('editor.compare')}
          </button>
          <button
            type="button"
            class="bb"
            onClick={() => {
              endCompare();
              void doc.keepDisk();
            }}
          >
            {t('editor.keepDisk')}
          </button>
          <button
            type="button"
            class="bb"
            onClick={() => {
              endCompare();
              void doc.keepMine();
            }}
          >
            {t('editor.keepMine')}
          </button>
        </div>
      </Show>
      <div class="eb" ref={host} hidden={doc.status().kind !== 'ready' || comparing() || previewOn()} />
      <Show when={previewOn() && doc.status().kind === 'ready' && !comparing()}>
        <MdPreview source={mdText()} path={props.tab.data.path} ref={(el) => (previewEl = el)} onScroll={(top) => setScrolled(top > 0)} />
      </Show>
      <div class="eb merge" ref={mergeHost} hidden={!comparing()} />
      <Show when={statusText()}>
        <div class="emsg">
          {statusText()}
          <Show when={canOpenAnyway()}>
            <button type="button" class="btn2" data-probe="tab.editor.openAnyway" onClick={() => void doc.openAnyway()}>
              {t('editor.openAnyway')}
            </button>
          </Show>
        </div>
      </Show>
    </div>
  );
}
