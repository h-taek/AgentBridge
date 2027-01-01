import { formatKeybinding } from '../../../commands/registry';
import { parentRef } from '../../../core/ref';
// 노트북 탭(spec/02 6.3절 노트북 탭). 셀이 위에서부터 늘어서고, 코드 셀은 편집기와 출력, 마크다운 셀은 렌더한 글(두 번 누르면
// 고친다)이다. 저장 · 바깥 변경 · 충돌은 편집기 탭과 같은 FileDoc이 맡는다 — 화면은 노트북을 글로 내주고(getText) 받는다(setText).
// 고치기 전에는 읽은 글을 그대로 내줘 열기만 해도 파일 모양이 바뀌지 않게 한다.
import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, untrack } from 'solid-js';
import { createStore, reconcile, unwrap } from 'solid-js/store';
import { t } from '../../../i18n';
import { toast } from '../../../overlays';
import { fsReadText, fsWriteText, onFsChanges } from '../../../panels/files/api';
import { beforeQuit } from '../../../shell/quit';
import { basename } from '../../../state/actions';
import { Chevron } from '../../../ui/chevron';
import { Icon } from '../../../ui/icons';
import { Measured, Virtual } from '../../../ui/virtual';
import { useWindow } from '../../../ui/windows';
import { shownPathOf, type BodyProps } from '../Body';
import { FileDoc } from '../doc';
import { setDocs } from '../docs';
import { renderPreview } from '../mdPreview';
import { loadMonaco } from '../monaco/load';
import { joined, type Text } from '../text';
import { FrameHost } from './frames';
import { NotebookKernel, tauriKernels, type KernelSpec, type KernelStatus } from './kernel';
import { newCell, NotebookWriter, parseNotebook, withType, type Cell, type CellType, type Json } from './model';
import { Outputs, SanitizedHtml } from './outputs';
import './notebook.css';

const affects = (changed: string, path: string) => changed === path || path.startsWith(`${changed}/`);

/** 노트북의 언어 이름 → 편집기 언어를 고를 가짜 파일 이름. */
function languageFile(rest: Json): string {
  const meta = (rest.metadata ?? {}) as { kernelspec?: { language?: unknown }; language_info?: { name?: unknown; file_extension?: unknown } };
  const ext = meta.language_info?.file_extension;
  if (typeof ext === 'string' && ext.startsWith('.')) return `cell${ext}`;
  const lang = String(meta.language_info?.name ?? meta.kernelspec?.language ?? 'python').toLowerCase();
  return lang === 'python' ? 'cell.py' : lang === 'r' ? 'cell.r' : lang === 'julia' ? 'cell.jl' : `cell.${lang}`;
}

/** 셀이 이보다 많으면 보이는 셀만 그린다. */
const WHOLE = 1000;

type CellModels = Map<string, ReturnType<Awaited<ReturnType<typeof loadMonaco>>['createModel']>>;

