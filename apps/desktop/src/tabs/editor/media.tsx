// 편집기 탭의 미디어 보기(spec/02 6.3절): 그림 · 영상 · 소리 · PDF는 웹 엔진이 그대로 보인다(고치지 않는다). VS Code가 확장 없이
// 기본으로 보이는 형식과 같다(research/15). 내용은 미디어 프로토콜(src-tauri/src/media.rs)로 읽는다 — 영상 · 소리는
// 범위 요청으로 필요한 부분만 받는다(spec/03 14절 '파일 내용이 가는 길'). 파일이 바뀌면(감시) 새 주소로 다시 받는다(mediaSrc).
// - 그림 확대 · 축소는 VS Code 그림 미리보기(media-preview imagePreview.js)를 그대로 옮겼다: 처음엔 맞춤, 클릭 확대 · Option+클릭 축소
//   (단계 zoomLevels), 핀치 · Option+스크롤은 한 번에 7.5%, 10%~2000%, 300% 이상은 픽셀 그대로, 확대 · 축소 때 화면 중심 유지.
//   크기와 배율은 탭 머리 줄에 보이고(VS Code 상태 표시줄), 누르면 배율을 고른다.
// - webm: WebKit의 webm 재생기는 디코딩은 하지만 이 앱의 투명 창에서 영상 화면을 붙이지 못한다(영상 칸이 비어 보인다). 영상
//   요소 아래에 캔버스를 깔고 프레임마다 그려 비쳐 보이게 한다. 재생 컨트롤은 영상 요소의 것을 그대로 쓴다.
import { mediaSrc } from '../../core/mediaSrc';
import { createEffect, createMemo, createSignal, Match, onCleanup, onMount, Show, Switch, untrack } from 'solid-js';
import { t } from '../../i18n';
import { openMenu } from '../../overlays';
import { fsRead, onFsChanges } from '../../panels/files/api';

export type MediaKind = 'image' | 'video' | 'audio' | 'pdf';

const KINDS: Record<string, MediaKind> = {
  jpg: 'image',
  jpe: 'image',
  jpeg: 'image',
  png: 'image',
  bmp: 'image',
  gif: 'image',
  ico: 'image',
  webp: 'image',
  avif: 'image',
  svg: 'image',
  mp4: 'video',
  webm: 'video',
  mp3: 'audio',
  wav: 'audio',
  ogg: 'audio',
  oga: 'audio',
  pdf: 'pdf',
};

/** 웹 엔진으로 보일 파일이면 그 종류. 확장자로 정한다(대소문자 무시). */
export function mediaKind(path: string): MediaKind | null {
  const name = path.slice(path.lastIndexOf('/') + 1);
  const dot = name.lastIndexOf('.');
  return dot > 0 ? (KINDS[name.slice(dot + 1).toLowerCase()] ?? null) : null;
}

/** 바뀐 경로가 이 파일이거나 그 위 폴더다. */
const affects = (changed: string, path: string) => changed === path || path.startsWith(`${changed}/`);

export type Scale = number | 'fit';

/** 그림 확대 상태. 보기(ImageView)가 바꾸고 알리며, 탭 머리 줄(ZoomStatus)이 보이고 고른다. */
export interface ZoomControl {
  size: () => string | null;
  scale: () => Scale;
  /** 머리 줄이 배율을 고른다. */
  setScale(s: Scale): void;
  /** 보기가 붙인다: 배율을 적용하는 함수. */
  attach(apply: (s: Scale) => void): void;
  /** 보기가 알린다. */
  report(s: Scale): void;
  reportSize(size: string): void;
}



const PIXELATION_THRESHOLD = 3;
const SCALE_PINCH_FACTOR = 0.075;
const MAX_SCALE = 20;
const MIN_SCALE = 0.1;
export const ZOOM_LEVELS = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1, 1.5, 2, 3, 5, 7, 10, 15, 20];
const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), hi);

export function createZoomControl(): ZoomControl {
  const [size, setSize] = createSignal<string | null>(null);
  const [scale, setScale] = createSignal<Scale>('fit');
  let apply: ((s: Scale) => void) | null = null;
  return {
    size,
    scale,
    setScale: (s) => (apply ? apply(s) : setScale(s)),
    attach: (fn) => (apply = fn),
    report: setScale,
    reportSize: setSize,
  };
}

