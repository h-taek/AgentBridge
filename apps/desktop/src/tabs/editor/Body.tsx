// 편집기 탭 몸체(목업 10 편집기 .ed, #band는 띠). 파일 상태는 FileDoc(doc.ts), 그리기는 Monaco(monaco/setup.ts)다.
// - 감시(onFsChanges): 이 파일이나 그 위 폴더의 변경이면 다시 확인한다. core 설정 파일은 workspacePath가 null로 오므로 경로로만 거른다.
// - 탭 경로가 바뀌면(파일 패널의 이름 바꾸기 → renameFileTabs) 새 경로로 다시 붙는다.
// - 닫힐 때(onCleanup)와 앱이 끝나기 전(beforeQuit) 걸린 저장을 바로 한다. 끝나기 전에는 입력을 잠근다.
import { createEffect, createMemo, createSignal, on, onCleanup, onMount, Show, untrack } from 'solid-js';
import { homeOf } from '../../core/home';
import { deviceOf, pathOf } from '../../core/ref';
import { t } from '../../i18n';
import { toast } from '../../overlays';
import { fsReadText, fsWriteText, onFsChanges } from '../../panels/files/api';
import { rootsOf } from '../../panels/files/roots';
import { beforeQuit } from '../../shell/quit';
import { basename, findTab } from '../../state/actions';
import type { Tab } from '../../state/model';
import { setSourceView, state } from '../../state/store';
import { Icon } from '../../ui/icons';
import '../../ui/ui.css';
import { useWindow } from '../../ui/windows';
import { MdPreview, isMarkdownFile } from './mdPreview';
import { FileDoc } from './doc';
import { displayPath } from './paths';
import { ViewerSwitch } from '../browser/ViewerSwitch';
import { docs, setDocs } from './docs';
import { loadMonaco } from './monaco/load';
import { wrapsLines } from './monaco/wrap';
import { formatOf } from './table/scan';
import type { Spot, TableHandle } from './table/Table';
import type { Text } from './text';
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
  const doc = new FileDoc({ read: fsReadText, write: fsWriteText }, untrack(() => props.tab.data.path), (message) => {
    void toast({ kind: 'error', message: t('editor.saveFailed', [basename(doc.path), message]) });
  });
  setDocs(untrack(() => props.tab.id), doc);

  let host!: HTMLDivElement;
  let compareHost!: HTMLDivElement;
  type Setup = Awaited<ReturnType<typeof loadMonaco>>;
  let setup: Setup | null = null;
  let model: ReturnType<Setup['createModel']> | null = null;
  let view: ReturnType<Setup['createEditor']> | null = null;
  let compare: { diff: ReturnType<Setup['createCompare']>; theirs: ReturnType<Setup['createModel']> } | null = null;
  /** 바깥 내용을 넣는 중이다. 사용자 수정이 아니므로 자동 저장을 걸지 않는다. */
  let external = false;
  let disposed = false;
  let locked = false;
  // md 파일은 렌더한 미리보기가 기본이다. 머리 줄 단추로 원문 편집기로 바꾼다. CSV · JSONL 등은 표가 기본이고 마지막에 본 방식을 기억한다.
  const [source, setSource] = createSignal(untrack(() => state.sourceFiles.includes(props.tab.data.path)));
  const previewOn = () => isMarkdownFile(props.tab.data.path) && !source();
  /** 미리보기가 그리는 글. 미리보기가 켜져 있는 동안 편집기 문서를 따라간다(바깥 변경으로 다시 읽은 것 포함). */
  const [mdText, setMdText] = createSignal<Text>([]);
  let previewEl: HTMLDivElement | undefined;
  const [comparing, setComparing] = createSignal(false);
  /** 본문이 스크롤돼 머리 줄 아래로 글이 깔리면 머리 아래에 선을 긋는다. */
  const [scrolled, setScrolled] = createSignal(false);
  const trackScroll = (editor: ReturnType<ReturnType<Setup['createCompare']>['getModifiedEditor']>) => {
    const on = () => setScrolled(editor.getScrollTop() > 0);
    editor.onDidScrollChange(on);
    on();
  };
  const format = createMemo(() => formatOf(props.tab.data.path));
  const tableOn = () => format() !== null && !source();
  /** 표가 보는 문서. 처음 표로 볼 때 만들고, 원문으로 바꿔 보는 동안에도 색인을 이어 간다. */
  const [table, setTable] = createSignal<InstanceType<Setup['Source']> | null>(null);
  const [ready, setReady] = createSignal(false);
  let tableView: TableHandle | null = null;
  /** 원문과 표를 오갈 때 이어서 볼 자리. */
  let spot: Spot = { top: 1, at: null };
  createEffect(() => {
    const [f, old] = [format(), untrack(table)];
    if (!ready()) return;
    if (old && old.format !== f) {
      setTable(null);
      old.dispose();
    }
    if (tableOn() && !untrack(table)) setTable(new setup!.Source(model!, f!));
  });
  const switchTable = () => {
    if (!view) return;
    if (tableOn()) {
      spot = tableView?.spot() ?? spot;
      setSource(true);
      if (spot.at) view.setPosition({ lineNumber: spot.at.line, column: spot.at.column });
      setup!.showTop(view, spot.top);
      view.focus();
    } else {
      const at = view.getPosition();
      spot = { top: view.getVisibleRanges()[0]?.startLineNumber ?? 1, at: at && { line: at.lineNumber, column: at.column } };
      setSource(false);
    }
    setSourceView(props.tab.data.path, source());
  };
  const showMd = (text: Text) => {
    if (untrack(previewOn)) setMdText(text);
  };
  createEffect(
    on(previewOn, (shown) => {
      if (shown && model) setMdText(setup!.textOf(model));
      // 보이는 본문이 바뀌면 머리 아래 선도 그 본문의 스크롤을 따른다.
      queueMicrotask(() => setScrolled(((shown ? previewEl?.scrollTop : view?.getScrollTop()) ?? 0) > 0));
    }),
  );

  const workspacePath = () => findTab(state, props.tab.id)?.path ?? null;
  const shownPath = () => shownPathOf(props.tab.id, props.tab.data.path);

  const applyLanguage = (path: string) => {
    if (!setup || !model) return;
    // 줄바꿈도 파일 종류를 따른다. 언어 불러오기를 기다리지 않고 바로 바꾼다.
    view?.updateOptions({ wordWrap: wrapsLines(path) ? 'on' : 'off' });
    view?.folding.enable(setup.foldsJson(path));
    void setup.applyLanguage(setup.monaco, model, path, () => path === doc.path);
  };

  const goToLine = (line: number | undefined) => {
    if (!view || line === undefined) return;
    setup!.revealLine(view, line);
    tableView?.goToLine(line);
  };
  const focusBody = () => (compare?.diff.getModifiedEditor() ?? (tableOn() ? tableView : view))?.focus();

  let find: ReturnType<Setup['createFind']> | null = null;
  /** 문서(`model`)를 보일 편집기를 만든다. */
  const openView = () => {
    const s = setup!;
    view = s.createEditor(host, { model: model!, wrap: wrapsLines(doc.path), readOnly: locked });
    view.getDomNode()?.querySelector('.view-lines')?.setAttribute('data-probe', 'tab.editor.body');
    view.getDomNode()?.querySelector('.margin')?.setAttribute('data-probe', 'tab.editor.gutter');
    find = s.createFind(view, host);
    s.onKeys(view, { 'Cmd+S': () => void doc.saveNow(), ...find.keys });
    trackScroll(view);
  };
  // 다른 창으로 옮겨졌다. 편집기만 새로 만들고 문서는 그대로 둔다(저장하지 않은 수정과 되돌리기 이력이 문서에 있다).
  createEffect(
    on(
      useWindow(),
      () => {
        if (!view) return;
        const old = view;
        const [seen, folded, query] = [old.saveViewState(), old.folding.folded(), find!.query()];
        old.dispose();
        openView();
        view.folding.enable(setup!.foldsJson(doc.path));
        view.folding.fold(folded);
        view.restoreViewState(seen);
        if (query) find!.resume(query);
        if (compare) {
          const { diff, theirs } = compare;
          const compared = diff.saveViewState();
          diff.dispose();
          openCompare(theirs);
          compare.diff.restoreViewState(compared);
        }
        if (props.focused) focusBody();
      },
      { defer: true },
    ),
  );

  const createView = async () => {
    setup = await loadMonaco();
    // 묶음을 불러오는 동안 탭이 닫혔거나 파일이 글이 아니게 됐다.
    if (disposed || view || doc.status().kind !== 'ready') return;
    const s = setup;
    model = s.createModel(doc.text);
    openView();
    // 비교 화면의 오른쪽(내 것)도 이 문서를 고친다 — 거기서 친 글도 수정 세대와 저장 여부에 잡힌다.
    doc.started(model.getAlternativeVersionId());
    model.onDidChangeContent((e) => {
      if (isMarkdownFile(doc.path)) showMd(s.textOf(model!));
      if (!external) doc.edited({ changes: s.linesChanged(e), state: model!.getAlternativeVersionId() });
    });
    if (isMarkdownFile(doc.path)) showMd(doc.text);
    doc.attach({
      getText: () => s.textOf(model!),
      settle: () => tableView?.settle(),
      setText: (text) => {
        external = true;
        try {
          s.replaceText(model!, text, view!);
        } finally {
          external = false;
          doc.started(model!.getAlternativeVersionId());
        }
      },
    });
    applyLanguage(doc.path);
    setReady(true);
    goToLine(untrack(() => props.tab.data.line));
    if (untrack(() => props.focused)) focusBody();
  };

  const destroyView = () => {
    endCompare();
    doc.attach(null);
    setReady(false);
    const old = table();
    setTable(null);
    old?.dispose();
    view?.dispose();
    model?.dispose();
    view = null;
    model = null;
  };

  // ─── 비교: 왼쪽 디스크(읽기 전용), 오른쪽 내 것(고칠 수 있음). 오른쪽은 편집기와 같은 문서다. ───

  const beginCompare = () => {
    const s = setup!;
    const disk = doc.theirs();
    if (disk === 'noMemory') return endCompare();
    const theirs = s.createModel(disk ?? []);
    void s.applyLanguage(s.monaco, theirs, doc.path);
    if (compare) {
      const old = compare.theirs;
      s.setCompared(compare.diff, { original: theirs, modified: model! });
      compare.theirs = theirs;
      old.dispose();
      return;
    }
    openCompare(theirs);
  };
  const openCompare = (theirs: ReturnType<Setup['createModel']>) => {
    const diff = setup!.createCompare(compareHost, theirs, model!);
    if (locked) setup!.lock(diff.getModifiedEditor());
    compare = { diff, theirs };
    trackScroll(diff.getModifiedEditor());
  };

  function endCompare() {
    setComparing(false);
    if (!compare) return;
    const { diff, theirs } = compare;
    compare = null;
    diff.dispose();
    theirs.dispose();
    setScrolled((view?.getScrollTop() ?? 0) > 0);
  }

  const toggleCompare = () => {
    if (comparing()) endCompare();
    else if (doc.theirs() === 'noMemory') void toast({ kind: 'warn', message: t('editor.noMemory') });
    else if (model) {
      // 비교를 마치면 표가 보던 자리로 돌아온다.
      spot = tableView?.spot() ?? spot;
      setComparing(true);
      beginCompare();
    }
  };

  // ─── 수명 ───

  onMount(() => {
    void doc.open();
    // 파일을 읽는 동안 묶음도 불러온다.
    void loadMonaco().catch(() => undefined);
  });

  createEffect(
    on(
      () => doc.status().kind,
      (kind) => {
        if (kind === 'ready' && !view) void createView().catch((e: unknown) => setBroken(e instanceof Error ? e.message : String(e)));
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
        if (focused) focusBody();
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
    if (untrack(comparing)) beginCompare();
  });

  const offFs = onFsChanges((c) => {
    if (c.changes.some((x) => affects(x.path, doc.path))) void doc.externalChange();
  });
  // 종료 확인을 통과한 순간 입력을 잠그고 그때 내용으로 마지막 저장을 한다(기다리는 동안의 입력이 빠지지 않게).
  const offQuit = beforeQuit(() => {
    locked = true;
    setLockedView(true);
    if (view) setup!.lock(view);
    if (compare) setup!.lock(compare.diff.getModifiedEditor()); // 비교 화면의 오른쪽(내 것)도 잠근다 — 기다리는 동안 친 글이 어디에도 안 남는다.
    return doc.quitFlush();
  });

  onCleanup(() => {
    disposed = true;
    offFs();
    offQuit();
    void doc.flush();
    destroyView();
    doc.dispose();
    setDocs(props.tab.id, undefined);
  });

  const [lockedView, setLockedView] = createSignal(false);
  const [tablePlace, setTablePlace] = createSignal<HTMLElement>();
  /** 지금 보이는 표. */
  const shownTable = () => (tableOn() && doc.status().kind === 'ready' && !comparing() ? table() : null);
  const countText = () => {
    const s = shownTable()!;
    s.version();
    const { columns, bad } = s.columns();
    const text = t('editor.table.count', [s.count.toLocaleString(), columns.length.toLocaleString()]);
    return bad ? `${text} · ${t('editor.table.bad', [bad.toLocaleString()])}` : text;
  };

  /** 편집기를 만들지 못한 까닭. */
  const [broken, setBroken] = createSignal<string | null>(null);
  const statusText = () => {
    const s = doc.status();
    if (s.kind === 'error') return t('editor.openFailed', [s.message]);
    if (s.kind === 'binary' || s.kind === 'tooLarge' || s.kind === 'noMemory') return t(`editor.${s.kind}`);
    return broken() === null ? '' : t('editor.openFailed', [broken()!]);
  };

  return (
    <div class="ed" data-visible={props.visible}>
      <div class="ui-head" classList={{ scrolled: scrolled() }} data-probe="tab.editor.head">
        <span class="dp" data-probe="tab.editor.path">
          {shownPath()}
        </span>
        <span class="sp" />
        <Show when={shownTable()}>
          <span class="ed-count" data-probe="tab.editor.table.count">
            {countText()}
          </span>
        </Show>
        <Show when={format()}>
          <span class="ib" role="button" title={source() ? t('editor.showTable') : t('editor.showRaw')} data-probe="tab.editor.tablemode" onClick={switchTable}>
            <Icon name={source() ? 'table' : 'file'} size={15} />
          </span>
        </Show>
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
      <div class="eb" ref={host} hidden={doc.status().kind !== 'ready' || comparing() || previewOn() || tableOn()} />
      <Show when={previewOn() && doc.status().kind === 'ready' && !comparing()}>
        <MdPreview source={mdText()} path={props.tab.data.path} ref={(el) => (previewEl = el)} onScroll={(top) => setScrolled(top > 0)} />
      </Show>
      <div class="eb" ref={setTablePlace} hidden={!shownTable()}>
        <Show when={shownTable()} keyed>
          {(source) => (
            <Show when={tablePlace()}>
              {(place) => {
                const View = setup!.TableView;
                onCleanup(() => (tableView = null));
                return (
                  <View
                    source={source}
                    place={place()}
                    start={spot}
                    readOnly={lockedView()}
                    onScrolled={setScrolled}
                    onSave={() => void doc.saveNow()}
                    ref={(h) => {
                      tableView = h;
                      if (untrack(() => props.focused)) queueMicrotask(() => h.focus());
                    }}
                  />
                );
              }}
            </Show>
          )}
        </Show>
      </div>
      <div class="eb compare" ref={compareHost} hidden={!comparing()} />
      <Show when={statusText()}>
        <div class="emsg">
          {statusText()}
          <Show when={doc.status().kind === 'tooLarge'}>
            <button type="button" class="btn2" data-probe="tab.editor.openAnyway" onClick={() => void doc.openAnyway()}>
              {t('editor.openAnyway')}
            </button>
          </Show>
        </div>
      </Show>
    </div>
  );
}