export function NotebookBody(props: BodyProps) {
  const doc = new FileDoc({ read: fsReadText, write: fsWriteText }, untrack(() => props.tab.data.path), (message) => {
    void toast({ kind: 'error', message: t('editor.saveFailed', [basename(doc.path), message]) });
  });
  setDocs(untrack(() => props.tab.id), doc);
  const frames = new FrameHost(untrack(() => props.tab.id));

  const [nb, setNb] = createStore<{ cells: Cell[] }>({ cells: [] });
  const [parseError, setParseError] = createSignal<string | null>(null);
  const [selected, setSelected] = createSignal<string | null>(null);
  /** 코드 셀의 언어를 고를 가짜 파일 이름. */
  const [language, setLanguage] = createSignal('');
  let rest: Json = {};
  /** 마지막으로 읽은 글. 고치기 전에는 이 글을 그대로 내준다. */
  let original: Text = [];
  let changed = false;
  const writer = new NotebookWriter();
  /** 셀마다의 편집기 문서. 셀을 화면에서 걷은 뒤에도 되돌리기 기록이 남는다. */
  const models: CellModels = new Map();
  /** 앱이 끝나기 전 잠금. */
  const [locked, setLocked] = createSignal(false);

  const minor = () => (typeof rest.nbformat_minor === 'number' ? rest.nbformat_minor : 0);
  const indexOf = (key: string) => nb.cells.findIndex((c) => c.key === key);

  // ─── 커널 ───
  const folder = () => parentRef(doc.path) ?? doc.path;
  const [specs, setSpecs] = createSignal<KernelSpec[] | null>(null);
  const [status, setStatus] = createSignal<KernelStatus>('off');
  const [running, setRunning] = createStore<Record<string, boolean>>({});
  const kernel = new NotebookKernel(tauriKernels, untrack(folder), {
    code: (key) => nb.cells.find((c) => c.key === key && c.type === 'code')?.source,
    outputs: (key) => nb.cells[indexOf(key)]?.outputs ?? [],
    setOutputs: (key, outputs) => {
      const i = indexOf(key);
      if (i < 0) return;
      setNb('cells', i, 'outputs', outputs);
      touched();
    },
    setCount: (key, count) => {
      const i = indexOf(key);
      if (i < 0) return;
      setNb('cells', i, 'count', count);
      touched();
    },
    setRunning: (key, on) => setRunning(key, on),
    setStatus,
    onError: (message) => void toast({ kind: 'error', message: t('notebook.runFailed', [message]) }),
  });
  const [chosen, setChosen] = createSignal<string | null>(null);
  const choose = (name: string) => {
    const s = specs()?.find((x) => x.name === name);
    if (!s) return;
    kernel.choose(s);
    setChosen(s.name);
  };
  /** 커널 목록을 읽고 노트북 메타데이터의 kernelspec 이름과 맞는 것(없으면 첫째)을 고른다. */
  const loadSpecs = () =>
    tauriKernels.specs(folder()).then(
      (list) => {
        setSpecs(list);
        const want = ((rest.metadata as Json | undefined)?.kernelspec as Json | undefined)?.name;
        const pick = list.find((s) => !s.name.startsWith('python:') && s.specName === want) ?? list[0];
        if (pick && !kernel.chosen()) choose(pick.name);
      },
      () => setSpecs([]),
    );
  const runCells = (keys: string[]) => {
    if (!kernel.chosen()) return void toast({ kind: 'warn', message: t('notebook.noKernel') });
    void kernel.run(keys);
  };
  /** 도구 줄의 셀 더하기: 고른 셀 아래(없으면 맨 끝). */
  const insertAt = () => {
    const i = selected() ? indexOf(selected()!) : -1;
    return i < 0 ? nb.cells.length : i + 1;
  };
  /** 출력 모두 지우기: 코드 셀의 출력과 실행 번호를 비운다(Jupyter 'Clear All Outputs'). */
  const clearAll = () =>
    update((cells) => cells.map((c) => (c.type === 'code' && (c.outputs.length || c.count !== null) ? { ...c, outputs: [], count: null } : c)));
  /** 코드 셀 오른쪽 아래에 보일 언어 이름. */
  const languageName = () => {
    void language();
    const meta = (rest.metadata ?? {}) as { kernelspec?: { language?: unknown }; language_info?: { name?: unknown } };
    const name = String(meta.language_info?.name ?? meta.kernelspec?.language ?? 'python');
    return name.charAt(0).toUpperCase() + name.slice(1);
  };
  const runAll = () => runCells(nb.cells.filter((c) => c.type === 'code').map((c) => c.key));
  /** Shift+Enter: 셀을 실행하고 다음 셀을 고른다(VS Code). */
  const runAndNext = (key: string) => {
    const i = indexOf(key);
    if (nb.cells[i]?.type === 'code') runCells([key]);
    const next = nb.cells[i + 1];
    if (next) setSelected(next.key);
  };

  /** 없어진 셀의 편집기 문서를 버린다. */
  const dropModels = () => {
    const live = new Set(unwrap(nb.cells).map((c) => c.key));
    for (const [key, model] of models) {
      if (live.has(key)) continue;
      model.dispose();
      models.delete(key);
    }
  };

  const load = (text: Text) => {
    try {
      const parsed = parseNotebook(text);
      writer.forget();
      rest = parsed.rest;
      setNb('cells', reconcile(parsed.cells, { key: 'key' }));
      dropModels();
      setParseError(null);
      setLanguage(languageFile(rest));
    } catch (e) {
      setParseError(e instanceof Error ? e.message : String(e));
    }
    original = text;
    changed = false;
  };

  /** 셀 목록을 바꾼 뒤 부른다(자동 저장을 건다). */
  const touched = () => {
    changed = true;
    original = [];
    doc.edited();
  };
  const update = (fn: (cells: Cell[]) => Cell[]) => {
    if (locked()) return;
    setNb('cells', fn(unwrap(nb.cells).slice()));
    touched();
  };

  const addCell = (at: number, type: CellType) => {
    const cell = newCell(type, minor());
    update((cells) => (cells.splice(at, 0, cell), cells));
    setSelected(cell.key);
  };
  const removeCell = (key: string) => {
    update((cells) => cells.filter((c) => c.key !== key));
    dropModels();
  };
  const moveCell = (key: string, by: number) =>
    update((cells) => {
      const i = cells.findIndex((c) => c.key === key);
      const j = i + by;
      if (i < 0 || j < 0 || j >= cells.length) return cells;
      [cells[i], cells[j]] = [cells[j], cells[i]];
      return cells;
    });
  const setType = (key: string, type: CellType) => update((cells) => cells.map((c) => (c.key === key ? withType(c, type) : c)));
  const setSource = (key: string, source: string) => {
    if (locked()) return;
    const i = nb.cells.findIndex((c) => c.key === key);
    if (i < 0 || nb.cells[i].source === source) return;
    setNb('cells', i, 'source', source);
    touched();
  };

  onMount(() => void doc.open());

  createEffect(
    on(
      () => doc.status().kind,
      (kind) => {
        if (kind !== 'ready') return doc.attach(null);
        load(doc.text);
        if (!specs()) void loadSpecs();
        doc.attach({
          getText: () => (changed ? writer.write({ cells: unwrap(nb.cells), rest }) : original),
          setText: (text) => load(text),
        });
      },
    ),
  );
  createEffect(on(() => props.tab.data.path, (path) => void doc.setPath(path), { defer: true }));

  const offFs = onFsChanges((c) => {
    if (c.changes.some((x) => affects(x.path, doc.path))) void doc.externalChange();
  });
  const offQuit = beforeQuit(() => {
    setLocked(true);
    return doc.quitFlush();
  });
  onCleanup(() => {
    offFs();
    offQuit();
    void doc.flush();
    doc.attach(null);
    doc.dispose();
    frames.dispose();
    kernel.dispose();
    models.forEach((m) => m.dispose());
    setDocs(props.tab.id, undefined);
  });

  const statusText = () => {
    const s = doc.status();
    if (s.kind === 'error') return t('editor.openFailed', [s.message]);
    if (s.kind === 'binary' || s.kind === 'tooLarge' || s.kind === 'noMemory') return t(`editor.${s.kind}`);
    const p = parseError();
    return s.kind === 'ready' && p ? t('notebook.parseFailed', [p]) : '';
  };

  const [scroller, setScroller] = createSignal<HTMLDivElement>();
  /** 그려 본 셀의 높이. */
  const heights = new Map<string, number>();
  const layout = createMemo(() => {
    const { length } = nb.cells;
    return untrack(() => new Measured(length, (i) => heights.get(nb.cells[i].key) ?? 60 + 18 * Math.min(1000, nb.cells[i].source.length / 40) + (nb.cells[i].outputs.length ? 80 : 0)));
  });

  // 셀 사이 틈(높이가 모두 같다)에 겹쳐 띄우는 '셀 더하기'(VS Code). 마우스를 올린 틈에만 보인다.
  const AddBar = (p: { at: number }) => (
    <div class="nb-add">
      <button type="button" class="nb-addb" data-probe="notebook.addCode" onClick={() => addCell(p.at, 'code')}>
        <Icon name="plus" size={12} /> {t('notebook.code')}
      </button>
      <button type="button" class="nb-addb" data-probe="notebook.addMarkdown" onClick={() => addCell(p.at, 'markdown')}>
        <Icon name="plus" size={12} /> {t('notebook.markdown')}
      </button>
    </div>
  );

  return (
    <div class="ed nb" data-visible={props.visible}>
      <div class="ui-head" data-probe="tab.editor.head">
        <span class="dp" data-probe="tab.editor.path">
          {shownPathOf(props.tab.id, props.tab.data.path)}
        </span>
      </div>
      <Show when={!parseError() && doc.status().kind === 'ready'}>
        <div class="nb-bar-top" data-probe="notebook.toolbar">
          <button type="button" class="nb-tb" data-probe="notebook.addCode" onClick={() => addCell(insertAt(), 'code')}>
            <Icon name="plus" size={13} /> {t('notebook.code')}
          </button>
          <button type="button" class="nb-tb" data-probe="notebook.addMarkdown" onClick={() => addCell(insertAt(), 'markdown')}>
            <Icon name="plus" size={13} /> {t('notebook.markdown')}
          </button>
          <span class="nb-sep" />
          <button type="button" class="nb-tb" data-probe="notebook.runAll" onClick={runAll}>
            <Play size={13} /> {t('notebook.runAll')}
          </button>
          <button type="button" class="nb-tb" data-probe="notebook.clearAll" onClick={clearAll}>
            <Icon name="x" size={13} /> {t('notebook.clearAll')}
          </button>
          <span class="sp" />
          <Show
            when={specs()?.length}
            fallback={
              <span class="nb-kernel-none" data-probe="notebook.noKernel" title={t('notebook.installHint')}>
                {specs() ? t('notebook.noKernel') : t('notebook.findingKernels')}
              </span>
            }
          >
            <span class="nb-status" data-probe="notebook.status" data-status={status()}>
              {t(`notebook.status.${status()}`)}
            </span>
            <button type="button" class="ib" title={t('notebook.interrupt')} data-probe="notebook.interrupt" onClick={() => void kernel.interrupt()}>
              <Stop size={14} />
            </button>
            <button type="button" class="ib" title={t('notebook.restart')} data-probe="notebook.restart" onClick={() => void kernel.restart()}>
              <Icon name="reload" size={14} />
            </button>
            <select
              class="nb-kernel"
              data-probe="notebook.kernel"
              value={chosen() ?? ''}
              onChange={(e) => choose(e.currentTarget.value)}
            >
              <For each={specs()}>{(s) => <option value={s.name}>{s.display}</option>}</For>
            </select>
          </Show>
        </div>
      </Show>
      <Show when={specs()?.length === 0}>
        <div class="nb-hint" data-probe="notebook.installHint">
          {t('notebook.installHint')}
        </div>
      </Show>
      <Show when={doc.band()}>
        <div class="eband" role="alert" data-probe="tab.editor.band">
          <Icon name="alert" size={14} />
          <span class="bt">{t('editor.band')}</span>
          <span class="sp" />
          <button type="button" class="bb" onClick={() => void doc.keepDisk()}>
            {t('editor.keepDisk')}
          </button>
          <button type="button" class="bb" onClick={() => void doc.keepMine()}>
            {t('editor.keepMine')}
          </button>
        </div>
      </Show>
      <Show
        when={!statusText()}
        fallback={
          <div class="emsg">
            {statusText()}
            <Show when={doc.status().kind === 'tooLarge'}>
              <button type="button" class="btn2" onClick={() => void doc.openAnyway()}>
                {t('editor.openAnyway')}
              </button>
            </Show>
          </div>
        }
      >
        <div class="nb-cells" data-probe="notebook.cells" ref={setScroller}>
          <AddBar at={0} />
          <Show when={scroller()}>
            {(el) => (
              <Virtual
                scroller={el()}
                layout={layout()}
                whole={nb.cells.length <= WHOLE}
                measure={(i, height) => {
                  layout().set(i, height);
                  heights.set(nb.cells[i].key, height);
                }}
              >
                {(i) => (
                  // 자리가 아니라 셀에 묶는다. 셀을 옮기거나 지웠을 때 다른 셀의 편집기 문서가 붙지 않게.
                  <Show when={nb.cells[i]} keyed>
                    {(cell) => (
                      <>
                        <CellView
                          cell={cell}
                          index={i}
                          count={nb.cells.length}
                          selected={selected() === cell.key}
                          running={!!running[cell.key]}
                          onRun={() => runCells([cell.key])}
                          onRunNext={() => runAndNext(cell.key)}
                          language={language()}
                          languageName={languageName()}
                          locked={locked()}
                          frames={frames}
                          models={models}
                          onSelect={() => setSelected(cell.key)}
                          onSource={(s) => setSource(cell.key, s)}
                          onMove={(by) => moveCell(cell.key, by)}
                          onType={(type) => setType(cell.key, type)}
                          onRemove={() => removeCell(cell.key)}
                          onSave={() => void doc.saveNow()}
                        />
                        <AddBar at={i + 1} />
                      </>
                    )}
                  </Show>
                )}
              </Virtual>
            )}
          </Show>
        </div>
      </Show>
    </div>
  );
}

