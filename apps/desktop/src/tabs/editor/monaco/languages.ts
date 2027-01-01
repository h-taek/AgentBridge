import { nameOf } from '../../../core/ref';
// 파일 이름 → 문법 색. VS Code의 문법(TextMate, @shikijs/langs)과 Dark+ 색(Dark Modern이 쓰는 색)을 그대로 쓴다. 문법은 언어마다 따로 불러온다.
// 정규식은 자바스크립트 엔진으로 돌린다 — 앱의 CSP가 WebAssembly를 막는다.
import { createJavaScriptRegexEngine } from '@shikijs/engine-javascript';
import { createShikiPrimitiveAsync, type LanguageRegistration, type ShikiPrimitive } from '@shikijs/primitive';
import darkPlus from '@shikijs/themes/dark-plus';
import type * as Monaco from 'monaco-editor/editor/editor.api.js';
import { simpleGrammar, type SimpleName } from './simple';

/** 색이 없는 글자의 색(theme.css --fg). */
export const FOREGROUND = '#dadada';

type Loader = () => Promise<{ default: LanguageRegistration[] }>;

/** 줄 주석과 묶음 주석의 표시(⌘/ · ⌥⇧A). */
type Comments = { line?: string; block?: [string, string] };
const C: Comments = { line: '//', block: ['/*', '*/'] };
const HASH: Comments = { line: '#' };
const DASH: Comments = { line: '--', block: ['/*', '*/'] };
const MARKUP: Comments = { block: ['<!--', '-->'] };
const LISP: Comments = { line: ';' };
const PERCENT: Comments = { line: '%' };
const ML: Comments = { block: ['(*', '*)'] };

interface Language {
  /** 파일 이름의 확장자(소문자로 견준다). */
  ext: string;
  /** 확장자로 못 고르는 이름. 확장자보다 먼저 본다. */
  name?: RegExp;
  comments?: Comments;
  load: Loader;
}

const simple = (name: SimpleName): Loader => async () => ({ default: [simpleGrammar(name)] });

