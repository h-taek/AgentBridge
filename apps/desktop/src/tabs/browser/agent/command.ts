import { parser } from '@lezer/javascript';
import { homeDir } from '@tauri-apps/api/path';
import { homeOf } from '../../../core/home';
import { reach, toRemote } from '../../../core/ports';
import { deviceOf, LOCAL, pathOf, type Device } from '../../../core/ref';
import { deviceOfSession } from '../../../core/sessionDevice';
import type { BrowserCommandParams } from '@ergane/ui/protocol';
import { request } from '../../../core/client';
import { allViews, findTab, findWorkspace, tabsOf } from '../../../state/actions';
import { closeTab, findSessionTab, setTabData, state } from '../../../state/store';
import { rootsOf } from '../../../panels/files/roots';
import { rawMessage } from '../../../invoke';
import { t } from '../../../i18n';
import { moveCursor, pressCursor } from './cursor';
import * as api from '../api';
import { classifyAddress, isFileAddress } from '../address';
import { isOpened, markReplacing, whenOpened } from '../live';
import type { BrowserTabData } from '../Body';
import { openAgentTab } from '../open';
import { fileTitle } from '../viewerModel';
import { formatConsole, formatNetwork } from '../page/format';
import { presetViewport, setViewport, viewportOf, type ColorScheme } from '../viewport';
import { agentTabId, grant, grantOpened, isCut, onCut, openerOf, ownerOf, tabFromAgentId, wake } from './owners';
import { recordsOf, resetRecords } from './records';
import { setSummary } from './summary';
import { answerDialog, dialogOf, onDialog, type BrowserDialog } from './dialog';