/** 실행 단추(VS Code 노트북의 재생 모양). `double`은 모두 실행. */
function Play(props: { size: number; double?: boolean }) {
  return (
    <svg width={props.size} height={props.size} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
      <Show when={props.double} fallback={<path d="M4 2.5v11l9-5.5z" />}>
        <path d="M2 2.5v11l6-5.5zM8 2.5v11l6-5.5z" />
      </Show>
    </svg>
  );
}

function Stop(props: { size: number }) {
  return (
    <svg width={props.size} height={props.size} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
      <rect x="3.5" y="3.5" width="9" height="9" rx="1" />
    </svg>
  );
}

interface CellProps {
  cell: Cell;
  languageName: string;
  running: boolean;
  onRun: () => void;
  onRunNext: () => void;
  index: number;
  count: number;
  selected: boolean;
  language: string;
  locked: boolean;
  frames: FrameHost;
  models: CellModels;
  onSelect: () => void;
  onSource: (source: string) => void;
  onMove: (by: number) => void;
  onType: (type: CellType) => void;
  onRemove: () => void;
  onSave: () => void;
}

function CellView(props: CellProps) {
  // 마크다운 셀은 렌더한 글이 기본이고, 두 번 누르면(또는 연필 단추) 고친다. 비어 있으면 처음부터 고친다.
  const [editingMd, setEditingMd] = createSignal(untrack(() => props.cell.type === 'markdown' && props.cell.source === ''));
  const showEditor = () => props.cell.type !== 'markdown' || editingMd();
  const isCode = () => props.cell.type === 'code';
  return (
    <div
      class="nb-cell"
      classList={{ sel: props.selected }}
      data-type={props.cell.type}
      data-probe="notebook.cell"
      onPointerDown={() => props.onSelect()}
    >
      <div class="nb-row">
        <div class="nb-edge" data-probe="notebook.edge" />
        <div class="nb-gut">
          <Show when={isCode()}>
            <button type="button" class="ib nb-run" title={t('notebook.run', [formatKeybinding('Shift+Enter')])} data-probe="notebook.run" onClick={() => props.onRun()}>
              <Play size={14} />
            </button>
            <span class="nb-count" data-probe="notebook.count">
              [{props.running ? '*' : (props.cell.count ?? ' ')}]
            </span>
          </Show>
        </div>
        <div class="nb-box" classList={{ editing: showEditor() }}>
          <Show
            when={showEditor()}
            fallback={
              <SanitizedHtml
                class="md-preview nb-md"
                probe="notebook.markdown"
                html={renderPreview(props.cell.source) || `<p class="nb-empty">${t('notebook.emptyMarkdown')}</p>`}
                onDblClick={() => setEditingMd(true)}
              />
            }
          >
            <CellEditor
              id={props.cell.key}
              models={props.models}
              source={props.cell.source}
              language={isCode() ? props.language : ''}
              locked={props.locked}
              autofocus={props.cell.type === 'markdown'}
              onSource={(s) => props.onSource(s)}
              onSave={() => props.onSave()}
              onRunNext={() => {
                if (props.cell.type === 'markdown') setEditingMd(false);
                props.onRunNext();
              }}
              onDone={() => props.cell.type === 'markdown' && setEditingMd(false)}
            />
            <span class="nb-lang">{isCode() ? props.languageName : props.cell.type === 'markdown' ? 'Markdown' : 'Raw'}</span>
          </Show>
        </div>
      </div>
      <Show when={isCode() && props.cell.outputs.length > 0}>
        <div class="nb-row nb-out-row">
          <div class="nb-edge" data-probe="notebook.edge" />
          <div class="nb-gut" />
          <div class="nb-outs">
            <Outputs outputs={props.cell.outputs} frames={props.frames} />
          </div>
        </div>
      </Show>
      <div class="nb-tools">
        <Show when={isCode()}>
          <button type="button" class="ib" title={t('notebook.run', [formatKeybinding('Shift+Enter')])} onClick={() => props.onRun()}>
            <Play size={13} />
          </button>
        </Show>
        <Show when={props.cell.type === 'markdown' && !editingMd()}>
          <button type="button" class="ib" title={t('notebook.edit')} data-probe="notebook.edit" onClick={() => setEditingMd(true)}>
            <Icon name="file" size={13} />
          </button>
        </Show>
        <select
          class="nb-type"
          value={props.cell.type}
          data-probe="notebook.type"
          onChange={(e) => props.onType(e.currentTarget.value as CellType)}
        >
          <option value="code">{t('notebook.code')}</option>
          <option value="markdown">{t('notebook.markdown')}</option>
          <option value="raw">{t('notebook.raw')}</option>
        </select>
        <button type="button" class="ib" title={t('notebook.moveUp')} disabled={props.index === 0} onClick={() => props.onMove(-1)}>
          <Chevron dir="up" kind="dropdown" />
        </button>
        <button type="button" class="ib" title={t('notebook.moveDown')} disabled={props.index === props.count - 1} onClick={() => props.onMove(1)}>
          <Chevron dir="down" kind="dropdown" />
        </button>
        <button type="button" class="ib" title={t('notebook.delete')} data-probe="notebook.delete" onClick={() => props.onRemove()}>
          <Icon name="trash" size={13} />
        </button>
      </div>
    </div>
  );
}

