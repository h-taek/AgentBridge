import { fileKeys, formatKeybinding, matches } from '../../commands/registry';
// 라이브러리 화면(spec/02 6.5절, 목업 12). 탭바 없이 가운데 전체를 쓰고, 모든 워크스페이스 세션들의 첨부를 최근 순 4열 벽돌
// 배치로 보인다. 누르면 첨부 보기(목업 11), 우클릭은 세션 입력에 넣기 · Finder에 표시 · 삭제. 단축키는 마우스를 올린 카드에
// 동작한다. attachments.changed가 오면 다시 받는다.
import { For, Show, createEffect, createMemo, createSignal, onCleanup } from 'solid-js';
import { mediaSrc } from '../../core/mediaSrc';
import type { AttachmentFile } from '@ergane/ui/protocol';
import { on, onReady, request } from '../../core/client';
import { requestAll } from '../../core/requestAll';
import { onHostState } from '../../core/devices';
import { deviceOf, LOCAL } from '../../core/ref';
import { HostMark } from '../../ui/HostMark';
import { t } from '../../i18n';
import { openMenu, toast } from '../../overlays';
import { openAttachment } from '../../overlays/attachment/Viewer';
import { fileIconUrl } from '../../panels/files/fileIcon';
import { revealInFinder } from '../../shell/actions';
import { basename } from '../../state/actions';
import { closeScreen, errorText, openSessionTab, openWorkspace, state } from '../../state/store';
import { workspaceReady } from '../home/HomeBoard';
import { insertIntoSession } from '../../tabs/session/live';
import { Icon } from '../../ui/icons';
import { COLUMNS, GAP, cardHeight, cardKind, placeColumns } from './model';
import './attachments.css';

const keyOf = (f: AttachmentFile) => `${f.path}|${f.addedAt}`;

/** 카드의 비율(가로/세로)과 카드에 놓을 그림 주소. 읽지 못하면 null(아이콘 칸으로 보인다). */
type Thumb = { ratio: number; src: string } | null;

/** 영상 카드에 놓을 첫 장면 그림의 폭. 카드 폭(열 폭)의 두 배 남짓이면 레티나에서도 흐리지 않다. */
const POSTER_WIDTH = 640;

/**
 * 그림 · 영상의 비율을 읽고, 영상은 0.1초 장면을 그림으로 떠 둔다. 카드에 <video>를 그대로 두면 WKWebView가 멈춘 영상의
 * 장면을 그리지 않을 때가 있어(데이터는 받았는데 빈칸) 그림으로 놓는다.
 */
function readThumb(path: string): Promise<Thumb> {
  const kind = cardKind(path);
  if (kind === 'tile') return Promise.resolve(null);
  return new Promise((resolve) => {
    const src = mediaSrc(path);
    if (kind === 'image') {
      const img = new Image();
      img.onload = () => resolve(img.naturalWidth > 0 && img.naturalHeight > 0 ? { ratio: img.naturalWidth / img.naturalHeight, src } : null);
      img.onerror = () => resolve(null);
      img.src = src;
      return;
    }
    const v = document.createElement('video');
    v.muted = true;
    v.preload = 'auto';
    v.onloadeddata = () => {
      if (!(v.videoWidth > 0 && v.videoHeight > 0)) return resolve(null);
      v.currentTime = Math.min(0.1, v.duration || 0);
    };
    v.onseeked = () => {
      const ratio = v.videoWidth / v.videoHeight;
      const c = document.createElement('canvas');
      c.width = Math.min(POSTER_WIDTH, v.videoWidth);
      c.height = Math.round(c.width / ratio);
      c.getContext('2d')?.drawImage(v, 0, 0, c.width, c.height);
      resolve({ ratio, src: c.toDataURL('image/jpeg', 0.85) });
      v.removeAttribute('src');
      v.load();
    };
    v.onerror = () => resolve(null);
    v.src = src;
  });
}

function reveal(f: AttachmentFile): void {
  if (deviceOf(f.path) === LOCAL) void revealInFinder(f.path);
}

async function remove(f: AttachmentFile): Promise<void> {
  try {
    await request('attachment.delete', { path: f.path });
  } catch (e) {
    void toast({ kind: 'error', message: errorText(e) });
  }
}

/** 그 첨부의 세션 탭을 열고 입력에 넣는다. 그 워크스페이스가 열려 있지 않으면 먼저 연다(홈 보드 카드와 같다). */
async function insert(f: AttachmentFile): Promise<void> {
  if (!state.workspaces.some((w) => w.workspaceId === f.workspaceId)) {
    const ws = (await request('workspace.list', {}, deviceOf(f.workspaceId))).workspaces.find((w) => w.workspaceId === f.workspaceId);
    if (!ws) return;
    openWorkspace(ws.workspacePath, { stay: true });
    if (!(await workspaceReady(ws.workspacePath))) return;
  }
  await openSessionTab(f.sessionId, { focus: true });
  insertIntoSession(f.sessionId, [f.path]);
}