// 열쇠는 문법의 이름이다(@shikijs/langs의 name, 우리 문법은 simple.ts의 이름).
const LANGUAGES: Record<string, Language> = {
  // ─── 이름으로 고르는 것(VS Code가 붙이는 언어) ───
  ini: { ext: 'properties ini in conf cfg', name: /^\.(editorconfig|npmrc|yarnrc|gitattributes|gitconfig|gitmodules)$|^\.env(\..+)?$/, comments: HASH, load: () => import('@shikijs/langs/ini') },
  shellscript: { ext: 'sh ksh bash', name: /^\.(zshrc|zshenv|zprofile|bashrc|bash_profile|profile)$|^PKGBUILD$/, comments: HASH, load: () => import('@shikijs/langs/shellscript') },
  toml: { ext: 'toml', name: /^Cargo\.lock$/, comments: HASH, load: () => import('@shikijs/langs/toml') },
  jsonc: { ext: 'jsonc code-workspace', name: /^\.(prettierrc|eslintrc|babelrc|swcrc)$/, comments: C, load: () => import('@shikijs/langs/jsonc') },
  cmake: { ext: 'cmake', name: /^CMakeLists\.txt$|\.cmake\.in$/, comments: HASH, load: () => import('@shikijs/langs/cmake') },
  docker: { ext: 'dockerfile', name: /^Dockerfile$/, comments: HASH, load: () => import('@shikijs/langs/docker') },

  // ─── 확장자로 고르는 것 ───
  apl: { ext: 'dyalog apl', comments: { line: '⍝' }, load: () => import('@shikijs/langs/apl') },
  asm: { ext: 's z80', comments: LISP, load: () => import('@shikijs/langs/asm') },
  c: { ext: 'c h ino', comments: C, load: () => import('@shikijs/langs/c') },
  clojure: { ext: 'clj cljc cljx cljs edn', comments: LISP, load: () => import('@shikijs/langs/clojure') },
  cobol: { ext: 'cob cpy', load: () => import('@shikijs/langs/cobol') },
  coffee: { ext: 'coffee ls', comments: HASH, load: () => import('@shikijs/langs/coffee') },
  'common-lisp': { ext: 'cl lisp el', comments: LISP, load: () => import('@shikijs/langs/common-lisp') },
  cpp: { ext: 'cpp c++ cc cxx hpp h++ hh hxx', comments: C, load: () => import('@shikijs/langs/cpp') },
  crystal: { ext: 'cr', comments: HASH, load: () => import('@shikijs/langs/crystal') },
  csharp: { ext: 'cs', comments: C, load: () => import('@shikijs/langs/csharp') },
  css: { ext: 'css gss', comments: { block: ['/*', '*/'] }, load: () => import('@shikijs/langs/css') },
  cypher: { ext: 'cyp cypher', comments: C, load: () => import('@shikijs/langs/cypher') },
  d: { ext: 'd', comments: C, load: () => import('@shikijs/langs/d') },
  dart: { ext: 'dart', comments: C, load: () => import('@shikijs/langs/dart') },
  diff: { ext: 'diff patch', load: () => import('@shikijs/langs/diff') },
  elm: { ext: 'elm', comments: { line: '--', block: ['{-', '-}'] }, load: () => import('@shikijs/langs/elm') },
  erlang: { ext: 'erl', comments: PERCENT, load: () => import('@shikijs/langs/erlang') },
  'fortran-fixed-form': { ext: 'f for f77', comments: { line: '!' }, load: () => import('@shikijs/langs/fortran-fixed-form') },
  'fortran-free-form': { ext: 'f90 f95', comments: { line: '!' }, load: () => import('@shikijs/langs/fortran-free-form') },
  fsharp: { ext: 'fs', comments: { line: '//', block: ['(*', '*)'] }, load: () => import('@shikijs/langs/fsharp') },
  gherkin: { ext: 'feature', comments: HASH, load: () => import('@shikijs/langs/gherkin') },
  go: { ext: 'go', comments: C, load: () => import('@shikijs/langs/go') },
  groovy: { ext: 'groovy gradle', name: /^Jenkinsfile$/, comments: C, load: () => import('@shikijs/langs/groovy') },
  handlebars: { ext: 'handlebars hbs', comments: { block: ['{{!--', '--}}'] }, load: () => import('@shikijs/langs/handlebars') },
  haskell: { ext: 'hs', comments: { line: '--', block: ['{-', '-}'] }, load: () => import('@shikijs/langs/haskell') },
  haxe: { ext: 'hx', comments: C, load: () => import('@shikijs/langs/haxe') },
  html: { ext: 'html htm', comments: MARKUP, load: () => import('@shikijs/langs/html') },
  hxml: { ext: 'hxml', comments: HASH, load: () => import('@shikijs/langs/hxml') },
  java: { ext: 'java', comments: C, load: () => import('@shikijs/langs/java') },
  javascript: { ext: 'js mjs cjs', comments: C, load: () => import('@shikijs/langs/javascript') },
  jinja: { ext: 'j2 jinja jinja2', comments: { block: ['{#', '#}'] }, load: () => import('@shikijs/langs/jinja') },
  json: { ext: 'json map jsonl ndjson jsonld', load: () => import('@shikijs/langs/json') },
  jsx: { ext: 'jsx', comments: C, load: () => import('@shikijs/langs/jsx') },
  julia: { ext: 'jl', comments: HASH, load: () => import('@shikijs/langs/julia') },
  kotlin: { ext: 'kt kts', comments: C, load: () => import('@shikijs/langs/kotlin') },
  latex: { ext: 'text ltx tex', comments: PERCENT, load: () => import('@shikijs/langs/latex') },
  less: { ext: 'less', comments: C, load: () => import('@shikijs/langs/less') },
  liquid: { ext: 'liquid', load: () => import('@shikijs/langs/liquid') },
  lua: { ext: 'lua', comments: { line: '--', block: ['--[[', ']]'] }, load: () => import('@shikijs/langs/lua') },
  markdown: { ext: 'md markdown mkd', comments: MARKUP, load: () => import('@shikijs/langs/markdown') },
  nginx: { ext: '', name: /nginx.*\.conf$/i, comments: HASH, load: () => import('@shikijs/langs/nginx') },
  nsis: { ext: 'nsh nsi', comments: LISP, load: () => import('@shikijs/langs/nsis') },
  'objective-c': { ext: 'm', comments: C, load: () => import('@shikijs/langs/objective-c') },
  'objective-cpp': { ext: 'mm', comments: C, load: () => import('@shikijs/langs/objective-cpp') },
  ocaml: { ext: 'ml mli mll mly sml sig fun smackspec', comments: ML, load: () => import('@shikijs/langs/ocaml') },
  pascal: { ext: 'p pas', comments: { line: '//', block: ['{', '}'] }, load: () => import('@shikijs/langs/pascal') },
  perl: { ext: 'pl pm', comments: HASH, load: () => import('@shikijs/langs/perl') },
  php: { ext: 'php php3 php4 php5 php7 phtml', comments: C, load: () => import('@shikijs/langs/php') },
  plsql: { ext: 'pls', comments: DASH, load: () => import('@shikijs/langs/plsql') },
  powershell: { ext: 'ps1 psd1 psm1', comments: { line: '#', block: ['<#', '#>'] }, load: () => import('@shikijs/langs/powershell') },
  proto: { ext: 'proto', comments: C, load: () => import('@shikijs/langs/proto') },
  pug: { ext: 'pug jade', comments: { line: '//-' }, load: () => import('@shikijs/langs/pug') },
  puppet: { ext: 'pp', comments: HASH, load: () => import('@shikijs/langs/puppet') },
  python: { ext: 'build bzl py pyw pyx pxd pxi', name: /^(BUCK|BUILD)$/, comments: HASH, load: () => import('@shikijs/langs/python') },
  r: { ext: 'r', comments: HASH, load: () => import('@shikijs/langs/r') },
  ruby: { ext: 'rb', name: /^(Gemfile|Rakefile)$/, comments: HASH, load: () => import('@shikijs/langs/ruby') },
  rust: { ext: 'rs', comments: C, load: () => import('@shikijs/langs/rust') },
  sas: { ext: 'sas', comments: { block: ['/*', '*/'] }, load: () => import('@shikijs/langs/sas') },
  sass: { ext: 'sass', comments: C, load: () => import('@shikijs/langs/sass') },
  scala: { ext: 'scala', comments: C, load: () => import('@shikijs/langs/scala') },
  scheme: { ext: 'scm ss', comments: LISP, load: () => import('@shikijs/langs/scheme') },
  scss: { ext: 'scss', comments: C, load: () => import('@shikijs/langs/scss') },
  smalltalk: { ext: 'st', comments: { block: ['"', '"'] }, load: () => import('@shikijs/langs/smalltalk') },
  sparql: { ext: 'rq sparql', comments: HASH, load: () => import('@shikijs/langs/sparql') },
  sql: { ext: 'sql cql', comments: DASH, load: () => import('@shikijs/langs/sql') },
  stylus: { ext: 'styl', comments: C, load: () => import('@shikijs/langs/stylus') },
  swift: { ext: 'swift', comments: C, load: () => import('@shikijs/langs/swift') },
  'system-verilog': { ext: 'v sv svh', comments: C, load: () => import('@shikijs/langs/system-verilog') },
  tcl: { ext: 'tcl', comments: HASH, load: () => import('@shikijs/langs/tcl') },
  tsx: { ext: 'tsx', comments: C, load: () => import('@shikijs/langs/tsx') },
  turtle: { ext: 'ttl nt nq', comments: HASH, load: () => import('@shikijs/langs/turtle') },
  typescript: { ext: 'ts mts cts', comments: C, load: () => import('@shikijs/langs/typescript') },
  vb: { ext: 'vb vbs', comments: { line: "'" }, load: () => import('@shikijs/langs/vb') },
  vhdl: { ext: 'vhd vhdl', comments: { line: '--' }, load: () => import('@shikijs/langs/vhdl') },
  vue: { ext: 'vue', comments: MARKUP, load: () => import('@shikijs/langs/vue') },
  wasm: { ext: 'wat wast', comments: { line: ';;', block: ['(;', ';)'] }, load: () => import('@shikijs/langs/wasm') },
  wolfram: { ext: 'nb wl wls', comments: ML, load: () => import('@shikijs/langs/wolfram') },
  xml: { ext: 'xml xsl xsd svg plist dtd', comments: MARKUP, load: () => import('@shikijs/langs/xml') },
  yaml: { ext: 'yaml yml', comments: HASH, load: () => import('@shikijs/langs/yaml') },

  // ─── VS Code 문법이 없는 것(simple.ts) ───
  ignore: { ext: '', name: /^\.[\w.-]*ignore$/, comments: HASH, load: simple('ignore') },
  asn1: { ext: 'asn asn1', comments: { line: '--' }, load: simple('asn1') },
  brainfuck: { ext: 'b bf', load: simple('brainfuck') },
  dylan: { ext: 'dylan dyl intr', comments: C, load: simple('dylan') },
  ecl: { ext: 'ecl', comments: C, load: simple('ecl') },
  eiffel: { ext: 'e', comments: { line: '--' }, load: simple('eiffel') },
  factor: { ext: 'factor', comments: { line: '!' }, load: simple('factor') },
  forth: { ext: 'forth fth 4th', comments: { line: '\\' }, load: simple('forth') },
  idl: { ext: 'pro', comments: LISP, load: simple('idl') },
  mail: { ext: 'mbox asc pgp sig', load: simple('mail') },
  mirc: { ext: 'mrc', comments: LISP, load: simple('mirc') },
  modelica: { ext: 'mo', comments: C, load: simple('modelica') },
  mscgen: { ext: 'mscgen mscin msc xu msgenny', comments: HASH, load: simple('mscgen') },
  mumps: { ext: 'mps', comments: LISP, load: simple('mumps') },
  oz: { ext: 'oz', comments: PERCENT, load: simple('oz') },
  pig: { ext: 'pig', comments: DASH, load: simple('pig') },
  q: { ext: 'q', comments: { line: '/' }, load: simple('q') },
  rpmspec: { ext: 'spec', comments: HASH, load: simple('rpmspec') },
  sieve: { ext: 'siv sieve', comments: { line: '#', block: ['/*', '*/'] }, load: simple('sieve') },
  squirrel: { ext: 'nut', comments: C, load: simple('squirrel') },
  textile: { ext: 'textile', load: simple('textile') },
  troff: { ext: '1 2 3 4 5 6 7 8 9', comments: { line: '.\\"' }, load: simple('troff') },
  ttcn: { ext: 'ttcn ttcn3 ttcnpp', comments: C, load: simple('ttcn') },
  velocity: { ext: 'vtl', comments: { line: '##', block: ['#*', '*#'] }, load: simple('velocity') },
  webidl: { ext: 'webidl', comments: C, load: simple('webidl') },
  xquery: { ext: 'xy xquery xq xqm xqy', comments: { block: ['(:', ':)'] }, load: simple('xquery') },
  yacas: { ext: 'ys', comments: C, load: simple('yacas') },
};