type Result = { exitCode: number; stdout: string; stderr: string };
type Context = Pick<BrowserCommandParams, 'sessionId' | 'workspaceId'>;
const ok = (stdout = ''): Result => ({ exitCode: 0, stdout, stderr: '' });
const commands: Array<[string, string, string]> = [
  ['tabs', 'tabs', '이 워크스페이스의 탭'],
  ['open', 'open [<주소>]', '새 탭 열기'],
  ['close', 'close <탭>', '탭 닫기'],
  ['dialog', 'dialog <탭> <accept [<글>] | dismiss>', '경고창에 답하기'],
  ['go', 'go <탭> <주소 | back | forward> [--force]', '이동'],
  ['shot', 'shot <탭> [--region x0,y0,x1,y1] [--scale s]', '화면 사진'],
  ['read', 'read <탭> [--interactive] [--depth N] [--ref ref_N] [--max-chars N]', '접근성 트리'],
  ['text', 'text <탭> [--max-chars N]', '본문 평문'],
  ['find', 'find <탭> "<질문>"', '요소 찾기'],
  ['click', 'click <탭> <x,y | ref_N> [--right] [--count 2 | 3] [--mods <키>]', '클릭'],
  ['hover', 'hover <탭> <x,y | ref_N>', '마우스 올리기'],
  ['drag', 'drag <탭> <x,y> <x,y>', '끌기'],
  ['type', 'type <탭> "<글>"', '글자 입력'],
  ['key', 'key <탭> "<키 …>" [--repeat N]', '키 입력'],
  ['scroll', 'scroll <탭> <x,y> <up | down | left | right> [--amount N]', '휠 스크롤'],
  ['scroll-to', 'scroll-to <탭> ref_N', '요소로 스크롤'],
  ['wait', 'wait <초>', '기다림'],
  ['fill', 'fill <탭> ref_N <값>', '입력 값 넣기'],
  ['js', 'js <탭> "<코드>"', '페이지 안에서 실행'],
  ['console', 'console <탭> [--pattern <정규식>] [--errors] [--clear] [--limit N]', '콘솔 기록'],
  ['network', 'network <탭> [--url <조각>] [--clear] [--limit N]', '네트워크 기록'],
  ['upload', 'upload <탭> ref_N <경로> …', '파일 넣기'],
  ['drop', 'drop <탭> <x,y> <경로> …', '파일 끌어 놓기'],
  ['gif', 'gif <탭> start | stop | export | clear', '동작 녹화'],
  ['viewport', 'viewport <탭> <responsive | mobile | tablet | 1024x768 | 1280x800 | <W>x<H>> [--color-scheme light | dark | system]', '뷰포트와 화면 모드'],
  ['batch', "batch --json '<동작 목록>'", '여러 동작을 차례로'],
];
// 동작 목록은 core의 COMMANDS와 같다. 개별 사용법은 spec/02 6.10절의 표기다.
const coreForms: Record<string, string> = {
  find: 'find <탭> <질문>', type: 'type <탭> <글>', key: 'key <탭> <키 …> [--repeat N]',
  js: 'js <탭> <코드>', viewport: 'viewport <탭> <크기> [--color-scheme light | dark | system]',
  batch: 'batch --json <동작 목록>',
};
const usage = (name: string): Result => {
  const command = commands.find(([key]) => key === name);
  const stderr = command ? `사용법: ergane browser ${command[1]}` :
    `사용법: ergane browser <동작>\n\n${commands.map(([key, form, desc]) => `  ${coreForms[key] ?? form} — ${desc}\n`).join('')}`;
  return { exitCode: 2, stdout: '', stderr };
};
const recording = new Set<string>();
const refPattern = /^ref_[1-9]\d*$/;
const posPattern = /^(-?\d+(?:\.\d+)?),(-?\d+(?:\.\d+)?)$/;
function position(s: string): [number, number] | null {
  const m = posPattern.exec(s); return m ? [Number(m[1]), Number(m[2])] : null;
}
function integer(s: string | undefined, min: number, max: number): number | undefined {
  if (s === undefined || !/^\d+$/.test(s)) return undefined;
  const n = Number(s); return Number.isSafeInteger(n) && n >= min && n <= max ? n : undefined;
}
/** 마지막 최상위 식의 값만 돌린다. */
export function scriptBody(code: string): string {
  const tree = parser.parse(code);
  let last = tree.topNode.lastChild;
  while (last && last.type.isError) last = last.prevSibling;
  if (last?.name !== 'ExpressionStatement') return code;
  const expr = last.firstChild;
  return expr ? `${code.slice(0, last.from)}return (${code.slice(expr.from, expr.to)});${code.slice(last.to)}` : code;
}
export function particle(s: string): string {
  const last = Array.from(s).at(-1) ?? '';
  const c = last.charCodeAt(0);
  const hasFinal = c >= 0xac00 && c <= 0xd7a3 ? (c - 0xac00) % 28 !== 0 : /[013678]/.test(last);
  return hasFinal ? '을' : '를';
}
function parse(args: string[], flags: Record<string, 'value' | 'boolean'>): { positional: string[]; options: Record<string, string | boolean> } | null {
  const positional: string[] = [], options: Record<string, string | boolean> = {};
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    if (!a.startsWith('--')) { positional.push(a); continue; }
    if (!(a in flags) || a in options) return null;
    if (flags[a] === 'boolean') options[a] = true;
    else { if (i + 1 === args.length || args[i + 1].startsWith('--')) return null; options[a] = args[++i]; }
  }
  return { positional, options };
}
const stringOption = (o: Record<string, string | boolean>, key: string): string | undefined => typeof o[key] === 'string' ? o[key] as string : undefined;
function tab(id: string, ctx: Context): string {
  const actual = tabFromAgentId(id);
  const found = actual && findTab(state, actual);
  if (!actual || !found || found.tab.kind !== 'browser') throw new Error(`${id} 탭이 없다.`);
  if (ownerOf(actual)?.sessionId === ctx.sessionId) return actual;
  if (isCut(actual, ctx.sessionId)) throw new Error(`${id}은 사용자가 조작을 끊은 탭이다. 이 세션은 다룰 수 없다.`);
  if (inUse(actual)) throw new Error(`${id}은 다른 세션이 쓰는 중이다.`);
  if (found.path !== workspaceOf(ctx)?.path) throw new Error(`${id}은 이 세션이 다룰 수 있는 탭이 아니다.`);
  grant(actual, { sessionId: ctx.sessionId });
  return actual;
}
const workspaceOf = (ctx: Context) => state.workspaces.find((w) => w.workspaceId === ctx.workspaceId);
/** 도는 세션이 쥔 탭. 끝난 세션의 탭은 쥔 세션이 없는 것으로 본다. */
function inUse(tabId: string): boolean {
  const owner = ownerOf(tabId)?.sessionId;
  return owner !== undefined && Object.values(state.sessions).flat().some((s) => s.sessionId === owner && s.running);
}
/** `browser tabs`의 줄 끝에 붙는 탭의 처지. */
function standing(tabId: string, sessionId: string): string {
  if (ownerOf(tabId)?.sessionId !== sessionId) {
    if (isCut(tabId, sessionId)) return '사용자가 조작을 끊은 탭';
    if (inUse(tabId)) return '다른 세션이 쓰는 중';
  }
  const opener = openerOf(tabId);
  if (!opener) return '사용자가 연 탭';
  return opener === sessionId ? '이 세션이 연 탭' : '다른 세션이 연 탭';
}
const homeFor = async (device: Device): Promise<string | null> => (device === LOCAL ? homeDir() : homeOf(device));
async function resolveAddress(address: string, workspacePath: string): Promise<string> {
  const device = deviceOf(workspacePath);
  const target = classifyAddress(address, rootsOf(workspacePath).map(pathOf), await homeFor(device));
  if (target.kind === 'error') throw new Error(t(`browser.err.${target.reason}`));
  return target.kind === 'file' ? target.path : toRemote(device, target.url);
}
/** `open`이 연 탭의 첫 페이지. `open`은 탭 id를 바로 내고, 그 탭의 다음 명령이 이것을 기다린다. */
const opening = new Map<string, Promise<void>>();
function awaitFirstPage(id: string): void {
  const page = whenOpened(id, 10_000).then(() => arrive(id, 'about:blank', async () => {})).then(() => undefined, () => undefined).finally(() => opening.delete(id));
  opening.set(id, page);
}
async function ready(id: string, label: string): Promise<void> {
  try { await whenOpened(id, 10_000); }
  catch { throw new Error(`${label} 탭의 페이지를 열지 못했다.`); }
  await opening.get(id);
}
async function filePaths(paths: string[], ctx: Context): Promise<string[]> {
  const session = Object.values(state.sessions).flat().find((item) => item.sessionId === ctx.sessionId);
  const device = deviceOfSession(ctx.sessionId);
  const resolved: string[] = [];
  for (const path of paths) {
    if (path.startsWith('/')) resolved.push(path);
    else if (path.startsWith('~')) {
      resolved.push(`${((await homeFor(device)) ?? '').replace(/\/+$/, '')}${path.slice(1)}` || '/');
    } else {
      if (!session?.cwd) throw new Error(`${path}: 세션 작업 폴더를 알 수 없어 상대 경로를 풀지 못했다.`);
      resolved.push(`${pathOf(session.cwd).replace(/\/+$/, '')}/${path}`);
    }
  }
  return resolved;
}
let attachmentSerial = 0;
/** 같은 밀리초에 여러 명령이 겹쳐도 앞의 첨부를 덮지 않는다. */
function attachmentName(id: string, extension: 'png' | 'gif'): string {
  const d = new Date();
  const two = (n: number) => String(n).padStart(2, '0');
  const date = `${d.getFullYear()}${two(d.getMonth() + 1)}${two(d.getDate())}`;
  const time = `${two(d.getHours())}${two(d.getMinutes())}${two(d.getSeconds())}`;
  const ms = String(d.getMilliseconds()).padStart(3, '0');
  return `browser-${agentTabId(id)}-${date}-${time}-${ms}-${++attachmentSerial}.${extension}`;
}
async function save(ctx: Context, name: string, dataBase64: string): Promise<string> {
  return pathOf((await request('attachment.save', { workspaceId: ctx.workspaceId, sessionId: ctx.sessionId, name, dataBase64 })).path);
}
async function screenshot(ctx: Context, id: string, region: [number, number, number, number] | null = null, scale: number | null = null): Promise<string> {
  const image = await api.shot(id, region, scale);
  const path = await save(ctx, attachmentName(id, 'png'), image.base64);
  return `화면 사진: ${path} (${image.width}x${image.height})`;
}
/** 이동을 시작하고, 새 페이지가 다 열리거나(로드 끝) 주소가 바뀐 채 로드가 멈출 때까지 기다려 도착 주소를 준다.
 *  10초 안에 끝나지 않으면 그때의 주소를 준다. 페이지가 죽거나 열기에 실패하면 거절한다. */