/** 화면에서 이만큼 떨어진 셀은 편집기를 두지 않는다(편집기 하나가 메모리를 수 MB 쓴다). */
const NEAR = '1500px 0px';

function CellEditor(props: {
  /** 셀의 열쇠. `models`에서 이 셀의 문서를 찾는다. */
  id: string;
  models: CellModels;
  source: string;
  /** 언어를 고를 파일 이름. 비면 색을 넣지 않는다. */
  language: string;
  locked: boolean;
  autofocus: boolean;
  onSource: (s: string) => void;
  onSave: () => void;
  onRunNext: () => void;
  onDone: () => void;
}) {
  let host!: HTMLDivElement;
  let edit!: HTMLDivElement;
  type Setup = Awaited<ReturnType<typeof loadMonaco>>;
  let setup: Setup | null = null;
  let model: ReturnType<Setup['createModel']> | null = null;
  let listening: { dispose(): void } | undefined;
  const [editor, setEditor] = createSignal<ReturnType<Setup['createCell']> | null>(null);
  let near = untrack(() => props.autofocus);
  let disposed = false;
  /** 바깥에서 바뀐 글을 넣는 중이다. */
  let external = false;

  const text = () => joined(setup!.textOf(model!));
  const show = async (seen: ReturnType<ReturnType<Setup['createCell']>['saveViewState']> = null) => {
    setup = await loadMonaco();
    if (disposed || !near || editor()) return;
    const s = setup;
    if (!model) {
      const { id, models, source } = untrack(() => ({ id: props.id, models: props.models, source: props.source }));
      model = models.get(id) ?? s.createModel([source]);
      models.set(id, model);
      if (text() !== source) s.replaceText(model, [source]);
      listening = model.onDidChangeContent(() => {
        // eslint-disable-next-line solid/reactivity -- 편집기 알림이 올 때마다 그때의 콜백을 부른다
        if (!external) props.onSource(text());
      });
    }
    const view = s.createCell(edit, model);
    view.restoreViewState(seen);
    if (untrack(() => props.locked)) s.lock(view);
    const find = s.createFind(view, host);
    s.onKeys(view, {
      ...find.keys,
      'Mod+S': () => props.onSave(),
      'Shift+Enter': () => props.onRunNext(),
      Escape: () => find.close() || props.onDone(),
    });
    view.onDidBlurEditorText(() => {
      // 찾기 창으로 옮긴 초점은 셀을 떠난 것이 아니다.
      setTimeout(() => !host.contains(host.ownerDocument.activeElement) && props.onDone());
    });
    if (untrack(() => props.autofocus)) view.focus();
    setEditor(view);
  };
  const hide = () => {
    const view = editor();
    if (!view || view.hasTextFocus()) return;
    setEditor(null);
    view.dispose();
  };
  const win = useWindow();
  createEffect(() => {
    const watch = new (win().IntersectionObserver)(
      (entries) => {
        near = entries[entries.length - 1].isIntersecting;
        if (near) void show();
        else hide();
      },
      { root: host.closest('.nb-cells'), rootMargin: NEAR },
    );
    watch.observe(host);
    if (near) untrack(() => void show());
    onCleanup(() => watch.disconnect());
  });
  // 다른 창으로 옮겨졌다. 편집기만 새로 만들고 문서는 그대로 둔다.
  createEffect(
    on(
      win,
      () => {
        const view = editor();
        if (!view) return;
        const seen = view.saveViewState();
        setEditor(null);
        view.dispose();
        void show(seen);
      },
      { defer: true },
    ),
  );
  // 바깥에서 바뀐 글(디스크 변경, 내 것 버리기)을 편집기에 넣는다.
  createEffect(() => {
    const s = props.source;
    if (!model || text() === s) return;
    external = true;
    setup!.replaceText(model, [s], untrack(editor) ?? undefined);
    external = false;
  });
  createEffect(() => {
    const path = props.language;
    // eslint-disable-next-line solid/reactivity -- 문법을 다 불러온 때의 이름과 견준다
    if (editor()) void setup!.applyLanguage(setup!.monaco, model!, path, () => path === props.language);
  });
  createEffect(() => {
    const view = editor();
    if (view && props.locked) setup!.lock(view);
  });
  onCleanup(() => {
    disposed = true;
    untrack(editor)?.dispose();
    listening?.dispose();
  });
  return (
    <div class="nb-editor" ref={host} data-probe="notebook.editor">
      <div ref={edit} />
      <Show when={!editor()}>
        <pre class="nb-plain">{props.source || ' '}</pre>
      </Show>
    </div>
  );
}