const byExtension = new Map(Object.entries(LANGUAGES).flatMap(([id, l]) => l.ext.split(' ').filter(Boolean).map((ext) => [ext, id] as const)));

/** 파일 이름으로 언어를 고른다. 모르는 이름이면 null. */
export function languageOf(path: string): string | null {
  const name = nameOf(path);
  const ext = /\.([^.]+)$/.exec(name)?.[1].toLowerCase();
  if (ext === 'csv' || ext === 'tsv') return ext;
  for (const [id, l] of Object.entries(LANGUAGES)) if (l.name?.test(name)) return id;
  return (ext && byExtension.get(ext)) || null;
}

/** 접고 펴는 JSON 파일인가(spec/02 6.3절). 한 줄이 한 행인 JSONL · NDJSON은 아니다. */
export function foldsJson(path: string): boolean {
  const id = languageOf(path);
  return (id === 'json' || id === 'jsonc') && !/\.(jsonl|ndjson)$/i.test(path);
}

// ─── 색 넣기 ───

/** 문법마다 이 시간을 넘긴 줄은 나머지를 색 없이 둔다. */
const LINE_MS = 200;

let engine: Promise<{ shiki: ShikiPrimitive; colors: string[] }> | undefined;

const start = () =>
  (engine ??= (async () => {
    // 색이 없는 글자는 앱의 글자색이다.
    const theme = { ...darkPlus, colors: { ...darkPlus.colors, 'editor.foreground': FOREGROUND } };
    const shiki = await createShikiPrimitiveAsync({ themes: [theme], langs: [], engine: createJavaScriptRegexEngine({ forgiving: true }) });
    return { shiki, colors: shiki.setTheme('dark-plus').colorMap };
  })());

