import { hostOs, path as paths } from '@ergane/ui/platform';
// 노트북의 HTML · JS 출력을 그리는 격리된 틀(spec/03 14절 보안 경계). 출력마다 HTML 파일을 임시 폴더에 쓰고, core 뷰어 서버
// (127.0.0.1의 다른 출처)가 그 폴더를 내보낸다. 앱 화면과 출처가 달라 틀 안 스크립트는 앱 명령을 부르지 못한다. 앱 문서의 CSP도
// 그 출처의 틀만 허용한다(`frame-src http://127.0.0.1:*`). 틀은 출력을 감싼 칸의 높이를 부모에 알린다(`abNbHeight`) — 문서 높이는
// 틀 높이 아래로 줄지 않아 쓰지 않는다.
import { tempDir } from '@tauri-apps/api/path';
import { WINDOWS_TEXT_FONT } from '../../../ui/fontNames';
import { request } from '../../../core/client';
import { fsCreate, fsWrite } from '../../../panels/files/api';

/** 같은 문서는 같은 파일 이름(다시 그려도 새로 쓰지 않는다). */
function nameOf(html: string): string {
  let h = 2166136261;
  for (let i = 0; i < html.length; i++) h = Math.imul(h ^ html.charCodeAt(i), 16777619);
  return `o-${(h >>> 0).toString(36)}-${html.length.toString(36)}.html`;
}

const ignore = () => undefined;

/** 출력 한 덩어리를 틀 문서로 감싼다. 글꼴 · 색은 앱의 어두운 바탕에 맞춘다. */
export function frameDocument(name: string, body: string): string {
  return `<!DOCTYPE html><html><head><meta charset="utf-8"><style>
html,body{margin:0;background:transparent;color:#cccccc;font:13px ${hostOs === 'windows' ? WINDOWS_TEXT_FONT : '-apple-system,sans-serif'}}
table{border-collapse:collapse}th,td{padding:2px 8px;border-bottom:1px solid #3c3c3c;text-align:right}
#ab-root{display:flow-root}
</style></head><body><div id="ab-root">${body}</div><script>
(function(){var root=document.getElementById('ab-root');
var send=function(){parent.postMessage({abNbHeight:Math.ceil(root.getBoundingClientRect().height),name:${JSON.stringify(name)}},'*')};
new ResizeObserver(send).observe(root);window.addEventListener('load',send);send();})();
</script></body></html>`;
}

/** 노트북 탭 하나의 틀 서버. 처음 틀이 필요할 때 연다. */
export class FrameHost {
  private root: Promise<string> | null = null;
  private origin: Promise<string> | null = null;
  private viewerId: string | null = null;
  private disposed = false;

  constructor(private readonly tabId: string) {}

  private folder(): Promise<string> {
    this.root ??= (async () => {
      const tmp = paths.read(await tempDir());
      const base = paths.join(tmp, 'ergane-notebook');
      await fsCreate(base, true).catch(ignore);
      const dir = `${base}/${this.tabId}`;
      await fsCreate(dir, true).catch(ignore);
      return dir;
    })();
    return this.root;
  }

  /** 출력 HTML을 틀 주소로. 실패하면 거절한다(부르는 쪽이 글 대체 출력을 보인다). */
  async url(html: string): Promise<{ url: string; name: string }> {
    const dir = await this.folder();
    // 틀 문서 틀(아래 frameDocument)이 바뀌면 이름도 바뀌게 문서 전체로 이름을 낸다 — 이미 있는 파일은 다시 쓰지 않는다.
    const name = nameOf(frameDocument('', html));
    await fsWrite(`${dir}/${name}`, frameDocument(name, html), null).catch(ignore);
    this.origin ??= request('viewer.open', { root: dir, file: `${dir}/${name}`, webviewOrigin: location.origin }).then((o) => {
      if (this.disposed) void request('viewer.close', { viewerId: o.viewerId }).catch(ignore);
      this.viewerId = o.viewerId;
      return new URL(o.url).origin;
    });
    return { url: `${await this.origin}/${encodeURIComponent(name)}`, name };
  }

  dispose(): void {
    this.disposed = true;
    if (this.viewerId) void request('viewer.close', { viewerId: this.viewerId }).catch(ignore);
  }
}