/** 탭 머리 줄의 크기 · 배율 표시(VS Code 상태 표시줄의 그림 크기 · 확대/축소 항목). 배율을 누르면 고른다. */
export function ZoomStatus(props: { zoom: ZoomControl }) {
  const label = () => {
    const s = props.zoom.scale();
    return s === 'fit' ? t('editor.zoomWhole') : `${Math.round(s * 100)}%`;
  };
  const pick = async (e: MouseEvent) => {
    const id = await openMenu(
      (e.currentTarget as HTMLElement).getBoundingClientRect(),
      [...ZOOM_LEVELS.map((z) => ({ id: String(z), label: `${Math.round(z * 100)}%` })), { id: 'fit', label: t('editor.zoomWhole') }],
      { align: 'right', highlight: String(props.zoom.scale()) },
    );
    if (id) props.zoom.setScale(id === 'fit' ? 'fit' : Number(id));
  };
  return (
    <Show when={props.zoom.size()}>
      <span class="media-size" data-probe="tab.editor.imageSize">
        {props.zoom.size()}
      </span>
      <button type="button" class="media-zoom" title={t('editor.zoomPick')} data-probe="tab.editor.zoom" onClick={(e) => void pick(e)}>
        {label()}
      </button>
    </Show>
  );
}

/**
 * 폭과 높이가 없는 SVG의 크기(viewBox). 폭이나 높이가 있으면 null — 웹 엔진이 아는 크기를 쓴다.
 * 크기가 없는 그림은 웹 엔진이 자리에 맞춰 그려 `zoom`이 먹지 않고, 크기를 물으면 300x150에 맞춘 값을 준다(research/13).
 */
export function svgViewBoxSize(source: string): { width: number; height: number } | null {
  const root = new DOMParser().parseFromString(source, 'image/svg+xml').documentElement;
  const sized = (name: string) => /^\s*[\d.]+(?!.*%)/.test(root.getAttribute(name) ?? '');
  if (root.localName !== 'svg' || sized('width') || sized('height')) return null;
  const [, , width, height] = (root.getAttribute('viewBox') ?? '').trim().split(/[\s,]+/).map(Number);
  return width > 0 && height > 0 ? { width, height } : null;
}

/** 그림 보기: VS Code 그림 미리보기의 확대 · 축소. */
function ImageView(props: { path: string; src: string; zoom: ZoomControl; focused: boolean }) {
  const zoom = untrack(() => props.zoom);
  let container!: HTMLDivElement;
  let image!: HTMLImageElement;
  let scale: Scale = untrack(zoom.scale);
  let loaded = false;
  /** 100%의 크기. */
  let base = { width: 0, height: 0 };
  let altPressed = false;
  let consumeClick = false;
  const [pixelated, setPixelated] = createSignal(false);
  const [zoomOutCursor, setZoomOutCursor] = createSignal(false);

  const updateScale = (next: Scale) => {
    if (!loaded) return;
    if (next === 'fit') {
      scale = 'fit';
      setPixelated(false);
      image.classList.add('scale-to-fit');
      for (const name of ['zoom', 'width', 'height']) image.style.removeProperty(name);
    } else {
      scale = clamp(next, MIN_SCALE, MAX_SCALE);
      setPixelated(scale >= PIXELATION_THRESHOLD);
      const dx = (container.scrollLeft + container.clientWidth / 2) / container.scrollWidth;
      const dy = (container.scrollTop + container.clientHeight / 2) / container.scrollHeight;
      image.classList.remove('scale-to-fit');
      Object.assign(image.style, { width: `${base.width}px`, height: `${base.height}px` });
      image.style.setProperty('zoom', String(scale));
      container.scrollLeft = container.scrollWidth * dx - container.clientWidth / 2;
      container.scrollTop = container.scrollHeight * dy - container.clientHeight / 2;
    }
    zoom.report(scale);
  };
  zoom.attach(updateScale);

  const onLoad = async () => {
    const src = image.src;
    const svg = /\.svg$/i.test(props.path) ? await fsRead(props.path).catch(() => null) : null;
    // 읽는 사이 파일이 또 바뀌었다. 새 그림의 onLoad가 잰다.
    if (image.src !== src) return;
    base = (svg?.content && svgViewBoxSize(svg.content)) || { width: image.naturalWidth, height: image.naturalHeight };
    loaded = true;
    zoom.reportSize(`${Math.round(base.width)}x${Math.round(base.height)}`);
    updateScale(scale);
  };

  const firstZoom = () => {
    scale = image.clientWidth / base.width;
    updateScale(scale);
  };
  const zoomIn = () => {
    if (scale === 'fit') firstZoom();
    const s = scale as number;
    updateScale(ZOOM_LEVELS.find((z) => z > s) ?? MAX_SCALE);
  };
  const zoomOut = () => {
    if (scale === 'fit') firstZoom();
    const s = scale as number;
    updateScale([...ZOOM_LEVELS].reverse().find((z) => z < s) ?? MIN_SCALE);
  };

  const onKey = (e: KeyboardEvent) => {
    if (!loaded || !props.focused) return;
    altPressed = e.altKey;
    setZoomOutCursor(altPressed);
  };
  onMount(() => {
    window.addEventListener('keydown', onKey);
    window.addEventListener('keyup', onKey);
  });
  onCleanup(() => {
    window.removeEventListener('keydown', onKey);
    window.removeEventListener('keyup', onKey);
  });
  // 탭이 초점을 잃으면 눌림 상태를 잊는다(VS Code setActive(false)).
  createEffect(() => {
    if (!props.focused) {
      altPressed = false;
      setZoomOutCursor(false);
    }
  });

  return (
    <div
      ref={container}
      class="media-image"
      classList={{ ready: zoom.size() !== null, 'zoom-in': !zoomOutCursor(), 'zoom-out': zoomOutCursor() }}
      data-probe="tab.editor.imageView"
      onMouseDown={(e) => {
        if (e.button !== 0) return;
        altPressed = e.altKey;
        // 초점이 없던 탭을 누른 첫 클릭은 탭을 고르는 데 쓴다(VS Code).
        consumeClick = !props.focused;
      }}
      onClick={(e) => {
        if (!loaded || e.button !== 0) return;
        if (consumeClick) {
          consumeClick = false;
          return;
        }
        if (scale === 'fit') firstZoom();
        if (!altPressed) zoomIn();
        else zoomOut();
      }}
      onWheel={(e) => {
        // 핀치는 ctrl이 눌린 스크롤로 온다.
        if (e.ctrlKey) e.preventDefault();
        if (!loaded) return;
        if (!e.altKey && !e.ctrlKey) return;
        e.preventDefault();
        if (scale === 'fit') firstZoom();
        const delta = e.deltaY > 0 ? 1 : -1;
        updateScale((scale as number) * (1 - delta * SCALE_PINCH_FACTOR));
      }}
    >
      <img
        ref={image}
        class="scale-to-fit"
        classList={{ pixelated: pixelated() }}
        src={props.src}
        alt=""
        draggable={false}
        onLoad={() => void onLoad()}
      />
    </div>
  );
}