type Provider = Monaco.languages.EncodedTokensProvider;

// CSV·TSV 열 색(Rainbow CSV처럼 열 번호를 돌려 쓴다). Dark+ 색 가운데 여섯 개를 고르고, 이웃한 열이 겹치지 않게 순서를 맞춘다.
const COLUMN_COLORS = ['#569cd6', '#ce9178', '#c586c0', '#b5cea8', '#dcdcaa', '#d16969'];

/** 줄 끝의 상태: 따옴표 칸이 다음 줄로 이어지면 그 열 번호, 아니면 -1. */
class Column implements Monaco.languages.IState {
  constructor(readonly quoted: number) {}
  clone = () => this;
  equals = (other: Monaco.languages.IState) => (other as Column).quoted === this.quoted;
}

/** 한 줄을 열마다 나눈다: [시작 글자, 열 번호(구분자는 -1)]. 따옴표(quotes) 칸 안의 구분자와 줄바꿈은 같은 열이다. */
export function splitColumns(line: string, delim: string, quotes: boolean, open = -1): { parts: [number, number][]; open: number } {
  const parts: [number, number][] = [];
  let col = Math.max(0, open);
  let at = 0;
  let quoted = open >= 0;
  while (at < line.length) {
    const cell = at;
    if (!quoted && quotes && line[at] === '"') {
      quoted = true;
      at++;
    }
    while (quoted && at < line.length) {
      const close = line.indexOf('"', at);
      if (close < 0) at = line.length;
      else if (line[close + 1] === '"') at = close + 2;
      else {
        at = close + 1;
        quoted = false;
      }
    }
    if (quoted) {
      parts.push([cell, col]);
      return { parts, open: col };
    }
    const end = line.indexOf(delim, at);
    at = end < 0 ? line.length : end;
    if (at > cell) parts.push([cell, col]);
    if (end >= 0) {
      parts.push([at, -1]);
      at += delim.length;
      col++;
    }
  }
  return { parts, open: quoted ? col : -1 };
}

