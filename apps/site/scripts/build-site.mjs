// 소개 페이지, 브랜드 페이지, 문서 27쪽(영/한), 에이전트 마크다운, sitemap.xml, robots.txt, 검색 색인을 정적으로 빌드한다:
// node apps/site/scripts/build-site.mjs (저장소 루트에서)
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';

const SITE_DIR = path.resolve(new URL('..', import.meta.url).pathname);
const ROOT = path.resolve(SITE_DIR, '../..');
const SRC = path.join(SITE_DIR, 'src');
const PUB = path.join(SITE_DIR, 'public');
const ASSETS = path.join(PUB, 'assets');
const ORIGIN = 'https://ergane.work';
const REPO = 'https://github.com/h-taek/Ergane';
const VERSION = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8')).version;
const ANALYTICS = '<!-- Cloudflare Web Analytics --><script type="module" src="https://static.cloudflareinsights.com/beacon.min.js" data-cf-beacon=\'{"token": "f6b2aa0abe4849d3be8090128d34ba5f"}\'></script><!-- End Cloudflare Web Analytics -->';

const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const write = (rel, content) => {
  const full = path.join(PUB, rel);
  fs.mkdirSync(path.dirname(full), { recursive: true });
  fs.writeFileSync(full, content);
};

// 1. src/의 JS·CSS를 esbuild로 압축해 public/assets/에 넣는다.
const esbDir = fs.readdirSync(path.join(ROOT, 'node_modules/.pnpm')).filter((d) => d.startsWith('esbuild@')).sort().at(-1);
const esb = path.join(ROOT, 'node_modules/.pnpm', esbDir, 'node_modules/esbuild/bin/esbuild');
for (const f of fs.readdirSync(SRC)) {
  if (!f.endsWith('.js') && !f.endsWith('.css')) continue;
  execFileSync(esb, [path.join(SRC, f), '--minify', '--target=safari16', `--outfile=${path.join(ASSETS, f)}`], { stdio: 'inherit' });
}

// 2. scenes.js에서 시연 제목과 설명(HERO, TOUR, CARDS)을 한 번만 읽는다.
function loadScenesCopy(lang) {
  const ctx = {
    URLSearchParams,
    location: { search: `?lang=${lang}` },
    navigator: { language: lang },
    document: { documentElement: { lang } },
    matchMedia: () => ({ matches: false }),
    innerWidth: 1440,
    ICONS: {},
  };
  vm.createContext(ctx);
  const code = fs.readFileSync(path.join(SRC, 'scenes.js'), 'utf8');
  vm.runInContext(`${code}\nthis.__OUT = { HERO: HERO.map(s => s.name), TOUR: TOUR.map(s => ({ name: s.name, text: s.text })), CARDS: CARDS.map(s => ({ name: s.name, text: s.text })) };`, ctx);
  return ctx.__OUT;
}
const SCENE_COPY = { en: loadScenesCopy('en'), ko: loadScenesCopy('ko') };