/** 영상 보기. webm은 영상 화면을 캔버스로 대신 그린다(머리 주석). */
function VideoView(props: { src: string; webm: boolean }) {
  let video!: HTMLVideoElement;
  let canvas: HTMLCanvasElement | undefined;
  onMount(() => {
    if (!props.webm || !canvas) return;
    const c = canvas;
    const g = c.getContext('2d');
    const draw = () => {
      if (!g || !video.videoWidth) return;
      const r = video.getBoundingClientRect();
      const ratio = window.devicePixelRatio || 1;
      const w = Math.round(r.width * ratio);
      const h = Math.round(r.height * ratio);
      if (c.width !== w || c.height !== h) Object.assign(c, { width: w, height: h });
      Object.assign(c.style, { width: `${r.width}px`, height: `${r.height}px` });
      g.drawImage(video, 0, 0, w, h);
    };
    let stop = false;
    const loop = () => {
      if (stop) return;
      draw();
      video.requestVideoFrameCallback(loop);
    };
    video.requestVideoFrameCallback(loop);
    for (const ev of ['loadeddata', 'seeked', 'pause']) video.addEventListener(ev, draw);
    const ro = new ResizeObserver(draw);
    ro.observe(video);
    onCleanup(() => {
      stop = true;
      ro.disconnect();
    });
  });
  return (
    <div class="media-video">
      <Show when={props.webm}>
        <canvas ref={canvas} class="media-canvas" />
      </Show>
      <video ref={video} src={props.src} controls preload="auto" />
    </div>
  );
}

export function MediaView(props: { path: string; kind: MediaKind; zoom?: ZoomControl; focused?: boolean }) {
  const [round, setRound] = createSignal(0);
  // eslint-disable-next-line solid/reactivity -- 감시 알림이 올 때마다 그때의 경로를 읽는다
  const off = onFsChanges((c) => {
    if (c.changes.some((x) => affects(x.path, props.path))) setRound((n) => n + 1);
  });
  onCleanup(off);
  // 탭이 옮겨지면 같은 경로가 다시 온다. 주소를 새로 만들면 처음부터 다시 불러온다.
  const path = createMemo(() => props.path);
  const src = createMemo(() => {
    round();
    return mediaSrc(path());
  });
  const zoom = untrack(() => props.zoom) ?? createZoomControl();
  return (
    <div class="media" data-kind={props.kind} data-probe="tab.editor.media">
      <Switch>
        <Match when={props.kind === 'image'}>
          <ImageView path={props.path} src={src()} zoom={zoom} focused={!!props.focused} />
        </Match>
        <Match when={props.kind === 'video'}>
          <VideoView src={src()} webm={/\.webm$/i.test(props.path)} />
        </Match>
        <Match when={props.kind === 'audio'}>
          <audio src={src()} controls />
        </Match>
        <Match when={props.kind === 'pdf'}>
          <iframe src={src()} title="" />
        </Match>
      </Switch>
    </div>
  );
}