async function arrive(id: string, from: string | null, start: () => Promise<void>): Promise<string> {
  let cancel = () => {};
  const arrival = new Promise<string>((resolve, reject) => {
    let done = false;
    let pollTimer: ReturnType<typeof setTimeout>;
    const finish = (url?: string | null) => {
      if (done) return;
      done = true; clearTimeout(timer); clearTimeout(pollTimer); off();
      if (url) resolve(url); else reject(new Error('이동한 페이지를 확인하지 못했다.'));
    };
    const off = api.onEvents(id, (event) => {
      if (event.type === 'load' && event.phase === 'finished') finish(event.url);
      else if (event.type === 'failed' || event.type === 'dead') finish();
    });
    const timer = setTimeout(() => { void api.state(id).then((current) => finish(current.url ?? from), () => finish()); }, 10_000);
    const poll = async () => {
      try {
        const current = await api.state(id);
        if (current.url && current.url !== from && !current.loading) { finish(current.url); return; }
      } catch { finish(); return; }
      if (!done) pollTimer = setTimeout(() => void poll(), 100);
    };
    pollTimer = setTimeout(() => void poll(), 100);
    cancel = () => finish();
  });
  const [, arrived] = await Promise.all([start().catch((error: unknown) => { cancel(); throw error; }), arrival]);
  return arrived;
}
async function frame(id: string, point: [number, number] | null = null): Promise<void> {
  if (recording.has(id)) await api.gif(id, 'frame', point);
}
async function world(id: string, body: string, o: unknown): Promise<unknown> { return api.call(id, 'agent', body, o === undefined ? {} : { o }); }
async function point(id: string, value: string): Promise<[number, number]> {
  const xy = position(value); if (xy) return xy;
  const p = await world(id, 'return __ab.point(o)', value) as { x: number; y: number };
  return [p.x, p.y];
}
const forms: Record<string, { min: number; max: number; flags?: Record<string, 'value' | 'boolean'> }> = {
  dialog: { min: 2, max: 3 }, tabs: { min: 0, max: 0 }, open: { min: 0, max: 1, flags: { '--summary': 'value' } }, close: { min: 1, max: 1 },
  go: { min: 2, max: 2, flags: { '--force': 'boolean', '--summary': 'value' } },
  shot: { min: 1, max: 1, flags: { '--region': 'value', '--scale': 'value' } },
  read: { min: 1, max: 1, flags: { '--interactive': 'boolean', '--depth': 'value', '--ref': 'value', '--max-chars': 'value' } },
  text: { min: 1, max: 1, flags: { '--max-chars': 'value' } }, find: { min: 2, max: 2 },
  click: { min: 2, max: 2, flags: { '--right': 'boolean', '--count': 'value', '--mods': 'value', '--summary': 'value' } },
  hover: { min: 2, max: 2, flags: { '--summary': 'value' } }, drag: { min: 3, max: 3, flags: { '--summary': 'value' } }, type: { min: 2, max: 2, flags: { '--summary': 'value' } },
  key: { min: 2, max: 2, flags: { '--repeat': 'value', '--summary': 'value' } }, scroll: { min: 3, max: 3, flags: { '--amount': 'value', '--summary': 'value' } },
  'scroll-to': { min: 2, max: 2, flags: { '--summary': 'value' } }, wait: { min: 1, max: 1 }, fill: { min: 3, max: 3, flags: { '--summary': 'value' } }, js: { min: 2, max: 2, flags: { '--summary': 'value' } },
  console: { min: 1, max: 1, flags: { '--pattern': 'value', '--errors': 'boolean', '--clear': 'boolean', '--limit': 'value' } },
  network: { min: 1, max: 1, flags: { '--url': 'value', '--clear': 'boolean', '--limit': 'value' } },
  upload: { min: 3, max: Infinity, flags: { '--summary': 'value' } }, drop: { min: 3, max: Infinity, flags: { '--summary': 'value' } }, gif: { min: 2, max: 2 },
  viewport: { min: 2, max: 2, flags: { '--color-scheme': 'value' } }, batch: { min: 0, max: 0, flags: { '--json': 'value' } },
};
const manipulations = new Set(['click', 'hover', 'drag', 'type', 'key', 'scroll', 'scroll-to', 'fill', 'js', 'upload', 'drop', 'go']);
/** 페이지 안의 초점을 옮길 수 있는 조작. 페이지에 초점 이벤트를 채우게 알린다(page/agent.ts `drive`). */
const focusing = new Set(['click', 'drag', 'type', 'key', 'fill', 'js', 'upload', 'drop']);
function dialogMessage(dialog: BrowserDialog): string {
  return `경고창이 떴다(${dialog.kind}): "${dialog.message}". browser dialog로 답한다.`;
}
export async function execute(p: Context & { argv: string[] }, nested = false): Promise<Result> {
  let target: string | undefined;
  let interrupted = false;
  let report!: (result: Result) => void;
  const dialogAppeared = new Promise<Result>((resolve) => { report = resolve; });
  const off = onDialog((dialog) => {
    if (dialog.tab !== target) return;
    interrupted = true;
    report(ok(dialogMessage(dialog)));
  });
  // 사용자가 그 탭의 조작을 끊으면 명령은 그 자리에서 실패로 끝난다(spec/02 6.10절). 남은 일의 결과는 버린다.
  let refuse!: (result: Result) => void;
  const cutOff = new Promise<Result>((resolve) => { refuse = resolve; });
  const offCut = onCut((tabId) => {
    if (tabId !== target) return;
    interrupted = true;
    refuse({ exitCode: 1, stdout: '', stderr: `ergane: 사용자가 ${agentTabId(tabId)} 조작을 끊었다.` });
  });
  const activate = (id: string) => { target = id; };
  const ensureActive = () => { if (interrupted) throw new Error('경고창이 떠서 명령을 멈췄다.'); };
  try { return await Promise.race([executeInner(p, nested, activate, ensureActive), dialogAppeared, cutOff]); }
  finally { off(); offCut(); }
}
async function executeInner(p: Context & { argv: string[] }, nested: boolean, activate: (id: string) => void, ensureActive: () => void): Promise<Result> {
  const [name = '', ...args] = p.argv;
  const form = forms[name];
  if (!form || (nested && name === 'batch')) return usage(name || '<동작>');
  const parsed = parse(args, form.flags ?? {});
  if (!parsed || parsed.positional.length < form.min || parsed.positional.length > form.max) return usage(name);
  const a = parsed.positional, o = parsed.options;
  const value = (key: string) => stringOption(o, key);
  const validInt = (key: string, min: number, max: number) => !(key in o) || integer(value(key), min, max) !== undefined;
  const validRef = (s: string) => refPattern.test(s);
  if (!validInt('--depth', 0, 10000) || !validInt('--max-chars', 1, Number.MAX_SAFE_INTEGER) || !validInt('--limit', 1, Number.MAX_SAFE_INTEGER) || !validInt('--repeat', 1, 100) || !validInt('--amount', 1, 10)) return usage(name);
  if (value('--count') && !['2', '3'].includes(value('--count')!)) return usage(name);
  if (value('--mods') && !value('--mods')!.split('+').every((v) => ['cmd', 'shift', 'alt', 'ctrl'].includes(v))) return usage(name);
  if (value('--ref') && !validRef(value('--ref')!)) return usage(name);
  if (['click', 'hover'].includes(name) && !position(a[1]) && !validRef(a[1])) return usage(name);
  if (name === 'drag' && (!position(a[1]) || !position(a[2]))) return usage(name);
  if (name === 'scroll' && (!position(a[1]) || !['up', 'down', 'left', 'right'].includes(a[2]))) return usage(name);
  if (['scroll-to', 'fill', 'upload'].includes(name) && !validRef(a[1])) return usage(name);
  if (name === 'drop' && !position(a[1])) return usage(name);
  if (name === 'gif' && !['start', 'stop', 'clear', 'export'].includes(a[1])) return usage(name);
  if (name === 'viewport' && (!['responsive', 'mobile', 'tablet'].includes(a[1]) && !/^\d+x\d+$/.test(a[1]) || value('--color-scheme') !== undefined && !['light', 'dark', 'system'].includes(value('--color-scheme')!))) return usage(name);
  if (name === 'dialog' && (!['accept', 'dismiss'].includes(a[1]) || (a[1] === 'dismiss' && a.length !== 2))) return usage(name);
  if (name === 'wait' && (!/^\d+(?:\.\d+)?$/.test(a[0]) || Number(a[0]) > 10)) return usage(name);
  let region: [number, number, number, number] | null = null;
  if (value('--region')) { const parts = value('--region')!.split(',').map(Number); if (parts.length !== 4 || parts.some((v) => !Number.isFinite(v)) || parts[2] <= parts[0] || parts[3] <= parts[1]) return usage(name); region = parts as [number, number, number, number]; }
  const scale = value('--scale') === undefined ? null : Number(value('--scale'));
  if (scale !== null && (!Number.isFinite(scale) || scale < 0.1 || scale > 1)) return usage(name);
  if (name === 'console' && value('--pattern') !== undefined) { try { new RegExp(value('--pattern')!); } catch { return usage(name); } }
  try {
    if (name === 'tabs') {
      const lines: string[] = [];
      for (const at of allViews(state)) for (const t of tabsOf(at)) {
        if (t.kind !== 'browser' || (findWorkspace(state, at.path)?.workspaceId !== p.workspaceId && ownerOf(t.id)?.sessionId !== p.sessionId)) continue;
        const data = t.data as BrowserTabData, v = viewportOf(t.id);
        const title = isFileAddress(data.address) ? fileTitle(data.address) : data.title || t.title;
        lines.push(`${agentTabId(t.id)} ${title} — ${data.address}${v.kind === 'size' ? ` (${v.width}x${v.height})` : ''} [${standing(t.id, p.sessionId)}]`);
      }
      return ok(lines.join('\n'));
    }
    if (name === 'open') {
      const w = state.workspaces.find((w) => w.workspaceId === p.workspaceId);
      const place = findSessionTab(p.sessionId);
      if (!w || !place || place.path !== w.path) throw new Error('세션의 워크스페이스 또는 세션 탭이 없다.');
      const address = a[0] ? await resolveAddress(a[0], w.path) : '';
      const id = openAgentTab(w.path, '', p.sessionId); grantOpened(id, p.sessionId); wake(id);
      setSummary(id, p.sessionId, value('--summary'));
      activate(id);
      if (address) { ensureActive(); setTabData(id, { address } satisfies BrowserTabData); awaitFirstPage(id); }
      return ok(agentTabId(id));
    }
    if (name === 'wait') { await new Promise((resolve) => setTimeout(resolve, Number(a[0]) * 1000)); return ok(`${a[0]}초 기다렸다.`); }
    if (name === 'batch') {
      let list: unknown;
      try { list = JSON.parse(value('--json') ?? ''); } catch { return usage(name); }
      if (!Array.isArray(list) || !list.every((x) => Array.isArray(x) && x.every((v) => typeof v === 'string') && x[0] !== 'batch')) return usage(name);
      const output: string[] = [];
      for (const item of list as string[][]) {
        const result = await execute({ ...p, argv: item }, true);
        if (result.stdout) output.push(result.stdout);
        if (result.exitCode) {
          if (result.stderr) output.push(result.stderr);
          try { if (item[1] && !result.stderr.includes('에 경고창이 떠 있다(')) { const target = tab(item[1], p); const place = findTab(state, target)!; const address = (place.tab.data as BrowserTabData).address; if (address) { await ready(target, item[1]); output.push(await screenshot(p, target)); } } } catch { /* 화면을 찍을 수 없는 실패도 그대로 보고한다. */ }
          output.push('앞의 동작은 이미 돌았다. 되풀이하지 않는다.');
          return { exitCode: result.exitCode, stdout: output.join('\n'), stderr: '' };
        }
      }
      return ok(output.join('\n'));
    }
    const id = tab(a[0], p);
    if (name === 'dialog') {
      const dialog = dialogOf(id);
      if (!dialog) throw new Error(`${a[0]}에 떠 있는 경고창이 없다.`);
      try { await answerDialog(dialog.id, a[1] === 'accept', a[1] === 'accept' && a[2] !== undefined ? a[2] : null); }
      catch (error) { if (typeof error === 'object' && error !== null && 'kind' in error && error.kind === 'not-found') throw new Error(`${a[0]}에 떠 있는 경고창이 없다.`); throw error; }
      return ok(a[1] === 'dismiss' ? '경고창을 취소했다.' : dialog.kind === 'prompt' && a[2] !== undefined ? `경고창에 ${JSON.stringify(a[2])}로 답했다.` : '경고창에 확인으로 답했다.');
    }
    if (name === 'close') { setSummary(id, p.sessionId, undefined); closeTab(id); recording.delete(id); return ok(`${a[0]} 탭을 닫았다.`); }
    const existingDialog = dialogOf(id);
    if (existingDialog) throw new Error(`${a[0]}에 경고창이 떠 있다(${existingDialog.kind}): "${existingDialog.message}". browser dialog로 답한다.`);
    activate(id);
    if (manipulations.has(name)) setSummary(id, p.sessionId, value('--summary'));
    const place = findTab(state, id)!;
    const address = (place.tab.data as BrowserTabData).address;
    wake(id);
    // 되살린 뒤 아직 보지 않은 탭은 지금 처음 열린다.
    if (address && !isOpened(id) && !opening.has(id)) awaitFirstPage(id);
    if (name === 'go' && a[1] !== 'back' && a[1] !== 'forward') {
      const destination = await resolveAddress(a[1], place.path);
      ensureActive();
      if (!address) {
        setTabData(id, { address: destination } satisfies BrowserTabData);
        await ready(id, a[0]);
        await frame(id);
        return ok(`${a[1]}로 이동했다.`);
      }
      await ready(id, a[0]);
      ensureActive();
      if (destination === address) return ok(`${a[1]}로 이동했다.`);
      if (isFileAddress(destination) || isFileAddress(address)) {
        markReplacing(id);
        setTabData(id, { address: destination } satisfies BrowserTabData);
        await ready(id, a[0]);
        await frame(id);
        return ok(`${a[1]}로 이동했다.`);
      }
      const before = await api.state(id);
      const url = await reach(deviceOf(place.path), destination);
      await arrive(id, before.url, () => api.navigate(id, url));
      await frame(id);
      return ok(`${a[1]}로 이동했다.`);
    }
    if (!address) throw new Error(`${a[0]} 탭에 열린 페이지가 없다. browser go로 주소를 연다.`);
    await ready(id, a[0]);
    ensureActive();
    if (name === 'go') {
      const before = await api.state(id);
      ensureActive();
      const canMove = a[1] === 'back' ? before.canGoBack : before.canGoForward;
      if (canMove) await arrive(id, before.url, () => api.history(id, a[1] === 'back' ? -1 : 1));
      await frame(id); return ok(a[1] === 'back' ? '뒤로 갔다.' : '앞으로 갔다.');
    }
    ensureActive();
    if (focusing.has(name)) { await world(id, 'return __ab.drive()', undefined); ensureActive(); }
    if (name === 'shot') return ok(await screenshot(p, id, region, scale));
    if (name === 'read') return ok(String(await world(id, 'return __ab.read(o)', { ...(o['--interactive'] ? { filter: 'interactive' } : {}), ...(value('--depth') ? { depth: Number(value('--depth')) } : {}), ...(value('--ref') ? { ref: value('--ref') } : {}), ...(value('--max-chars') ? { maxChars: Number(value('--max-chars')) } : {}) })));
    if (name === 'text') return ok(String(await world(id, value('--max-chars') ? 'return __ab.text(o)' : 'return __ab.text()', value('--max-chars') ? Number(value('--max-chars')) : undefined)));
    if (name === 'find') return ok(String(await world(id, 'return __ab.find(o)', a[1])));
    if (name === 'scroll-to') { await world(id, 'return __ab.scrollTo(o)', a[1]); return ok(`${a[1]}로 스크롤했다.`); }
    if (name === 'fill') { await moveCursor(id, ...(await point(id, a[1]))); ensureActive(); const result = await world(id, 'return __ab.fill(o.ref, o.value)', { ref: a[1], value: a[2] === 'true' ? true : a[2] === 'false' ? false : a[2] }); await frame(id); return ok(String(result)); }
    if (name === 'upload' || name === 'drop') { const files = await api.readFiles(await filePaths(a.slice(2), p), deviceOfSession(p.sessionId)); ensureActive(); const result = name === 'upload' ? await world(id, 'return __ab.setFiles(o.ref, o.files)', { ref: a[1], files }) : await world(id, 'return __ab.dropFiles(o.x, o.y, o.files)', { x: position(a[1])![0], y: position(a[1])![1], files }); return ok(String(result)); }
    if (name === 'click' || name === 'hover') { const [x, y] = await point(id, a[1]); await moveCursor(id, x, y); ensureActive(); if (name === 'click') pressCursor(id); if (name === 'click') await api.input(id, { kind: 'click', x, y, button: o['--right'] ? 'right' : 'left', count: Number(value('--count') ?? 1) as 1 | 2 | 3, mods: value('--mods')?.split('+') ?? [] }); else await api.input(id, { kind: 'move', x, y }); await frame(id, name === 'click' ? [x, y] : null); return ok(name === 'click' ? `${a[1]}${particle(a[1])} 눌렀다.` : `${a[1]}에 마우스를 올렸다.`); }
    if (name === 'drag') { const [x0, y0] = position(a[1])!, [x1, y1] = position(a[2])!; await moveCursor(id, x0, y0); ensureActive(); pressCursor(id); void moveCursor(id, x1, y1); await api.input(id, { kind: 'drag', x0, y0, x1, y1 }); await frame(id); return ok(`${a[1]}에서 ${a[2]}로 끌었다.`); }
    if (name === 'type') { await api.input(id, { kind: 'text', text: a[1] }); await frame(id); return ok(`${JSON.stringify(a[1])}${particle(a[1])} 입력했다.`); }
    if (name === 'key') { const chords = a[1].trim().split(/\s+/); if (!a[1].trim()) return usage(name); for (let i = 0; i < Number(value('--repeat') ?? 1); i++) for (const chord of chords) { await api.input(id, { kind: 'key', chord }); ensureActive(); } await frame(id); return ok(`${JSON.stringify(a[1])} 키를 눌렀다.`); }
    if (name === 'scroll') { const [x, y] = position(a[1])!, n = Number(value('--amount') ?? 3); await moveCursor(id, x, y); ensureActive(); await api.input(id, { kind: 'scroll', x, y, dx: a[2] === 'left' ? -n : a[2] === 'right' ? n : 0, dy: a[2] === 'up' ? -n : a[2] === 'down' ? n : 0 }); await frame(id); return ok(`${a[2]} 방향으로 스크롤했다.`); }
    if (name === 'js') { const result = await api.call(id, 'page', `const result = await (async () => {\n${scriptBody(a[1])}\n})(); return { isUndefined: result === undefined, value: result === undefined ? null : result };`, {}) as { isUndefined: boolean; value: unknown }; return ok(result.isUndefined ? 'undefined' : typeof result.value === 'string' ? result.value : JSON.stringify(result.value, null, 2)); }
    if (name === 'console' || name === 'network') { const records = recordsOf(id); const result = name === 'console' ? formatConsole(records.filter((r) => r.kind === 'console'), { pattern: value('--pattern'), errors: !!o['--errors'], limit: Number(value('--limit') ?? 100) }) : formatNetwork(records.filter((r) => r.kind === 'net'), { url: value('--url'), limit: Number(value('--limit') ?? 100) }); if (o['--clear']) resetRecords(id); return ok(result); }
    if (name === 'gif') { const action = a[1] as 'start' | 'stop' | 'export' | 'clear'; const data = await api.gif(id, action, null); if (action === 'start') recording.add(id); if (action === 'stop' || action === 'clear') recording.delete(id); if (action === 'export') { if (data === null) throw new Error('GIF 데이터가 없다.'); return ok(`GIF: ${await save(p, attachmentName(id, 'gif'), data)}`); } return ok(action === 'start' ? '녹화를 시작했다.' : action === 'stop' ? '녹화를 멈췄다.' : '녹화를 비웠다.'); }
    if (name === 'viewport') { const sizes: Record<string, string> = { mobile: '390x844', tablet: '768x1024' }; const size = (sizes[a[1]] ?? a[1]).split('x').map(Number); if (a[1] !== 'responsive' && (!size[0] || !size[1] || !Number.isSafeInteger(size[0]) || !Number.isSafeInteger(size[1]))) return usage(name); await setViewport(id, a[1] === 'responsive' ? { kind: 'responsive' } : presetViewport(size[0], size[1]), value('--color-scheme') as ColorScheme | undefined); return ok(`뷰포트를 ${a[1]}로 바꿨다.`); }
    return usage(name);
  } catch (error) { const message = rawMessage(error); return { exitCode: 1, stdout: '', stderr: `ergane: ${message.replace(/^스크립트 오류: (?:Error: )?/, '')}` }; }
}
