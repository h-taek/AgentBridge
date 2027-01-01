import { hostOs } from '@ergane/ui/platform';
// 코드 그래프 화면(spec/02 6.13절, 목업 14). 초점 워크스페이스의 색인을 core에서 받아 캔버스(scene.ts)에 그린다. 배치는 워커가
// 계산한다. 화면이 떠 있는 동안 core가 파일을 감시하고, graph.changed가 오면 다시 받는다.
import { Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from 'solid-js';
import type { GraphOverviewResult } from '@ergane/ui/protocol';
import { onAppSettings, readAppSettings } from '../../app_store/api';
import { on as onEvent, onReady, request } from '../../core/client';
import { deviceOf } from '../../core/ref';
import { t } from '../../i18n';
import { toast } from '../../overlays';
import { treeFor } from '../../panels/files/controller';
import { takeFileClicks } from '../../panels/files/pick';
import { isNoFolder, workspaceName } from '../../shell/scratchpad';
import { closeScreen, errorText, openFileTab, setRightPanel, state } from '../../state/store';
import { Icon } from '../../ui/icons';
import { folderOf } from './style';
import { GraphScene, type Target } from './scene';
import { wheelZoom } from './wheel';
import type { LayoutInput } from './layout';
import type { LayoutOutput, LayoutRequest } from './worker';
import './graph.css';

/** 보던 것. 색인이 바뀌어 다시 그려도 이대로 둔다. */
interface Seen {
  positions: Map<string, [number, number]>;
  selected: { path: string; fn: number | null } | null;
  view: ReturnType<GraphScene['view']>;
}

const SEARCH_WAIT_MS = 150;

export function GraphScreen() {
  const workspace = createMemo(() => state.workspaces.find((w) => w.path === state.focusPath && !isNoFolder(w.path)) ?? null);
  const workspaceId = createMemo(() => workspace()?.workspaceId ?? null);

  const [progress, setProgress] = createSignal<Pick<GraphOverviewResult, 'state' | 'done' | 'total'> | null>(null);
  const [selected, setSelected] = createSignal<{ path: string; fn: string | null } | null>(null);
  const [searching, setSearching] = createSignal(false);
  const [text, setText] = createSignal('');
  const [found, setFound] = createSignal<number | null>(null);

  let box!: HTMLDivElement;
  let canvas!: HTMLCanvasElement;
  let scene!: GraphScene;
  let worker: Worker | null = null;
  /** 첫 배치가 끝났다. 그 전에 색인이 바뀌면 덜 퍼진 자리를 남기지 않고 처음부터 놓는다. */
  let settled = false;
  let shown: GraphOverviewResult | null = null;
  /** 요청마다 하나씩 는다. 늦게 온 답이 새 답을 덮지 않게 한다. */
  let loads = 0;
  let picks = 0;
  let searches = 0;

  const fail = (e: unknown) => void toast({ kind: 'error', message: t('graph.error', [errorText(e)]) });

  // ─── 색인 받기 ───

  async function load(): Promise<void> {
    const id = workspaceId();
    const seq = ++loads;
    if (!id) return void setProgress(null);
    let r: GraphOverviewResult;
    try {
      r = await request('graph.overview', { workspaceId: id });
    } catch (e) {
      if (seq === loads) fail(e);
      return;
    }
    if (seq !== loads) return;
    if (r.state === 'off') return closeScreen();
    setProgress({ state: r.state, done: r.done, total: r.total });
    if (r.state === 'ready') await show(r);
  }

  /** 받은 색인을 그린다. 이미 자리가 있는 파일은 그 자리에 둔다. */
  async function show(r: GraphOverviewResult): Promise<void> {
    const same = shown && JSON.stringify([shown.files, shown.links]) === JSON.stringify([r.files, r.links]);
    if (!same) {
      // 화면을 열 때는 늘 처음부터 그린다.
      const before = shown === null ? null : remember();
      shown = r;
      // 순번이 바뀌므로 끌던 것은 놓는다.
      drag = null;
      scene.setData(r);
      arrange(r, settled ? before?.positions : undefined);
      if (before) {
        // 보던 파일을 다시 펼친 뒤 보던 자리로 돌아간다. 파일이 사라졌으면 선택만 푼다.
        const index = before.selected ? scene.fileIndex(before.selected.path) : undefined;
        setSelected(null);
        if (index !== undefined) await openFile(index, before.selected!.fn);
        if (index !== undefined || !before.selected) scene.restore(before.view);
        else scene.showWhole();
      }
      void search();
      return;
    }
    // 선은 그대로여도 고른 파일 안의 함수가 바뀌었을 수 있다.
    const cur = scene.focused();
    const index = cur ? scene.fileIndex(cur.path) : undefined;
    if (index !== undefined) await openFile(index, cur!.fn);
  }

  function arrange(r: GraphOverviewResult, kept?: Seen['positions']): void {
    worker?.terminate();
    settled = kept !== undefined;
    const folders = new Map<string, number>();
    const input: LayoutInput = {
      folders: Int32Array.from(r.files, (f) => {
        const dir = folderOf(f.path);
        if (!folders.has(dir)) folders.set(dir, folders.size);
        return folders.get(dir)!;
      }),
      links: Int32Array.from(r.links.flat()),
      kept: kept?.size ? Float32Array.from(r.files.flatMap((f) => kept.get(f.path) ?? [NaN, NaN])) : undefined,
    };
    // 새 파일의 자리는 워커가 곧 정한다. 있던 파일은 바로 보인다.
    if (input.kept) scene.setPositions(input.kept.map((v) => (Number.isNaN(v) ? 0 : v)), true);
    worker = new Worker(new URL('./worker.ts', import.meta.url), { type: 'module' });
    worker.onmessage = (e: MessageEvent<LayoutOutput>) => {
      settled ||= e.data.done;
      scene.setPositions(e.data.at);
    };
    worker.onerror = (e) => fail(new Error(e.message));
    tell({ start: input });
  }
  const tell = (m: LayoutRequest) => worker?.postMessage(m);

  const remember = (): Seen => ({ positions: scene.positions(), selected: scene.focused(), view: scene.view() });

  // ─── 고르기 ───

  async function openFile(index: number, fn: number | null = null): Promise<void> {
    const id = workspaceId();
    const seq = ++picks;
    if (!id) return;
    const path = scene.filePath(index);
    try {
      const file = await request('graph.file', { workspaceId: id, path });
      if (seq !== picks || scene.fileIndex(path) !== index) return;
      scene.openFile(index, file);
      chooseFunction(fn);
    } catch (e) {
      if (seq === picks) fail(e);
    }
  }

  function chooseFunction(fn: number | null): void {
    const name = fn === null ? undefined : scene.functionAt(fn);
    scene.selectFunction(name ? fn : null);
    const cur = scene.focused();
    setSelected(cur && { path: cur.path, fn: name?.name ?? null });
  }

  function showWhole(): void {
    picks++;
    scene.showWhole();
    setSelected(null);
  }

  /** 선택만 풀고 보던 자리는 그대로 둔다. */
  function release(): void {
    picks++;
    scene.release();
    setSelected(null);
  }

  const absolute = (path: string) => `${workspace()!.path}/${path}`;

  function click(p: Target | null): void {
    if (p?.kind === 'file') {
      void openFile(p.index);
      void treeFor(workspace()!.path).reveal(absolute(scene.filePath(p.index)));
    } else if (p) chooseFunction(scene.focused()?.fn === p.index ? null : p.index);
    else release();
  }

  // 더블클릭의 첫 클릭에 그래프가 움직이므로, 무엇을 눌렀는지는 첫 클릭 때 정한다.
  let pressed: { path: string; line?: number } | null = null;
  function placeOf(p: Target | null): typeof pressed {
    if (p?.kind === 'file') return { path: scene.filePath(p.index) };
    const cur = scene.focused();
    return p && cur ? { path: cur.path, line: scene.functionAt(p.index)?.line } : null;
  }

  // ─── 검색 ───

  let timer: ReturnType<typeof setTimeout> | undefined;
  async function search(): Promise<void> {
    const id = workspaceId();
    const seq = ++searches;
    const word = searching() ? text().trim() : '';
    if (!id || !word) {
      scene.setMatches(null);
      return void setFound(null);
    }
    try {
      const hits = await request('graph.search', { workspaceId: id, text: word });
      if (seq !== searches) return;
      const files = new Set(hits.map((h) => h.path));
      scene.setMatches({ files, functions: hits.flatMap((h) => (h.line === undefined ? [] : [`${h.path}:${h.line}`])) });
      setFound(files.size);
    } catch (e) {
      if (seq === searches) fail(e);
    }
  }
  function toggleSearch(on: boolean): void {
    setSearching(on);
    if (!on) setText('');
    void search();
  }

  // ─── 화면 ───

  onMount(() => {
    scene = new GraphScene(canvas);
    void readAppSettings()
      .then((s) => scene.setStyle(s.appearance.graphStyle))
      .catch(() => undefined);
    const size = new ResizeObserver(() => scene.resize(box.clientWidth, box.clientHeight));
    size.observe(box);
    scene.resize(box.clientWidth, box.clientHeight);
    for (const type of ['gesturestart', 'gesturechange', 'gestureend']) canvas.addEventListener(type, onPinch);

    // 초점 워크스페이스가 바뀌면 보던 것을 적어 두고 새 워크스페이스를 연다.
    createEffect(
      on(workspaceId, (id) => {
        if (!id) return;
        const tell = (method: 'graph.open' | 'graph.close') => request(method, { workspaceId: id }).catch(() => undefined);
        const device = deviceOf(id);
        void tell('graph.open');
        void load();
        const offs = [
          onEvent('graph.changed', (p) => {
            if (p.workspaceId !== id) return;
            if (p.state === 'indexing' && !shown) setProgress({ state: p.state, done: p.done, total: p.total });
            else if (p.state !== 'indexing') void load();
          }),
          onReady((r) => {
            if (r.device !== device) return;
            void tell('graph.open');
            void load();
          }),
        ];
        onCleanup(() => {
          offs.forEach((off) => off());
          void tell('graph.close');
          worker?.terminate();
          worker = null;
          shown = null;
          loads++;
          picks++;
          searches++;
          scene.setData({ files: [], links: [] });
          scene.setPositions(new Float32Array(0));
          setSelected(null);
          setProgress(null);
        });
      }),
    );

    const offs = [
      onAppSettings((s) => scene.setStyle(s.appearance.graphStyle)),
      takeFileClicks((path) => {
        const root = workspace()?.path;
        const index = root && path.startsWith(`${root}/`) ? scene.fileIndex(path.slice(root.length + 1)) : undefined;
        if (index === undefined) return false;
        void openFile(index);
        return true;
      }),
    ];
    onCleanup(() => {
      offs.forEach((off) => off());
      size.disconnect();
      clearTimeout(timer);
      scene.dispose();
    });
  });

  const spot = (e: MouseEvent): [number, number] => {
    const r = canvas.getBoundingClientRect();
    // 앱의 화면 배율(zoom)을 뺀 좌표로 바꾼다.
    const k = r.width / canvas.clientWidth || 1;
    return [(e.clientX - r.left) / k, (e.clientY - r.top) / k];
  };
  /** `node`는 끌고 있는 점이다. 없으면 화면을 옮긴다. */
  let drag: { x: number; y: number; moved: boolean; node: number | null } | null = null;
  const onDown = (e: PointerEvent) => {
    if (e.button !== 0) return;
    const [x, y] = spot(e);
    // 펼친 화면은 자리에 뜻이 있어 점을 끌지 않는다.
    const p = scene.focused() ? null : scene.pick(x, y);
    drag = { x, y, moved: false, node: p?.kind === 'file' ? p.index : null };
    canvas.setPointerCapture(e.pointerId);
  };
  const onMove = (e: PointerEvent) => {
    const [x, y] = spot(e);
    if (!drag) {
      const p = scene.pick(x, y);
      scene.setHover(p);
      canvas.style.cursor = p ? 'pointer' : '';
      return;
    }
    if (!drag.moved && Math.hypot(x - drag.x, y - drag.y) < 4) return;
    drag.moved = true;
    canvas.style.cursor = 'grabbing';
    if (drag.node !== null) {
      const [wx, wy] = scene.hold(drag.node, x, y);
      return tell({ hold: { index: drag.node, x: wx, y: wy } });
    }
    scene.setHover(null);
    scene.pan(x - drag.x, y - drag.y);
    drag.x = x;
    drag.y = y;
  };
  function letGo(): void {
    scene.letGo();
    tell({ release: true });
  }
  /** 끌고 놓은 것은 클릭이 아니다. */
  let dragged = false;
  const onUp = () => {
    dragged = drag?.moved ?? false;
    if (dragged && drag!.node !== null) letGo();
    drag = null;
    canvas.style.cursor = '';
  };
  const onClick = (e: MouseEvent) => {
    if (dragged || e.detail > 1) return;
    const p = scene.pick(...spot(e));
    pressed = placeOf(p);
    click(p);
  };
  const onDouble = () => {
    if (pressed) openFileTab(absolute(pressed.path), { line: pressed.line });
    else showWhole();
  };
  const onWheel = (e: WheelEvent) => {
    e.preventDefault();
    if (pinch !== null) return;
    scene.setHover(null);
    // 한 줄 단위로 오는 휠은 픽셀로 바꾼다.
    const unit = e.deltaMode === WheelEvent.DOM_DELTA_LINE ? 16 : 1;
    // 두 손가락 벌리기를 ctrl이 붙은 작은 값의 휠로 보내는 웹뷰가 있다. ⌘을 누른 휠도 확대 · 축소다.
    if (hostOs === 'windows') {
      scene.zoom(Math.exp(-e.deltaY * unit * 0.0022), ...spot(e));
      return;
    }
    const wheel = e.ctrlKey ? null : wheelZoom(e.deltaY * unit);
    if (wheel !== null) scene.zoom(wheel, ...spot(e));
    else if (e.ctrlKey || e.metaKey) scene.zoom(Math.exp(-e.deltaY * unit * (e.ctrlKey ? 0.012 : 0.0022)), ...spot(e));
    else scene.pan(-e.deltaX * unit, -e.deltaY * unit);
  };
  /** WebKit은 두 손가락 벌리기를 따로 알린다. 도는 동안의 마지막 배율이다. */
  let pinch: number | null = null;
  const onPinch = (e: Event) => {
    e.preventDefault();
    const { scale } = e as Event & { scale: number };
    if (e.type === 'gesturestart') scene.setHover(null);
    else if (pinch) scene.zoom(scale / pinch, ...spot(e as MouseEvent));
    pinch = e.type === 'gestureend' ? null : scale;
  };

  const empty = () => !workspace() || (progress()?.state === 'ready' && progress()!.total === 0);
  const ready = () => progress()?.state === 'ready' && !empty();

  return (
    <div class="graph-page" ref={box} data-probe="graph.root" data-state={progress()?.state}>
      <canvas
        ref={canvas}
        data-probe="graph.canvas"
        onPointerDown={onDown}
        onPointerMove={onMove}
        onPointerUp={onUp}
        onPointerCancel={onUp}
        onPointerLeave={() => scene.setHover(null)}
        onClick={onClick}
        onDblClick={onDouble}
        on:wheel={{ handleEvent: onWheel, passive: false }}
      />
      <div class="graph-tools">
        <Show when={ready()}>
          <Show
            when={searching()}
            fallback={
              <button type="button" class="graph-ib" title={t('graph.search')} aria-label={t('graph.search')} data-probe="graph.search" onClick={() => toggleSearch(true)}>
                <Icon name="search" size={16} />
              </button>
            }
          >
            <label class="graph-find">
              <Icon name="search" size={13} />
              <input
                ref={(el) => queueMicrotask(() => el.focus())}
                data-probe="graph.search.input"
                placeholder={t('graph.search.placeholder')}
                value={text()}
                onInput={(e) => {
                  setText(e.currentTarget.value);
                  clearTimeout(timer);
                  timer = setTimeout(() => void search(), SEARCH_WAIT_MS);
                }}
                onKeyDown={(e) => {
                  if (e.key !== 'Escape' || e.isComposing) return;
                  e.stopPropagation();
                  toggleSearch(false);
                }}
                onBlur={() => !text().trim() && toggleSearch(false)}
              />
              <Show when={found() !== null}>
                <em title={t('graph.search.count', [found()!])} data-probe="graph.search.count">{found()}</em>
              </Show>
            </label>
          </Show>
          <button type="button" class="graph-ib" title={t('graph.fit')} aria-label={t('graph.fit')} data-probe="graph.fit" onClick={showWhole}>
            <Icon name="fit" size={16} />
          </button>
        </Show>
        <button type="button" class="graph-ib" title={t('graph.close')} aria-label={t('graph.close')} data-probe="graph.close" onClick={() => closeScreen()}>
          <Icon name="x" size={16} />
        </button>
        <Show when={!state.rightPanel.open}>
          <button type="button" class="graph-ib" title={t('shell.tabbar.openRight')} aria-label={t('shell.tabbar.openRight')} data-probe="graph.openRight" onClick={() => setRightPanel({ open: true })}>
            <Icon name="panel-r" size={16} />
          </button>
        </Show>
      </div>
      <div class="graph-head" data-probe="graph.head">
        <div class="graph-title">
          <h2>{workspace() ? workspaceName(workspace()!.title, workspace()!.path) : t('graph.title')}</h2>
          <Show when={selected()}>
            {(s) => (
              <div class="graph-path" data-probe="graph.path">
                {s().path}
                {s().fn ? ` › ${s().fn}` : ''}
              </div>
            )}
          </Show>
        </div>
      </div>
      <Show when={progress()?.state === 'indexing'}>
        <div class="graph-note" role="status" data-probe="graph.indexing">
          <b>{t('graph.indexing')}</b>
          <em>
            {progress()!.done.toLocaleString()} / {progress()!.total.toLocaleString()}
          </em>
        </div>
      </Show>
      <Show when={empty()}>
        <div class="graph-note" data-probe="graph.empty">
          <b>{t('graph.empty')}</b>
        </div>
      </Show>
    </div>
  );
}