/** Monaco의 토큰 하나: 글자색 번호만 담는다(언어 번호는 Monaco가 채운다). */
const paint = (color: number) => (color << 15) >>> 0;

function columns(delim: string, quotes: boolean, colors: string[]): Provider {
  const palette = COLUMN_COLORS.map((c) => paint(Math.max(1, colors.findIndex((x) => x?.toLowerCase() === c))));
  return {
    getInitialState: () => new Column(-1),
    tokenizeEncoded(line, state) {
      const { parts, open } = splitColumns(line, delim, quotes, (state as Column).quoted);
      const tokens = new Uint32Array(parts.length * 2);
      parts.forEach(([from, col], i) => {
        tokens[i * 2] = from;
        tokens[i * 2 + 1] = col < 0 ? paint(1) : palette[col % palette.length];
      });
      return { tokens, endState: new Column(open) };
    },
  };
}

function grammar(shiki: ShikiPrimitive, id: string): Provider {
  const rules = shiki.getLanguage(id);
  // 문법을 처음 쓸 때는 정규식을 만드느라 시간을 넘길 수 있다. 만든 것은 남으므로 문법마다 이만큼 다시 한다.
  let warmups = 10;
  return {
    getInitialState: () => INITIAL as unknown as Monaco.languages.IState,
    tokenizeEncoded(line, state) {
      let r = rules.tokenizeLine2(line, state as never, LINE_MS);
      while (r.stoppedEarly && warmups-- > 0) r = rules.tokenizeLine2(line, state as never, LINE_MS);
      return { tokens: r.tokens, endState: (r.stoppedEarly ? state : r.ruleStack) as unknown as Monaco.languages.IState };
    },
  };
}