// 3. Docs 마크다운 원본(content/{en,ko}.md)을 읽고 검증한다.
const DOCS = {};
for (const l of ['en', 'ko']) {
  DOCS[l] = fs.readFileSync(path.join(SITE_DIR, `content/${l}.md`), 'utf8').split(/^=== /m).slice(1).map((s) => {
    const n = s.indexOf('\n');
    const [id, group, title] = s.slice(0, n).split(' | ');
    const [lead, ...rest] = s.slice(n + 1).trim().split('\n\n');
    return { id: id.trim(), group: group.trim(), title: title.trim(), lead: lead.trim(), body: rest.join('\n\n') };
  });
}
const ids = (l) => DOCS[l].map((p) => p.id);
const bad = [];
if (ids('en').join() !== ids('ko').join()) bad.push('두 언어의 쪽 순서가 다르다');
DOCS.en.forEach((p, i) => {
  const f = (s) => (s.match(/^(## |### |> |@demo.*|\d+\. |- |\||```)/gm) ?? []).join();
  if (f(p.body) !== f(DOCS.ko[i].body)) bad.push(`${p.id}: 두 언어의 구조가 다르다`);
});
for (const l of ['en', 'ko']) {
  for (const p of DOCS[l]) {
    for (const [, to] of p.body.matchAll(/\]\(#\/([a-z0-9-]+)(?:\/\d+)?\)/g)) {
      if (!ids(l).includes(to)) bad.push(`${l}/${p.id}: 없는 쪽 ${to}`);
    }
  }
}
if (bad.length) { console.error(bad.join('\n')); process.exit(1); }
const VALID_IDS = ids('en');

const plain = (s) => s
  .replace(/^@demo.*$/gm, '')
  .replace(/^\|[-|]+\|$/gm, '')
  .replace(/^```.*$/gm, '')
  .replace(/^> \w+: /gm, '')
  .replace(/^### /gm, '')
  .replace(/^\d+\. |^- /gm, '')
  .replace(/\[\[(.+?)\]\]/g, '$1')
  .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
  .replace(/\*\*|`/g, '')
  .replace(/\s*\|\s*/g, ' ')
  .replace(/\s+/g, ' ')
  .trim();

const metaDesc = (s) => {
  const t = plain(s);
  return t.length <= 160 ? t : `${t.slice(0, 157).replace(/\s+\S*$/, '')}…`;
};

const svg = (d) => `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${d}</svg>`;
const COPY_SVG = svg('<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V6a2 2 0 0 1 2-2h8"/>');
const LENS_SVG = svg('<circle cx="11" cy="11" r="6.5"/><path d="M16 16l4 4"/>');
const BARS_SVG = svg('<path d="M4 7h16M4 12h16M4 17h16"/>');

function inline(s, docBase) {
  const keep = [];
  const hold = (h) => `\u0001${keep.push(h) - 1}\u0002`;
  return esc(s)
    .replace(/\[\[(.+?)\]\]/g, (_, k) => hold(`<kbd>${k}</kbd>`))
    .replace(/`([^`]+)`/g, (_, c) => hold(`<code>${c}</code>`))
    .replace(/\[([^\]]+)\]\(([^)]+)\)/g, (_, text, href) => {
      const m = href.match(/^#\/([a-z0-9-]+)(?:\/(\d+))?$/);
      const url = m ? `${docBase}${m[1]}/${m[2] ? `#s${m[2]}` : ''}` : href;
      return `<a href="${url}">${text}</a>`;
    })
    .replace(/\*\*(.+?)\*\*/g, '<b>$1</b>')
    .replace(/\u0001(\d+)\u0002/g, (_, i) => keep[i]);
}

function renderDocBody(p, lang) {
  const docBase = lang === 'ko' ? '/ko/docs/' : '/docs/';
  const L = (en, ko) => (lang === 'ko' ? ko : en);
  let n = 0;
  const out = [];
  const lines = p.body.split('\n');
  for (let i = 0; i < lines.length; i++) {
    const l = lines[i];
    const run = (re) => { const r = []; while (i < lines.length && re.test(lines[i])) r.push(lines[i++]); i--; return r; };
    if (!l.trim()) continue;
    if (l.startsWith('## ')) {
      n++;
      out.push(`<h2 id="s${n}"><a href="#s${n}">${inline(l.slice(3), docBase)}</a></h2>`);
    } else if (l.startsWith('### ')) {
      out.push(`<h3>${inline(l.slice(4), docBase)}</h3>`);
    } else if (l.startsWith('```')) {
      const c = [];
      while (++i < lines.length && !lines[i].startsWith('```')) c.push(lines[i]);
      out.push(`<div class="dcode"><pre tabindex="0"><code>${esc(c.join('\n'))}</code></pre><button aria-label="${L('Copy', '복사')}">${COPY_SVG}</button></div>`);
    } else if (l.startsWith('@demo')) {
      const [, set, k] = l.split(' ');
      out.push(`<figure class="ddemo"><div class="fit" role="img"><div class="app" data-set="${set}" data-k="${k}"></div></div></figure>`);
    } else if (l.startsWith('> ')) {
      const [, k, t] = l.match(/^> (\w+): (.*)$/);
      out.push(`<aside class="dnote ${k}"><b class="k">${k === 'warn' ? L('Warning', '주의') : L('Note', '참고')}</b>${inline(t, docBase)}</aside>`);
    } else if (l.startsWith('|')) {
      const [h, , ...rows] = run(/^\|/).map((r) => r.slice(1, -1).split('|').map((c) => inline(c.trim(), docBase)));
      out.push(`<div class="dtable"><table><thead><tr>${h.map((c) => `<th>${c}</th>`).join('')}</tr></thead><tbody>${rows.map((r) => `<tr>${r.map((c) => `<td>${c}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`);
    } else if (/^\d+\. /.test(l)) {
      out.push(`<ol>${run(/^\d+\. /).map((x) => `<li>${inline(x.replace(/^\d+\. /, ''), docBase)}</li>`).join('')}</ol>`);
    } else if (l.startsWith('- ')) {
      out.push(`<ul>${run(/^- /).map((x) => `<li>${inline(x.slice(2), docBase)}</li>`).join('')}</ul>`);
    } else {
      out.push(`<p>${inline(l, docBase)}</p>`);
    }
  }
  return out.join('');
}

const heads = (p) => p.body.split('\n').filter((l) => l.startsWith('## ')).map((l) => l.slice(3));

function metaHead({ lang, title, description, canonical, enUrl, koUrl, ogType = 'website', ogTitle, ogDesc, jsonLd, extraHead = '' }) {
  const ogImg = `${ORIGIN}/assets/${lang === 'ko' ? 'og-image-ko.png' : 'og-image.png'}`;
  return `<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${esc(title)}</title>
<meta name="description" content="${esc(description)}">
<link rel="canonical" href="${canonical}">
<link rel="alternate" hreflang="en" href="${enUrl}">
<link rel="alternate" hreflang="ko" href="${koUrl}">
<link rel="alternate" hreflang="x-default" href="${enUrl}">
<meta property="og:type" content="${ogType}">
<meta property="og:site_name" content="Ergane">
<meta property="og:locale" content="${lang === 'ko' ? 'ko_KR' : 'en_US'}">
<meta property="og:title" content="${esc(ogTitle ?? title)}">
<meta property="og:description" content="${esc(ogDesc ?? description)}">
<meta property="og:url" content="${canonical}">
<meta property="og:image" content="${ogImg}">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta name="twitter:card" content="summary_large_image">
<meta name="twitter:title" content="${esc(ogTitle ?? title)}">
<meta name="twitter:description" content="${esc(ogDesc ?? description)}">
<meta name="twitter:image" content="${ogImg}">
<link rel="icon" href="/assets/brand/icon-dark.png">
${jsonLd ? `<script type="application/ld+json">${JSON.stringify(jsonLd)}</script>\n` : ''}${extraHead}`;
}

// 4. 소개 페이지 (/ , /ko/)
function renderHome(lang) {
  const ko = lang === 'ko';
  const L = (en, kr) => (ko ? kr : en);
  const { HERO, TOUR, CARDS } = SCENE_COPY[lang];
  const prefix = ko ? '/ko' : '';
  const homeUrl = `${prefix}/`;
  const brandUrl = `${prefix}/brand/`;
  const docsUrl = `${prefix}/docs/`;
  const installUrl = `${prefix}/docs/install/`;
  const down = `<a class="btn" href="${installUrl}">${L('Download', '다운로드')}</a>`;
  const relay = [
    ['claude', 'mem-1', 'Claude Code', L('Monday', '월요일'), L('“Don’t commit until I’ve looked at it.”', '“내가 보기 전에는 커밋하지 마.”'), L('You say it once. Claude writes it down.', '한 번 말하면 메모리에 저장')],
    ['codex', 'api-22', 'Codex', L('Wednesday', '수요일'), L('“Fixed. I haven’t committed it, so take a look first.”', '“고쳤습니다. 커밋은 안 했으니 먼저 봐 주세요.”'), L('A different agent, a different session. It already knows.', '다른 에이전트, 다른 세션에도 그대로')],
    ['agy', 'form-9', 'Antigravity', L('Friday', '금요일'), L('“Two files changed, nothing committed. Ready for you to review.”', '“파일 두 개를 바꿨고 커밋은 아직입니다. 확인해 주세요.”'), L('Nobody had to repeat it.', '반복 설명 없이')],
  ];
  const faqs = [
    [L('Is it free?', '무료인가요?'), L('Yes. Ergane is open source under the MIT license. You pay only for the agent subscriptions you already use.', '무료 오픈소스(MIT 라이선스). 에이전트 구독료 외 추가 비용 없음.')],
    [L('Do I need an account?', '계정이 필요한가요?'), L('No. Sign in to each CLI the way you do today. Ergane has no account and no server.', '별도 계정 없이 각 CLI의 기존 로그인 사용. Ergane 자체 서버 없음.')],
    [L('Where is my data?', '데이터는 어디에 저장되나요?'), L('In ~/ergane on your computer. Your messages go only to the services behind the CLIs you run.', '컴퓨터의 ~/ergane 폴더. 메시지는 실행한 CLI의 서비스로만 전송.')],
    [L('What does it run on?', '어떤 환경에서 실행되나요?'), L('macOS 13.3 or later on Apple Silicon, or Windows 11 x64, with at least one supported CLI installed.', 'macOS 13.3 이상의 Apple Silicon Mac 또는 Windows 11 x64. Claude Code, Codex, Antigravity, OpenCode, Hermes 중 하나 이상 설치 필요.')],
    [L('Desktop app or VS Code extension?', '데스크톱 앱과 VS Code 익스텐션은 무엇이 다른가요?'), L('Both share the same sessions, context, and memory. The desktop app adds the code graph screen, its own browser, mobile screens, monitor, GitHub, and SSH remotes.', '세션, 컨텍스트, 메모리는 공통. 코드 그래프 화면, 브라우저, 모바일 화면, 모니터, GitHub, SSH 원격은 데스크톱 앱 전용.')],
    [L('What changes for AgentBridge users?', 'AgentBridge 사용자는 무엇이 바뀌나요?'), L('AgentBridge is now Ergane. Your sessions, memory, and settings move over the first time you open it.', 'AgentBridge의 새 이름이 Ergane입니다. 세션, 메모리, 설정은 첫 실행 시 자동 이전.')],
  ];

  // 첫 방문 한국어 브라우저 자동 이동(저장된 언어 선택이 없을 때) 및 옛 ?lang= 호환
  const langRedirect = ko
    ? `<script>(()=>{const q=new URLSearchParams(location.search).get('lang');if(q==='en'){try{localStorage.setItem('ergane-lang','en')}catch{}location.replace('/'+location.hash);return}if(q==='ko')history.replaceState(null,'','/ko/'+location.hash)})();</script>`
    : `<script>(()=>{const q=new URLSearchParams(location.search).get('lang');if(q==='ko'){try{localStorage.setItem('ergane-lang','ko')}catch{}location.replace('/ko/'+location.hash);return}if(q==='en'){try{localStorage.setItem('ergane-lang','en')}catch{}history.replaceState(null,'','/'+location.hash);return}let s=null;try{s=localStorage.getItem('ergane-lang')}catch{}if(!s&&(navigator.language||'').toLowerCase().startsWith('ko'))location.replace('/ko/'+location.hash)})();</script>`;

  const jsonLd = {
    '@context': 'https://schema.org',
    '@graph': [
      {
        '@type': 'WebSite',
        '@id': `${ORIGIN}/#website`,
        name: 'Ergane',
        url: `${ORIGIN}/`,
        inLanguage: ['en', 'ko'],
      },
      {
        '@type': 'SoftwareApplication',
        '@id': `${ORIGIN}/#software`,
        name: 'Ergane',
        alternateName: 'AgentBridge',
        url: `${ORIGIN}${homeUrl}`,
        inLanguage: lang,
        description: L(
          'Open-source workspace for AI coding agents (Claude Code, Codex, Antigravity, OpenCode, Hermes) with shared context, memory, code graph, and multi-agent orchestration.',
          'Claude Code, Codex, Antigravity, OpenCode, Hermes를 한 화면에서 실행하고 컨텍스트와 메모리를 공유하는 오픈소스 AI 코딩 에이전트 워크스페이스.'
        ),
        applicationCategory: 'DeveloperApplication',
        operatingSystem: 'macOS 13.3+',
        softwareVersion: VERSION,
        license: 'https://opensource.org/license/mit',
        offers: { '@type': 'Offer', price: '0', priceCurrency: 'USD' },
        sameAs: [
          REPO,
          'https://marketplace.visualstudio.com/items?itemName=h-taek.ergane',
          'https://open-vsx.org/extension/h-taek/ergane',
        ],
      },
    ],
  };

  const head = metaHead({
    lang,
    title: L('Ergane — Open-Source AI Coding Agent Workspace', 'Ergane — 오픈소스 AI 코딩 에이전트 워크스페이스'),
    description: L(
      'Run Claude Code, Codex, Antigravity, OpenCode, and Hermes side by side on macOS with shared context, memory, code graph, and multi-agent orchestration.',
      'Claude Code, Codex, Antigravity, OpenCode, Hermes를 한 화면에서 실행. 공유 컨텍스트, 메모리, 코드 그래프, 멀티 에이전트 오케스트레이션 지원. macOS 무료 오픈소스.'
    ),
    canonical: `${ORIGIN}${homeUrl}`,
    enUrl: `${ORIGIN}/`,
    koUrl: `${ORIGIN}/ko/`,
    ogDesc: L(
      'Many agents, one thread. Shared context, memory, and multi-agent orchestration for Claude Code, Codex, Antigravity, OpenCode, and Hermes.',
      '여러 에이전트, 하나의 흐름. Claude Code, Codex, Antigravity, OpenCode, Hermes를 위한 공유 컨텍스트와 메모리.'
    ),
    jsonLd,
    extraHead: `${langRedirect}
<link rel="preload" href="/assets/fonts/bricolage.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="/assets/fonts/pretendard.css">
<link rel="stylesheet" href="/assets/app.css">
<link rel="stylesheet" href="/assets/board.css">
<link rel="stylesheet" href="/assets/site.css">`,
  });

  const scripts = ['icons', 'board', 'graph', 'graph-night', 'monitor', 'scenes', 'weave', 'impact', 'scroll', 'thread', 'home']
    .map((n) => `<script defer src="/assets/${n}.js"></script>`).join('\n');

  return `<!doctype html>
<html lang="${lang}">
<head>
${head}
</head>
<body>
<div id="page" class="pg">
<header class="top"><nav class="wrap">
  <a href="${brandUrl}">${L('Brand', '브랜드')}</a><a href="#features">${L('Features', '기능')}</a>
  <a class="logo" href="#top"><img src="/assets/figure.svg" alt="">Ergane</a>
  <a href="#agents">${L('Agents', '에이전트')}</a><a href="${docsUrl}">Docs</a>
</nav><a class="btn off" id="topdl" href="${installUrl}">${L('Download', '다운로드')}</a></header>

<section class="hero" id="top">
  <div class="stagew">
    <div class="fig"><img src="/assets/figure.svg" width="1024" height="1024" alt=""></div>
    <div class="copy">
      <h1>${L('Many agents, one thread', '여러 에이전트, 하나의 흐름')}</h1>
      <p class="lead">${L('Run Claude Code, Codex, Antigravity, OpenCode, and Hermes side by side. They share context and memory, so you never explain the same thing twice.', 'Claude Code, Codex, Antigravity, OpenCode, Hermes를 한 화면에서. 하나로 이어지는 컨텍스트와 메모리로, 같은 설명은 한 번만.')}</p>
      <div class="cta">${down}<a class="btn line" href="${REPO}">${L('View on GitHub', 'GitHub에서 보기')}</a></div>
      <p class="fine">${L('macOS 13.3 or later on Apple Silicon, or Windows 11 x64. Also for VS Code.', 'macOS 13.3 이상의 Apple Silicon Mac 또는 Windows 11 x64. VS Code 익스텐션 제공.')}</p>
    </div>
  </div>
  <div class="band">
    <div class="player" id="player"><div class="rail" id="rail"><div class="htabs" role="tablist" id="htabs">${HERO.map((name, i) => `<button role="tab" aria-selected="${!i}">${esc(name)}</button>`).join('')}</div>
        <div class="track" id="track" role="slider" tabindex="0" aria-label="${L('Demo progress', '시연 진행')}" aria-valuemin="0">${HERO.map(() => '<span><i></i></span>').join('')}</div></div></div>
    <div class="fit" id="herofit"><div class="app" id="hero"></div></div>
  </div>
</section>

<section class="relay"><div class="wrap">
  <h2>${L('What one learns, the others know', '한 번의 설명, 모든 에이전트에')}</h2>
  ${relay.map(([h, id, n, d, q, p]) => `<div class="leg"><div class="who"><canvas width="26" height="30" data-h="${h}" data-id="${id}"></canvas><span><b>${n}</b>${d}</span></div><q>${q}</q><p>${p}</p></div>`).join('')}
</div></section>

<section id="features" class="split"><div class="wrap">
  <h2>${L('Agents that share the work', '일을 나눠 맡기는 에이전트')}</h2>
  <div class="weave">
    <div class="say s1"><h3>${esc(TOUR[3].name)}</h3><p>${esc(TOUR[3].text)}</p></div>
    <div class="wv a"><div class="fit"><div class="app wv-stage"></div></div></div>
    ${[['Claude Code', 'fare-rules'], ['Codex', 'booking-api'], ['Antigravity', 'booking-ui']].map(([n, b], i) => `<div class="wv b b${i}"><div class="fit"><div class="app crop wv-stage"></div></div><div class="tag"><b>${n}</b><code>${b}</code></div></div>`).join('')}
    <div class="say s2"><h3>${esc(TOUR[4].name)}</h3><p>${esc(TOUR[4].text)}</p></div>
    <div class="wv c"><div class="fit"><div class="app wv-stage"></div></div></div>
    <div class="say s3"><h3>${esc(TOUR[5].name)}</h3><p>${esc(TOUR[5].text)}</p></div>
    <div class="melt" aria-hidden="true"><i></i><i></i><i></i></div>
  </div>
</div></section>

<section class="sky" id="sky"><canvas></canvas><canvas class="over"></canvas><div class="wrap"><h2>${L('See the impact before you change it', '고치기 전에 보이는 영향 범위')}</h2><p class="lead">${esc(TOUR[2].text)}</p>
  <div class="wv g"><div class="fit"><div class="app crop" id="gask"></div></div></div></div>
  <div class="trace"><b></b><span></span></div></section>

<section><div class="wrap">
  <h2>${L('Everything you need in one place', '작업에 필요한 것을 한 화면에')}</h2>
  <div class="cards">${CARDS.map((s) => `<div><div class="fit"><div class="app crop card-stage"></div></div><h3>${esc(s.name)}</h3><p>${esc(s.text)}</p></div>`).join('')}</div>
</div></section>

<section class="weights" id="agents"><div class="wrap">
  <h2>${L('The agents and plans you already have', '쓰던 에이전트, 쓰던 구독 그대로')}</h2>
  <div class="own">${['Claude Code', 'Codex', 'Antigravity', 'OpenCode', 'Hermes'].map((n) => `<b>${n}</b>`).join('')}</div>
  <p class="facts">${[L('Free and open source', '무료 오픈소스'), L('No extra subscription', '추가 구독 없음'), L('History stays on your computer', '기록은 내 컴퓨터에')].map((t) => `<span>${t}</span>`).join('')}</p>
</div><div class="melt up" aria-hidden="true"><i></i><i></i><i></i></div></section>

<section id="faq"><div class="wrap faq"><h2>FAQ</h2><div>${faqs.map(([q, a], i) => `<details ${i ? '' : 'open'}><summary>${q}</summary><p>${a}</p></details>`).join('')}</div></div></section>

<footer class="finale" id="get"><div class="inner">
  <img class="paint" src="/assets/loom.jpg" width="1536" height="1024" loading="lazy" alt="${L('Ergane weaving at her loom', '베틀로 천을 짜는 에르가네')}">
  <div class="word" aria-hidden="true">Ergane</div>
  <div class="wrap end">
    <nav><b>${L('For VS Code', 'VS Code용')}</b><a href="https://marketplace.visualstudio.com/items?itemName=h-taek.ergane">Marketplace</a><a href="https://open-vsx.org/extension/h-taek/ergane">Open VSX</a></nav>
    <nav><b>${L('Project', '프로젝트')}</b><a href="${docsUrl}">Docs</a><a href="${brandUrl}">${L('Brand', '브랜드')}</a><a href="${REPO}">GitHub</a><a href="${REPO}/releases">${L('Changelog', '변경 내역')}</a><a href="${REPO}/issues">${L('Issues', '이슈')}</a><span>MIT License</span></nav>
    <nav><b>${L('Language', '언어')}</b><a href="/#get" lang="en" data-set-lang="en"${ko ? '' : ' aria-current="true"'}>English</a><a href="/ko/#get" lang="ko" data-set-lang="ko"${ko ? ' aria-current="true"' : ''}>한국어</a></nav></div>
</div></footer>
<canvas id="thread" aria-hidden="true"></canvas>
</div>
${scripts}
${ANALYTICS}
</body>
</html>
`;
}

// 5. 브랜드 페이지 (/brand/, /ko/brand/)
const BRAND_STYLE = `<style>
  body.brand { background: #0b0b0b; color: #f1efe9; }
  .brand .top { --tint: #0b0b0b; } .brand :focus-visible { outline-color: #a3b8f2; }
  .bhero { position: relative; min-height: max(760px, min(max(860px, 50vw), 100vh)); margin-top: calc(-1 * var(--head)); display: flex; align-items: flex-end; overflow: hidden; }
  .bhero img { position: absolute; left: 0; top: var(--head); width: 100%; height: calc(100% - var(--head)); object-fit: cover; object-position: 50% 0; -webkit-mask: linear-gradient(#0000, #000 2.5%, #000 60%, #0000 97%); mask: linear-gradient(#0000, #000 2.5%, #000 60%, #0000 97%); }
  .bhero::after { content: ""; position: absolute; inset: 0; background: linear-gradient(#0b0b0b00 45%, #0b0b0bd9 80%, #0b0b0b); }
  .bhero .wrap { position: relative; z-index: 1; padding-bottom: 30px; }
  .brand .bhero h1 { font-size: clamp(64px, 10vw, 150px); line-height: 1; letter-spacing: -.05em; }
  .bhero p { margin-top: 20px; font-size: clamp(18px, 1.7vw, 22px); color: #c8c8c8; max-width: 34em; }
  .brow { display: grid; grid-template-columns: 5fr 7fr; gap: 24px 60px; padding: 110px 0 0; }
  .brand .brow h2 { font-size: clamp(30px, 3vw, 42px); line-height: 1.2; }
  .btext p { font-size: 19px; line-height: 1.8; color: #cecece; } .btext p + p { margin-top: 22px; } .btext b { color: #fff; font-weight: 650; }
  .brand dl { margin: 0; } .brand dl > div { display: grid; grid-template-columns: 190px 1fr; gap: 6px 24px; padding: 20px 0; border-top: 1px solid #2c2c2c; } .brand dl > div:last-child { border-bottom: 1px solid #2c2c2c; } .brand dt { font-weight: 650; } .brand dd { margin: 0; color: #bababa; }
  .bicons { display: grid; grid-template-columns: repeat(3, 1fr); gap: 20px; } .bicons span { display: block; position: relative; aspect-ratio: 1; } .bicons img { position: absolute; } .bicons .app-icon img { width: 124.27%; left: -12.14%; top: -12.14%; max-width: none; height: auto; } .bicons .mark img { width: 96%; left: 2%; top: 2%; } .bicons b { display: block; margin-top: 12px; font-size: 16px; font-weight: 650; } .bicons a { display: inline-block; margin-right: 14px; font-size: 15px; color: #a3b8f2; text-decoration: underline; text-decoration-color: #4b5a8c; text-underline-offset: 4px; } .bicons a:hover { text-decoration-color: currentColor; }
  .bcol { display: grid; grid-template-columns: repeat(3, 1fr); gap: 20px; margin-top: 44px; } .bcol i { display: block; height: 64px; border-radius: 10px; border: 1px solid #3b3b3b; } .bcol b { display: block; margin-top: 10px; font-size: 16px; font-weight: 650; } .bcol span { font-size: 15px; color: #a2a2a2; }
  .bfoot { display: flex; justify-content: space-between; align-items: center; gap: 24px; margin-top: 130px; padding: 34px 0 44px; border-top: 1px solid #2c2c2c; font-size: 16px; color: #a2a2a2; } .bfoot nav { display: flex; flex-wrap: wrap; gap: 8px 26px; } .bfoot a:hover { color: #fff; } .bfoot [aria-current] { color: #fff; font-weight: 650; }
  @media (max-width: 900px) { .brow { grid-template-columns: 1fr; padding-top: 80px; } .bhero { min-height: max(560px, 78vh); } .bhero img { object-position: 74% 0; } .btext p { font-size: 17px; } .bicons, .bcol { gap: 12px; } .brand dl > div { grid-template-columns: 1fr; } .bfoot { flex-direction: column; align-items: flex-start; margin-top: 90px; } .bicons a { margin-right: 8px; } }
</style>`;

function renderBrand(lang) {
  const ko = lang === 'ko';
  const L = (en, kr) => (ko ? kr : en);
  const prefix = ko ? '/ko' : '';
  const home = `${prefix}/`;
  const brandUrl = `${prefix}/brand/`;
  const docsUrl = `${prefix}/docs/`;
  const B = '/assets/brand/';
  const files = (n) => ['svg', 'png'].filter((x) => x === 'svg' || n !== 'mark-mono').map((x) => `<a href="${B}${n}.${x}" download>${x.toUpperCase()}</a>`).join('');

  const langRedirect = ko
    ? `<script>(()=>{const q=new URLSearchParams(location.search).get('lang');if(q==='en'){try{localStorage.setItem('ergane-lang','en')}catch{}location.replace('/brand/'+location.hash);return}if(q==='ko')history.replaceState(null,'','/ko/brand/'+location.hash)})();</script>`
    : `<script>(()=>{const q=new URLSearchParams(location.search).get('lang');if(q==='ko'){try{localStorage.setItem('ergane-lang','ko')}catch{}location.replace('/ko/brand/'+location.hash);return}if(q==='en'){try{localStorage.setItem('ergane-lang','en')}catch{}history.replaceState(null,'','/brand/'+location.hash)}})();</script>`;

  const head = metaHead({
    lang,
    title: L('Brand — Ergane', '브랜드 — Ergane'),
    description: L(
      'The story behind Ergane (formerly AgentBridge), its name from Athena Ergane, design principles, and downloadable logos and brand colors.',
      '아테나 에르가네에서 온 이름의 의미, AgentBridge에서 Ergane로 이어진 제작 계기, 원칙, 로고와 브랜드 색상.'
    ),
    canonical: `${ORIGIN}${brandUrl}`,
    enUrl: `${ORIGIN}/brand/`,
    koUrl: `${ORIGIN}/ko/brand/`,
    extraHead: `${langRedirect}
<link rel="stylesheet" href="/assets/fonts/pretendard.css">
<link rel="stylesheet" href="/assets/site.css">
${BRAND_STYLE}`,
  });

  return `<!DOCTYPE html>
<html lang="${lang}">
<head>
${head}
</head>
<body class="brand">
<header class="top night"><nav class="wrap">
  <a href="${brandUrl}" aria-current="page">${L('Brand', '브랜드')}</a><a href="${home}#features">${L('Features', '기능')}</a>
  <a class="logo" href="${home}"><img src="/assets/figure.svg" alt="">Ergane</a>
  <a href="${home}#agents">${L('Agents', '에이전트')}</a><a href="${docsUrl}">Docs</a>
</nav><a class="btn" href="${docsUrl}install/">${L('Download', '다운로드')}</a></header>
<main>
<section class="bhero" style="padding:0"><img src="/assets/moonlight.jpg" width="1536" height="1024" alt="${L('Ergane standing before the full moon, holding golden threads', '보름달 앞에서 금빛 실을 든 에르가네')}"><div class="wrap">
  <h1>Ergane</h1><p>${L('Named after Athena Ergane, goddess of work and weaving.', '일과 베 짜기의 여신, 아테나 에르가네에서 온 이름')}</p>
</div></section>
<div class="wrap">
<section class="brow"><h2>${L('The name', '이름의 의미')}</h2><div class="btext">
  <p>${L('In Greek myth, Athena is known for wisdom and war. She was also the goddess of craft, and the people who worked with their hands called her <b>Athena Ergane</b>. The name comes from <i lang="grc">ergon</i>, the Greek word for work.', '그리스 신화의 아테나는 지혜와 전쟁의 여신으로 알려져 있지만, 일과 공예를 주관하는 여신이기도 합니다. 이때의 아테나를 <b>아테나 에르가네(Athena Ergane)</b>라고 부릅니다. 에르가네는 일을 뜻하는 그리스어 에르곤(&#8288;ergon)에서 온 말입니다.')}</p>
  <p>${L('Weaving turns many threads into one cloth. Ergane does the same with the work of many agents.', '베 짜기는 여러 가닥의 실을 엮어 하나의 천을 만드는 일입니다. Ergane는 여러 에이전트의 작업을 하나로 엮는다는 뜻을 담고 있습니다.')}</p>
</div></section>
<section class="brow"><h2>${L('Why it exists', '제작 계기')}</h2><div class="btext">
  <p>${L('Working with Claude Code, Codex, and Antigravity meant losing context at every switch. What was in progress, what had been decided, and why all had to be explained again.', 'Claude Code, Codex, Antigravity를 번갈아 사용하면 에이전트를 바꿀 때마다 컨텍스트가 끊겼습니다. 진행 중이던 작업과 결정 사항, 그 이유를 매번 다시 설명해야 했습니다.')}</p>
  <p>${L('<b>AgentBridge</b> began in June 2026 to solve that problem. As the name says, it was a bridge that carried context from one agent to the next.', '이 문제를 해결하기 위해 2026년 6월 <b>AgentBridge</b>를 공개했습니다. 이름 그대로 에이전트 사이에 컨텍스트를 이어 주는 도구였습니다.')}</p>
  <p>${L('Memory, subagents, and orchestration followed, and agents began to share the work as well as the context. In December 2026, AgentBridge became <b>Ergane</b>.', '이후 메모리, 서브에이전트, 오케스트레이션이 더해지면서 에이전트들이 컨텍스트뿐 아니라 작업도 함께 나누게 되었습니다. 2026년 12월, AgentBridge는 <b>Ergane</b>가 되었습니다.')}</p>
  <p>${L('Two goals shaped it from there: stay light, and leave as little as possible to learn. The core and the desktop app are built on Rust, and Ergane keeps your IDE and the Claude Code and Codex setup you already use.', '목표는 가벼운 앱, 그리고 새로 배울 것이 거의 없는 앱이었습니다. 무거워지지 않도록 Rust를 기반으로 만들고, 기존 IDE와 평소 사용하던 Claude Code, Codex 환경은 그대로 유지했습니다.')}</p>
</div></section>
<section class="brow"><h2>${L('Principles', '원칙')}</h2><dl>
  <div><dt>${L('Your CLIs, your plans', '기존 CLI와 구독')}</dt><dd>${L('Ergane runs the CLIs you already have, with the subscriptions you already pay for.', '이미 설치된 CLI와 구독을 그대로 사용')}</dd></div>
  <div><dt>${L('Your Mac', '로컬 저장')}</dt><dd>${L('Conversations and memory stay in files on your Mac. There is no Ergane account or server.', '대화와 메모리는 Mac에 파일로 저장. 별도 계정과 서버 없음')}</dd></div>
  <div><dt>${L('Your choice', '사용자의 선택')}</dt><dd>${L('You choose the agent for each session. Ergane never switches it for you.', '세션마다 사용할 에이전트를 직접 선택. 임의 변경 없음')}</dd></div>
  <div><dt>${L('Open source', '오픈소스')}</dt><dd>${L('Ergane is free under the MIT License.', 'MIT 라이선스, 무료 배포')}</dd></div>
</dl></section>
<section class="brow"><h2>${L('Logo and colors', '로고와 색상')}</h2><div>
  <div class="bicons"><div><span class="app-icon"><img src="${B}icon-light.png" width="512" height="512" alt=""></span><b>${L('Light', '밝은 배경')}</b>${files('icon-light')}</div><div><span class="app-icon"><img src="${B}icon-dark.png" width="512" height="512" alt=""></span><b>${L('Dark', '어두운 배경')}</b>${files('icon-dark')}</div><div><span class="mark"><img src="${B}mark-dark.svg" alt=""></span><b>${L('Single color', '단색')}</b>${files('mark-mono')}</div></div>
  <div class="bcol"><div><i style="background:#263a6e"></i><b>${L('Navy', '남색')}</b><span>#263A6E</span></div><div><i style="background:#000"></i><b>${L('Black', '검은색')}</b><span>#000000</span></div><div><i style="background:#fff"></i><b>${L('White', '흰색')}</b><span>#FFFFFF</span></div></div>
</div></section>
<footer class="bfoot"><nav><a href="${home}">${L('Home', '홈')}</a><a href="${docsUrl}">Docs</a><a href="${REPO}">GitHub</a></nav><nav><a href="/brand/" lang="en" data-set-lang="en"${ko ? '' : ' aria-current="true"'}>English</a><a href="/ko/brand/" lang="ko" data-set-lang="ko"${ko ? ' aria-current="true"' : ''}>한국어</a></nav></footer>
</div></main>
<script>document.querySelectorAll('[data-set-lang]').forEach((a)=>{a.addEventListener('click',()=>{try{localStorage.setItem('ergane-lang',a.dataset.setLang)}catch{}});});</script>
<script defer src="/assets/scroll.js"></script>
${ANALYTICS}
</body>
</html>
`;
}

// 6. Docs 정적 HTML (/docs/<id>/, /ko/docs/<id>/, /docs/, /ko/docs/)
function renderDocPage(lang, pageIndex, isIndexEntry = false) {
  const ko = lang === 'ko';
  const L = (en, kr) => (ko ? kr : en);
  const pages = DOCS[lang];
  const p = pages[pageIndex];
  const prev = pages[pageIndex - 1];
  const next = pages[pageIndex + 1];
  const prefix = ko ? '/ko' : '';
  const homeUrl = `${prefix}/`;
  const docBase = `${prefix}/docs/`;
  const canonical = `${ORIGIN}${docBase}${p.id}/`;
  const enUrl = `${ORIGIN}/docs/${p.id}/`;
  const koUrl = `${ORIGIN}/ko/docs/${p.id}/`;
  const hasDemo = /^@demo/m.test(p.body);

  const groups = [...new Set(pages.map((x) => x.group))];
  const sidebar = groups.map((g) => `<h2>${esc(g)}</h2>${pages.filter((x) => x.group === g).map((x) => `<a href="${docBase}${x.id}/" data-id="${x.id}"${x.id === p.id ? ' aria-current="page"' : ''}>${esc(x.title)}</a>`).join('')}`).join('');
  const tocLinks = heads(p).map((h, k) => `<a href="#s${k + 1}" data-s="s${k + 1}">${inline(h, docBase)}</a>`).join('');

  // 옛 해시·쿼리 문서 링크(/docs?lang=ko#/memory/2 등) 호환 리다이렉트
  const legacyRedirect = isIndexEntry
    ? `<script>(()=>{const V=new Set(${JSON.stringify(VALID_IDS)});const q=new URLSearchParams(location.search).get('lang');const m=location.hash.match(/^#\\/([a-z0-9-]+)(?:\\/(\\d+))?/);const wantKo=q==='ko'||(q!=='en'&&${ko ? 'true' : 'false'});const pre=wantKo?'/ko':'';if(m&&V.has(m[1])){location.replace(pre+'/docs/'+m[1]+'/'+(m[2]?'#s'+m[2]:''));return}if(${ko ? "q==='en'" : "q==='ko'"}){location.replace((${ko ? "''" : "'/ko'"})+'/docs/overview/');return}})();</script>`
    : '';

  const jsonLd = {
    '@context': 'https://schema.org',
    '@graph': [
      {
        '@type': 'BreadcrumbList',
        itemListElement: [
          { '@type': 'ListItem', position: 1, name: 'Ergane', item: `${ORIGIN}${homeUrl}` },
          { '@type': 'ListItem', position: 2, name: 'Docs', item: `${ORIGIN}${docBase}overview/` },
          { '@type': 'ListItem', position: 3, name: p.title, item: canonical },
        ],
      },
      {
        '@type': 'TechArticle',
        headline: p.title,
        description: metaDesc(p.lead),
        inLanguage: lang,
        url: canonical,
        isPartOf: { '@id': `${ORIGIN}/#website` },
      },
    ],
  };

  const styles = [
    '<link rel="stylesheet" href="/assets/fonts/pretendard.css">',
    ...(hasDemo ? ['<link rel="stylesheet" href="/assets/app.css">', '<link rel="stylesheet" href="/assets/board.css">'] : []),
    '<link rel="stylesheet" href="/assets/site.css">',
    '<link rel="stylesheet" href="/assets/docs.css">',
  ].join('\n');

  const scripts = [
    ...(hasDemo ? ['icons', 'board', 'graph', 'monitor', 'scenes'] : []),
    'docs',
    'scroll',
  ].map((n) => `<script defer src="/assets/${n}.js"></script>`).join('\n');

  const head = metaHead({
    lang,
    title: `${p.title} — Ergane Docs`,
    description: metaDesc(p.lead),
    canonical,
    enUrl,
    koUrl,
    ogType: 'article',
    jsonLd,
    extraHead: `${legacyRedirect}${legacyRedirect ? '\n' : ''}${styles}`,
  });

  return `<!DOCTYPE html>
<html lang="${lang}">
<head>
${head}
</head>
<body class="docs">
<header class="dhead"><div>
  <a class="dlogo" href="${homeUrl}"><img src="/assets/figure.svg" alt="">Ergane <span>Docs</span></a>
  <button class="dsearch" aria-label="${L('Search docs', '문서 검색')}">${LENS_SVG}<span>${L('Search docs', '문서 검색')}</span></button>
  <nav class="dlinks"><a href="${REPO}">GitHub</a><a class="get" href="${docBase}install/">${L('Download', '다운로드')}</a></nav>
  <button class="dmenu" aria-label="${L('Menu', '메뉴')}" aria-expanded="false">${BARS_SVG}</button>
</div></header>
<div class="dwrap">
  <nav class="dnav" aria-label="${L('Docs', '문서')}">${sidebar}</nav>
  <main class="dmain">
    <p class="crumb">${esc(p.group)}</p>
    <h1>${esc(p.title)}</h1>
    <p class="lead">${inline(p.lead, docBase)}</p>
    <div class="dbody">${renderDocBody(p, lang)}</div>
    <nav class="dnext">${prev ? `<a href="${docBase}${prev.id}/"><span>${L('Previous', '이전')}</span>${esc(prev.title)}</a>` : ''}${next ? `<a class="n" href="${docBase}${next.id}/"><span>${L('Next', '다음')}</span>${esc(next.title)}</a>` : ''}</nav>
  </main>
  <nav class="dtoc" aria-label="${L('On this page', '이 페이지에서')}"><b>${L('On this page', '이 페이지에서')}</b>${tocLinks}</nav>
</div>
<dialog class="dfind" aria-label="${L('Search docs', '문서 검색')}"><input type="text" placeholder="${L('Search docs', '문서 검색')}" aria-label="${L('Search docs', '문서 검색')}" autocomplete="off" spellcheck="false"><div class="dres"></div></dialog>
${scripts}
${ANALYTICS}
</body>
</html>
`;
}

// 7. 이전 생성물 정리 후 전체 정적 파일 생성
for (const old of ['brand.html', 'docs.html', 'assets/docs-content.js']) {
  fs.rmSync(path.join(PUB, old), { force: true });
}
for (const dir of ['docs', 'brand', 'ko']) {
  fs.rmSync(path.join(PUB, dir), { recursive: true, force: true });
}

// 홈 & 브랜드
write('index.html', renderHome('en'));
write('ko/index.html', renderHome('ko'));
write('brand/index.html', renderBrand('en'));
write('ko/brand/index.html', renderBrand('ko'));

// 문서 HTML (/docs/, /ko/docs/, /docs/<id>/, /ko/docs/<id>/)
write('docs/index.html', renderDocPage('en', 0, true));
write('ko/docs/index.html', renderDocPage('ko', 0, true));
for (const l of ['en', 'ko']) {
  const pre = l === 'ko' ? 'ko/' : '';
  DOCS[l].forEach((p, i) => {
    write(`${pre}docs/${p.id}/index.html`, renderDocPage(l, i, false));
  });
}

// 언어별 검색 색인 JSON
for (const l of ['en', 'ko']) {
  const items = DOCS[l].flatMap((p) => {
    const [top, ...secs] = p.body.split(/^## /m);
    return [
      { id: p.id, t: p.title, n: 0, h: '', b: `${plain(p.lead)} ${plain(top)}`.trim() },
      ...secs.map((s, i) => {
        const k = s.indexOf('\n');
        return { id: p.id, t: p.title, n: i + 1, h: plain(s.slice(0, k)), b: plain(s.slice(k)) };
      }),
    ];
  });
  write(`assets/docs-search-${l}.json`, JSON.stringify({ top: DOCS[l].slice(0, 6).map((p) => p.id), items }));
}

// 8. 에이전트용 마크다운(spec/06 7절)과 llms.txt — 기존 주소 유지
const mdUrl = (l, id) => `${ORIGIN}/docs/${l}/${id}.md`;
const md = (l, s) => s.replace(/^@demo.*\n+/gm, '').replace(/\]\(#\/([a-z0-9-]+)(?:\/\d+)?\)/g, (_, id) => `](${mdUrl(l, id)})`);
for (const l of ['en', 'ko']) {
  for (const p of DOCS[l]) {
    write(`docs/${l}/${p.id}.md`, `# ${p.title}\n\n${md(l, `${p.lead}\n\n${p.body}`).trim()}\n`);
  }
}
const mdList = (l) => DOCS[l].map((p) => `- [${p.title}](${mdUrl(l, p.id)}): ${md(l, p.lead).replace(/\s+/g, ' ').trim()}`).join('\n');
write('llms.txt', `# Ergane\n\n> A macOS and Windows app and VS Code extension that run Claude Code, Codex and other coding agents side by side with shared context and memory.\n\n## Docs (English)\n\n${mdList('en')}\n\n## Docs (한국어)\n\n${mdList('ko')}\n`);

// 9. sitemap.xml 및 robots.txt 자동 생성
const sitemapUrls = [
  `${ORIGIN}/`,
  `${ORIGIN}/ko/`,
  `${ORIGIN}/brand/`,
  `${ORIGIN}/ko/brand/`,
  ...VALID_IDS.map((id) => `${ORIGIN}/docs/${id}/`),
  ...VALID_IDS.map((id) => `${ORIGIN}/ko/docs/${id}/`),
];
write('sitemap.xml', `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${sitemapUrls.map((u) => `  <url><loc>${u}</loc></url>`).join('\n')}\n</urlset>\n`);
write('robots.txt', `User-agent: *\nAllow: /\n\nSitemap: ${ORIGIN}/sitemap.xml\n`);

console.log(`빌드 완료: 홈 2, 브랜드 2, 문서 ${VALID_IDS.length * 2}쪽(대표 URL ${sitemapUrls.length}개), 에이전트 .md ${VALID_IDS.length * 2}개 (v${VERSION})`);