export function AttachmentsScreen() {
  const [files, setFiles] = createSignal<AttachmentFile[] | null>(null);
  const [thumbs, setThumbs] = createSignal<Record<string, Thumb>>({});
  const [width, setWidth] = createSignal(0);
  const [hovered, setHovered] = createSignal<AttachmentFile | null>(null);
  const [picked, setPicked] = createSignal<string | null>(null);
  let seq = 0;
  // 열 폭은 벽돌 틀의 폭에서 정한다. 틀은 '첨부 없음'과 오가며 새로 생기므로 ref마다 붙이고, 떨어진 틀의 값은 버린다.
  const ro = new ResizeObserver((entries) => {
    for (const e of entries) if (e.target.isConnected) setWidth(e.target.clientWidth);
  });
  onCleanup(() => ro.disconnect());

  async function load(): Promise<void> {
    const mine = ++seq;
    try {
      const all = (await requestAll('attachment.list', {})).map((r) => r.files);
      // 기기마다 최근 순이다. 여럿이면 합쳐 다시 세운다.
      const list = all.length > 1 ? all.flat().sort((a, b) => b.addedAt.localeCompare(a.addedAt)) : all[0];
      if (mine === seq) setFiles(list);
    } catch (e) {
      if (mine === seq) void toast({ kind: 'error', message: errorText(e) });
    }
  }

  void load();
  const offChanged = on('attachments.changed', () => void load());
  const offReady = onReady(() => void load());
  const offHosts = onHostState((s) => s.state === 'offline' && void load());

  // 카드 높이를 정하려고 그림 · 영상의 비율을 읽는다. 다 읽은 뒤 한 번에 놓는다.
  const asked = new Set<string>();
  createEffect(() => {
    for (const f of files() ?? []) {
      const key = keyOf(f);
      if (asked.has(key)) continue;
      asked.add(key);
      void readThumb(f.path).then((r) => setThumbs((cur) => ({ ...cur, [key]: r })));
    }
  });

  const columns = createMemo(() => {
    const list = files();
    const w = width();
    const known = thumbs();
    if (!list || w === 0 || list.some((f) => !(keyOf(f) in known))) return null;
    const colWidth = (w - GAP * (COLUMNS - 1)) / COLUMNS;
    return placeColumns(list.map((f) => cardHeight(colWidth, known[keyOf(f)]?.ratio ?? null))).map((col) => col.map((i) => list[i]));
  });

  // 단축키는 마우스를 올린 카드에(spec/02 6.5절). 첨부 보기가 열려 있으면 보기가 먼저 받는다.
  const onKey = (e: KeyboardEvent) => {
    const f = hovered();
    const typing = e.target instanceof Element && e.target.closest('input, textarea, [contenteditable="true"]');
    if (!f || typing) return;
    if (matches(fileKeys.reveal, e)) reveal(f);
    else if (matches(fileKeys.remove, e)) void remove(f);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  window.addEventListener('keydown', onKey);
  onCleanup(() => {
    window.removeEventListener('keydown', onKey);
    offChanged();
    offReady();
    offHosts();
  });

  const onMenu = async (e: MouseEvent, f: AttachmentFile) => {
    e.preventDefault();
    setPicked(keyOf(f));
    const id = await openMenu(
      new DOMRect(e.clientX, e.clientY, 0, 0),
      [
        { id: 'insert', label: t('attachments.insert') },
        { separator: true },
        ...(deviceOf(f.path) === LOCAL
          ? [{ id: 'reveal', label: t('attachments.reveal'), keybinding: formatKeybinding(fileKeys.reveal) }, { separator: true as const }]
          : []),
        { id: 'delete', label: t('attachments.delete'), keybinding: formatKeybinding(fileKeys.remove) },
      ],
      { probe: 'overlay.rc-att' },
    );
    setPicked(null);
    if (id === 'insert') void insert(f);
    else if (id === 'reveal') reveal(f);
    else if (id === 'delete') void remove(f);
  };

  const Card = (props: { f: AttachmentFile }) => {
    const name = () => basename(props.f.path);
    const thumb = () => thumbs()[keyOf(props.f)] ?? null;
    return (
      <div
        class="att-card"
        classList={{ tile: !thumb(), pick: picked() === keyOf(props.f) }}
        title={name()}
        data-probe="attachments.card"
        onClick={() => openAttachment(props.f.path, { reveal: () => reveal(props.f), remove: () => remove(props.f) })}
        onContextMenu={(e) => void onMenu(e, props.f)}
        onMouseEnter={() => setHovered(props.f)}
        onMouseLeave={() => setHovered((h) => (h === props.f ? null : h))}
      >
        <Show
          when={thumb()}
          fallback={
            <>
              <img class="fi" src={fileIconUrl(name(), false)} alt="" draggable={false} />
              <span class="nm">{name()}</span>
            </>
          }
        >
          {(th) => <img class="th" src={th().src} alt="" draggable={false} style={{ 'aspect-ratio': String(th().ratio) }} />}
        </Show>
        <HostMark at={props.f.path} />
      </div>
    );
  };

  return (
    <div class="att" data-probe="attachments.root">
      <div class="att-page">
        <button type="button" class="att-close" title={t('attachments.close')} onClick={() => closeScreen()} data-probe="attachments.close">
          <Icon name="x" />
        </button>
        <div class="att-wrap">
          <h2>{t('attachments.title')}</h2>
          <Show when={files()?.length !== 0} fallback={<div class="att-empty">{t('attachments.empty')}</div>}>
            <div ref={(el) => ro.observe(el)} class="att-mason">
              <For each={columns() ?? []}>
                {(col) => (
                  <div class="att-col">
                    <For each={col}>{(f) => <Card f={f} />}</For>
                  </div>
                )}
              </For>
            </div>
          </Show>
        </div>
      </div>
    </div>
  );
}