const ready = new Map<string, Promise<void>>();
/** `INITIAL`은 vscode-textmate의 첫 상태다(형 밖). */
let INITIAL: unknown;

/** 언어를 Monaco에 얹는다. 언어마다 한 번이다. */
function register(monaco: typeof Monaco, id: string): Promise<void> {
  let done = ready.get(id);
  if (!done) {
    done = (async () => {
      const [{ shiki, colors }, textmate] = await Promise.all([start(), import('@shikijs/primitive/textmate')]);
      INITIAL ??= textmate.INITIAL;
      const l = LANGUAGES[id];
      if (l) shiki.loadLanguageSync((await l.load()).default);
      monaco.languages.setColorMap(colors);
      monaco.languages.register({ id });
      monaco.languages.setTokensProvider(id, l ? grammar(shiki, id) : columns(id === 'csv' ? ',' : '\t', id === 'csv', colors));
      monaco.languages.setLanguageConfiguration(id, configuration(id, l?.comments));
    })();
    ready.set(id, done);
    done.catch(() => ready.delete(id));
  }
  return done;
}

/** 주석 넣기와 Enter의 들여쓰기. */
function configuration(id: string, comments?: Comments): Monaco.languages.LanguageConfiguration {
  const indentAfter: Record<string, RegExp> = { python: /:\s*(#.*)?$/, yaml: /(^|\s|-)[^#]*:\s*([|>][+-]?)?\s*$/ };
  return {
    ...(comments && { comments: { lineComment: comments.line, blockComment: comments.block } }),
    brackets: [
      ['{', '}'],
      ['[', ']'],
      ['(', ')'],
    ],
    ...(indentAfter[id] && { onEnterRules: [{ beforeText: indentAfter[id], action: { indentAction: 1 /* IndentAction.Indent */ } }] }),
  };
}

/** 문서에 파일 이름에 맞는 색을 건다. 기다리는 동안 이름이 바뀌었으면(`still`이 거짓) 걸지 않는다. */
export async function applyLanguage(monaco: typeof Monaco, model: Monaco.editor.ITextModel, path: string, still: () => boolean = () => true): Promise<void> {
  const id = languageOf(path);
  // 문법을 못 불러와도 글은 보여야 한다.
  const ok = id !== null && (await register(monaco, id).then(() => true, () => false));
  if (!model.isDisposed() && still()) monaco.editor.setModelLanguage(model, ok ? id : 'plaintext');
}
