// 시연 장면. 장면 하나 = { html(), run(s) }. 요소와 클래스 이름은 데스크톱 앱(apps/desktop/src)의 것이고 스타일은 app.css(앱 CSS)가 맡는다.
// 주소 쿼리 > HTML lang 속성 > 브라우저 언어 순서로 언어를 정한다
const KO = ((new URLSearchParams(location.search).get('lang') ?? document.documentElement.lang) || navigator.language).startsWith('ko');
const L = (en, ko) => (KO ? ko : en);
const STILL = matchMedia('(prefers-reduced-motion: reduce)').matches;
// 휴대폰 폭이면 핵심 칸만 보인다. 가려진 탭은 폭이 0일 수 있어 넓은 것으로 본다. 폭이 바뀌면 페이지가 다시 정한다
const phone = () => innerWidth > 0 && innerWidth < 700;
let SMALL = phone();
const LOGO = '/assets/logos/';
const COLOR = { claude: '#d97757', codex: '#5d8af9', agy: '#8e6cef', opencode: '#ffffff', hermes: '#ffcf33' };

const icon = (n, z = 16) => `<svg class="i" width="${z}" height="${z}" viewBox="0 0 24 24">${n === 'panel-r' ? '<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M15 4v16"/>' : ICONS[n] ?? ''}</svg>`;
const chev = (d = 'down', z = 18) => `<svg class="i chev" width="${z}" height="${z}" viewBox="0 0 24 24"><path d="${{ down: 'M7 10l5 5 5-5', right: 'M10 7l5 5-5 5', left: 'M14 7l-5 5 5 5' }[d]}"/></svg>`;
const hz = (h) => `<img class="hz" src="${LOGO}${h}.svg" alt="">`;
function dot(h, a, z = 16) {
  const c = COLOR[h];
  const ring = `<circle cx="8" cy="8" r="6" fill="none" stroke="${c}" stroke-width="1.3"/>`;
  const g = {
    running: `<path d="M8 2 A6 6 0 1 1 2 8" fill="none" stroke="${c}" stroke-width="2" stroke-linecap="round"/>`,
    done: `${ring}<path d="M5 8.3 L6.9 10.2 L11 6" fill="none" stroke="${c}" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"/>`,
    failed: `${ring}<path d="M5.7 5.7 L10.3 10.3 M10.3 5.7 L5.7 10.3" fill="none" stroke="${c}" stroke-width="2.1" stroke-linecap="round"/>`,
    unknown: `${ring}<path d="M6 6.3 a2.05 2.05 0 1 1 2 2.05 v1" fill="none" stroke="${c}" stroke-width="1.9" stroke-linecap="round"/><circle cx="8" cy="11.4" r="1" fill="${c}"/>`,
  }[a] ?? `<circle cx="8" cy="8" r="6" fill="${c}"/>`;
  return `<svg data-h="${h}" class="dot ${a === 'running' ? 'spin' : ''}" width="${z}" height="${z}" viewBox="0 0 16 16"><g transform="translate(8,8) scale(.75) translate(-8,-8)" opacity="${a === 'closed' ? 0.4 : 1}">${g}</g></svg>`;
}

// 왼쪽 패널(shell/LeftPanel.tsx)
const row = (id, h, a, name, time, cls = '') => `<div class="row ${cls} ${a === 'closed' ? 'closed' : ''}" id="${id}" data-h="${h}">${dot(h, a)}<span class="nm">${name}</span><span class="r"><span class="tm">${time}</span></span></div>`;
const wh = (n, host = '') => `<div class="wh shown"><span class="tw">${icon('folder', 16)}</span><span class="name">${n}</span>${host ? `<span class="hostmark" style="display:flex;gap:5px;margin-left:4px">${icon('host', 13)}<span style="font-size:11.5px">${host}</span></span>` : ''}</div>`;
const ghead = (n, open, cls = '') => `<div class="wh ghead ${cls} ${open ? 'shown' : ''}"><span class="name">${n}</span>${chev(open ? 'down' : 'right')}</div>`;
const mi = (ic, n, k = '', id = '', on = '') => `<div class="mi ${on}" id="${id}">${icon(ic, 18)}${n}<span class="r">${k}</span></div>`;
const unit = (h, v) => `<span class="unit"><svg class="ring" viewBox="0 0 20 20"><circle cx="10" cy="10" r="7"/><circle cx="10" cy="10" r="7" style="stroke:${COLOR[h]}" stroke-dasharray="${v * 0.44} 44" transform="rotate(-90 10 10)"/></svg><span class="num">${v}%</span></span>`;
const side = (rows, recent = '') => SMALL ? '' : `<div class="tl"><i></i><i></i><i></i></div><aside class="side"><div class="stop"><span class="lights"></span><span class="ib">${icon('sidebar')}</span></div>
  <nav class="menu">${mi('plus', L('New session', '새 세션'), '⌘N', 'new')}${mi('search', L('Search', '검색'), '⌘K')}${mi('book', L('Context', '컨텍스트'))}${mi('memory', L('Memory', '메모리'), '', 'memo')}${mi('graph', L('Code graph', '코드 그래프'), '', 'graph')}${mi('clip', L('Library', '라이브러리'))}</nav>
  <div class="list">${ghead(L('Projects', '프로젝트'), true)}${rows}${ghead(L('Recent', '최근'), !!recent, 'recent')}${recent}</div>
  <div class="sfoot"><div class="usage">${unit('claude', 81)}${unit('codex', 62)}${unit('agy', 44)}</div><span class="sp"></span><span class="ib">${icon('gear')}</span></div></aside>`;
// 워크스페이스 탭 줄(shell/TabBar.tsx)
const tbar = (tabs, home = false, right = true) => `<div class="tbar"><span class="wtab home ${home ? 'on' : ''}">${icon('home')}</span><div class="wtabs">${tabs.map(([n, on], i) => `<span class="wtab ${on ? 'on' : ''}" id="wt${i}" ${SMALL ? 'style="width:130px"' : ''}><span class="nm">${n}</span><span class="sp"></span><span class="x">${icon('x', 14)}</span></span>`).join('')}</div><span class="ib tool ws-add">${icon('plus')}</span><span class="sp"></span>${right ? `<span class="ib tool">${icon('panel-r')}</span>` : ''}</div>`;
// 세션 탭과 칸(shell/Stage.tsx)
const bar = (...t) => `${t.map(([ic, n, on]) => `<span class="tab ${on ? 'on' : ''}">${ic}<span class="nm">${n}</span><span class="x">${icon('x', 14)}</span></span>`).join('')}`;
const group = (id, tabs, body, focus = true) => `<div class="group ${focus ? 'focus' : ''}"><div class="tabbar"><div class="tabs" id="${id}bar">${tabs}</div><span class="tab-add" id="${id}add">${icon('plus', 14)}</span></div><div class="views"><div class="body" id="${id}">${body}</div></div></div>`;
const cells = (...g) => `<div class="split">${g.map(([html, n], i) => `${i ? '<div class="gl"></div>' : ''}<div class="cell" style="flex-grow:${n ?? 1}">${html}</div>`).join('')}</div>`;
const stage = (inner) => `<div class="stage"><section class="card focus"><div class="groups">${inner}</div></section></div>`;
// 오른쪽 파일 패널(shell/RightPanel.tsx · panels/files)
const fr = (d, ic, n, m = '', cls = '') => `<div class="fr ${cls} ${m ? `git-${m.toLowerCase()}` : ''}" style="padding-left:${10 + d * 8}px"><span class="tw">${ic === 'src' || ic === 'folder' || ic === 'test' ? chev(cls === 'shut' ? 'right' : 'down') : ''}</span><img class="fi" src="/assets/fi-${ic}.svg" alt=""><span class="nm">${n}</span>${m ? `<span class="g ${m.toLowerCase()}">${m}</span>` : ''}</div>`;
const right = (name, branch, rows, n = 2) => SMALL ? '' : `<aside class="right"><div class="rh"><span class="rt on"><span class="ri">${icon('files', 17)}</span></span><span class="rt"><span class="ri">${icon('git', 17)}<span class="rc" id="gitn">${n}</span></span></span><span class="rt"><span class="ri">${icon('pr', 17)}</span></span><span class="sp"></span><span class="ib">${icon('panel-r')}</span></div><div class="rbody"><div class="ftree"><div class="rsec">${chev()}<span class="rn">${name}</span><span class="meta">${branch}</span></div><div id="tree">${rows}</div></div></div></aside>`;
const app = (sideHtml, tabs, inner, rightHtml = '', home = false) => `<div class="shell">${sideHtml}<div class="main">${tbar(tabs, home, !rightHtml)}<div class="center"><div class="layer" id="layer">${inner}</div></div></div>${rightHtml}</div>`;

// 하니스 CLI의 터미널 모습
// 모습은 실제 세션의 터미널 기록(replay.log)을 재생해 잰 것이다: Claude Code 2.1.358 · Codex 0.180.0 · Antigravity CLI 1.6.4 · OpenCode 2.5.1 · Hermes Agent 0.22.4의 TUI.
// 로고는 글자(▛▀)로 쓰면 줄 사이가 벌어지므로 같은 칸을 사각형으로 그린다.
const pix = (w, h, cols, rows, cells) => `<svg class="lg" style="width:${cols}ch;height:${rows * 16}px" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none" shape-rendering="crispEdges">${cells}</svg>`;
const LG = {
  claude: pix(18, 6, 9, 3, `<path fill="#d77757" d="${['   ############   ', '   ##.######.##   ', ' ################ ', '   ############   ', '    # #    # #    ', ''].flatMap((r, y) => [...r].map((c, x) => (c === '#' ? `M${x} ${y}h1v1h-1z` : ''))).join('')}"/>`),
  agy: pix(12, 5, 12, 5, '4,1,f2922e 6,1,f07236 2,2,9ec345 4,2,e2993d 6,2,f67a34 8,2,ef5442 2,3,7cc251 4,3,5ca98f 6,3,746fc3 8,3,995da8 2,4,61c37d 8,4,4a80ea 0,5,67b9f4 2,5,64b6f6 8,5,3883f9 10,5,3d85fc'.split(' ').map((c) => { const [x, y, f] = c.split(','); return `<rect x="${x}" y="${y - 1}" width="2" height="1" fill="#${f}"/>`; }).join('')),
};
// OpenCode의 글자 로고. 앞 네 글자는 회색, 뒤 네 글자는 흰색이다. 한 칸을 위아래 둘로 나눠 그린다
LG.opencode = (() => {
  const rows = ['', '█▀▀█ █▀▀█ █▀▀█ █▀▀▄ █▀▀▀ █▀▀█ █▀▀█ █▀▀█', '█  █ █  █ █▀▀▀ █  █ █    █  █ █  █ █▀▀▀', '▀▀▀▀ █▀▀▀ ▀▀▀▀ ▀  ▀ ▀▀▀▀ ▀▀▀▀ ▀▀▀▀ ▀▀▀▀'];
  rows[0] = `${' '.repeat(33)}▄`;
  const cell = (x, y, h) => `<rect x="${x}" y="${y}" width="1" height="${h}" fill="${x < 19 ? '#808080' : '#fff'}"/>`;
  return pix(39, 8, 39, 4, rows.flatMap((r, y) => [...r].map((c, x) => ({ '█': cell(x, y * 2, 2), '▀': cell(x, y * 2, 1), '▄': cell(x, y * 2 + 1, 1) }[c] ?? ''))).join(''));
})();
// 새 Codex 세션의 옅은 로고. 점자 글자 하나가 가로 2 · 세로 4칸이다
const KNOT = (() => {
  const rows = '           ⣀⣤⣤⣤⣀⣀|        ⣠⣶⣿⣿⣿⣿⣿⣿⣿⣿⣦⣤⣤⣤⣤⣤⣤⡀|      ⢀⣾⣿⣿⠿⠋⠉⠉⢉⣭⣿⣿⣿⣿⣿⠿⣿⣿⣿⣿⣷⣄|     ⣀⣾⣿⣿⠃ ⣀⣴⣾⣿⣿⡿⠟⠋ ⣀⡀ ⠈⠙⢿⣿⣿⣧|  ⣀⣶⣿⣿⣿⣿⡇ ⢸⣿⣿⡿⠛⠉⢀⣠⣴⣿⣿⣿⣷⣦⣀⠈⢻⣿⣿⡇| ⣰⣿⣿⡿⢿⣿⣿⡇ ⢸⣿⣿⢀⣤⣶⣿⣿⣿⠟⠛⠻⣿⣿⣿⣿⣮⣿⣿⡷|⢰⣿⣿⡟⠁⢸⣿⣿⡇ ⢸⣿⣿⣿⣿⠿⠿⣿⣿⣿⣦⣄⡀⠈⠛⠿⣿⣿⣿⣧⡀|⣾⣿⣿⠃ ⢸⣿⣿⡇ ⢸⣿⣿⠋⠁  ⠈⠙⢻⣿⣿⣿⣶⣤⡀ ⠹⢿⣿⣷⡄|⢸⣿⣿⣇ ⠸⣿⣿⣷⣦⣼⣿⣿      ⢸⣿⣿⠻⢿⣿⣿⡇ ⠘⣿⣿⣿|⠈⢿⣿⣿⣦⡀⠈⠛⠿⣿⣿⣿⣿⣄⡀  ⢀⣠⣼⣿⣿  ⣿⣿⡇  ⣿⣿⣿⠇|  ⢻⣿⣿⣿⣷⣦⣀⠈⠙⠻⣿⣿⣿⣶⣶⣿⣿⣿⣿⣿  ⣿⣿⡇ ⣠⣿⣿⣿|  ⢸⣿⣿⡿⢿⣿⣿⣿⣦⣠⣴⣿⣿⣿⡿⠟⠋⢸⣿⣿  ⣿⣿⣷⣴⣿⣿⣿⠃|  ⠘⣿⣿⣷ ⠈⠛⢿⣿⣿⣿⠿⠋⠉ ⣠⣴⣿⣿⣿  ⣿⣿⣿⣿⣿⠟⠁|   ⠻⣿⣿⣿⣤⣀ ⠈⠉ ⢀⣤⣶⣿⣿⣿⠿⠟⠁ ⣰⣿⣿⡟⠋⠁|    ⠈⠿⣿⣿⣿⣿⣶⣾⣿⣿⣿⣿⠟⠋⠁  ⣠⣼⣿⣿⡟|       ⠙⠛⠛⠛⠻⠛⢿⣿⣿⣿⣿⣷⣾⣿⣿⣿⡿⠏|              ⠈⠙⠛⠿⠿⠿⠿⠛⠉'.split('|'), dots = [[0, 0], [0, 1], [0, 2], [1, 0], [1, 1], [1, 2], [0, 3], [1, 3]];
  return `<svg class="knot" viewBox="0 0 66 68" width="33ch"><path d="${rows.flatMap((r, y) => [...r].flatMap((c, x) => dots.map(([a, b], i) => ((c.charCodeAt(0) - 0x2800) >> i) & 1 && c > '\u2800' ? `M${x * 2 + a + 0.15} ${y * 4 + b + 0.15}h.7v.7h-.7z` : ''))).join('')}"/></svg>`;
})();
// Hermes TUI의 머리. 폭이 103칸을 넘으면 글자 로고, 90칸을 넘으면 지팡이 그림이 나온다. 색은 줄마다 다르다
const HERMES = (() => {
  const word = '██╗  ██╗███████╗██████╗ ███╗   ███╗███████╗███████╗       █████╗  ██████╗ ███████╗███╗   ██╗████████╗|██║  ██║██╔════╝██╔══██╗████╗ ████║██╔════╝██╔════╝      ██╔══██╗██╔════╝ ██╔════╝████╗  ██║╚══██╔══╝|███████║█████╗  ██████╔╝██╔████╔██║█████╗  ███████╗█████╗███████║██║  ███╗█████╗  ██╔██╗ ██║   ██║|██╔══██║██╔══╝  ██╔══██╗██║╚██╔╝██║██╔══╝  ╚════██║╚════╝██╔══██║██║   ██║██╔══╝  ██║╚██╗██║   ██║|██║  ██║███████╗██║  ██║██║ ╚═╝ ██║███████╗███████║      ██║  ██║╚██████╔╝███████╗██║ ╚████║   ██║|╚═╝  ╚═╝╚══════╝╚═╝  ╚═╝╚═╝     ╚═╝╚══════╝╚══════╝      ╚═╝  ╚═╝ ╚═════╝ ╚══════╝╚═╝  ╚═══╝   ╚═╝'.split('|'), hero = '          ⢀⣀⡀ ⣀⣀ ⢀⣀⡀|      ⢀⣠⣴⣾⣿⣿⣇⠸⣿⣿⠇⣸⣿⣿⣷⣦⣄⡀| ⢀⣠⣴⣶⠿⠋⣩⡿⣿⡿⠻⣿⡇⢠⡄⢸⣿⠟⢿⣿⢿⣍⠙⠿⣶⣦⣄⡀|  ⠉⠉⠁⠶⠟⠋ ⠉ ⢀⣈⣁⡈⢁⣈⣁⡀ ⠉ ⠙⠻⠶⠈⠉⠉|          ⣴⣿⡿⠛⢁⡈⠛⢿⣿⣦|          ⠿⣿⣦⣤⣈⠁⢠⣴⣿⠿|           ⠈⠉⠻⢿⣿⣦⡉⠁|            ⠘⢷⣦⣈⠛⠃|           ⢠⣴⠦⠈⠙⠿⣦⡄|           ⠸⣿⣤⡈⠁⢤⣿⠇|             ⠉⠛⠷⠄|            ⢀⣀⠑⢶⣄⡀|            ⣿⠁⢰⡆⠈⡿|            ⠈⠳⠈⣡⠞⠁|              ⠈'.split('|');
  const line = { '═': 'M0 7h8M0 9h8', '║': 'M3 0v16M5 0v16', '╔': 'M8 7H3V16M8 9H5V16', '╗': 'M0 7H5V16M0 9H3V16', '╚': 'M3 0V9H8M5 0V7H8', '╝': 'M5 0V9H0M3 0V7H0' }, ink = ['#ffd700', '#ffbf00', '#cd7f32', '#b8860b'];
  const at = (d, x, y) => d.replace(/M(\d+) (\d+)/g, (_, a, b) => `M${+a + x * 8} ${+b + y * 16}`).replace(/H(\d+)/g, (_, a) => `H${+a + x * 8}`).replace(/V(\d+)/g, (_, b) => `V${+b + y * 16}`);
  const logo = word.map((r, y) => `<path fill="${ink[y >> 1]}" d="${[...r].map((c, x) => (c === '█' ? `M${x * 8} ${y * 16}h8v16h-8z` : '')).join('')}"/><path fill="none" stroke="${ink[y >> 1]}" d="${[...r].map((c, x) => (line[c] ? at(line[c], x, y) : '')).join('')}"/>`).join('');
  const dots = [[0, 0], [0, 1], [0, 2], [1, 0], [1, 1], [1, 2], [0, 3], [1, 3]], tone = [2, 2, 1, 1, 0, 0, 1, 1, 2, 2, 3, 3, 3, 3, 3];
  const staff = hero.map((r, y) => `<path fill="${ink[tone[y]]}" d="${[...r].flatMap((c, x) => dots.map(([a, b], i) => (c > '\u2800' && ((c.charCodeAt(0) - 0x2800) >> i) & 1 ? `M${x * 8 + 1 + a * 4} ${y * 16 + 1 + b * 4}h2v2h-2z` : ''))).join('')}"/>`).join('');
  return { logo: `<svg class="hlogo" viewBox="0 0 808 96" style="width:101ch;height:96px" preserveAspectRatio="none">${logo}</svg>`, staff: `<svg class="hstaff" viewBox="0 0 240 240" style="width:30ch;height:240px" preserveAspectRatio="none">${staff}</svg>` };
})();
const HEAD = {
  opencode: () => `<div class="hd">${LG.opencode}</div>`,
  claude: (p) => `<div class="hd lgd">${LG.claude}<div><b>Claude Code</b> <span class="dimm">v2.1.358</span>\n<span class="dimm">Opus 5.6 · Claude Max</span>\n<span class="dimm">~/dev/${p}</span></div></div>`,
  agy: (p) => `<div class="hd lgd ah">${LG.agy}<div><b class="ab">Antigravity CLI 1.6.4</b>\n<span class="ad">mina@example.com (Google AI Pro)</span>\n<span class="ad">Gemini Carbon (High)</span>\n<span class="ad">~/dev/${p}</span></div></div>`,
  hermes: (p) => `<div class="hd"><div class="hw">${HERMES.logo}\n<span class="hm">☤ Nous Research · Messenger of the Digital Gods</span></div><div class="hban"><div class="hr"><b>Hermes Agent</b></div><div class="hm">Nous Research · Messenger of the Digital Gods</div><div class="hr"></div></div><div class="hbx"><div>${HERMES.staff}<b class="hq">qwen4-35b</b><span class="hm"> · Nous Research</span>\n<span class="hm">/Users/mina/dev/${p}</span>\n<span class="hg">Session:</span> <span class="hs0">6dfe6aa2</span></div><div><div class="ht">Hermes Agent v0.22.4 (2026.9.24)</div><span class="hq">▾ <b>Available Tools</b></span>\n${[['browser-use', 'browser_exec'], ['clarify', 'clarify'], ['code_execution', 'execute_code'], ['connections', 'manage_connections'], ['delegation', 'delegate_task'], ['file', 'patch, read_file, search_files, write_file'], ['memory', 'memory'], ['other', 'tool_call, tool_describe, tool_search']].map(([k, v]) => `<span class="hg">${k}:</span> <span class="hv">${v}</span>\n`).join('')}<span class="hm">(and 5 more toolsets…)</span>\n\n<span class="hq">▸ <b>Available Skills</b></span><span class="hm"> (57) in 11 categories</span>\n<span class="hsys">\n<span class="hq">▸ <b>System Prompt</b></span><span class="hm"> — 18,078 chars</span>\n</span>21 tools · 57 skills · <span class="hm">/help for commands</span></div></div></div>`,
  codex: (p) => `<div class="hd"><span class="cb">&gt;_</span> <b>OpenAI Codex</b> <span class="fa">(v0.180.0)</span>\n   <span class="fa">~/dev/${p}</span></div>`,
};
// 입력 줄에서 `/`로 찾는 스킬과 그 설명의 첫머리(docs/spec/04)
const SKILLS = {
  '/ergane-cli': 'Use when the user refers to earlier work or an earlier session, when looking for what was said in an earlier session, when starting a task in a project not seen this session',
  '/ergane-orchestration': "Use when the user asks to run one plan or body of work across several subagents — splitting it into roles, choosing each sub's model from the model table, reviewing what comes back in rounds",
};
const MARK = { claude: '❯', codex: '›', agy: '&gt;', opencode: '', hermes: '<b>❯</b>' };
const HINT = { claude: '', codex: '<q>A</q>sk Codex to do anything', agy: 'Auto mode: edits &amp; safe commands auto-approved (shift+tab to cycle)', opencode: 'Ask anything…', hermes: '<span class="rest"><q>T</q>ry "fix the lint errors"</span><span class="esc"><q>C</q>trl+C to interrupt…</span>' };
const FOOT = {
  claude: (p, n) => `<span class="ctx"><u>${n < 10 ? '○' : '◔'}</u> ${n}%</span><em>⏵⏵ auto mode on</em><span class="cyc"> (shift+tab to cycle)</span><span class="shl"> · <i>1 shell</i></span><span class="esc"> · esc to interrupt</span><span class="shl"> · ↓ to manage</span>`,
  codex: (p) => `<span class="cy">GPT-6.1 Terra high</span> · <span class="cg">~/dev/${p}</span><span class="ct"></span>\n<b>←</b> for agents · <span class="esc"><b>esc</b> to interrupt</span><span class="rest"><b>?</b> for shortcuts</span>`,
  opencode: (p) => `<span class="esc"><b>esc</b> interrupt</span><span class="rest">~/dev/${p}:main</span><span><b>ctrl+p</b> commands</span>`,
  hermes: (p) => `<span class="hl0"><i>─</i> <u>ready</u> │ qwen4 35b │ <span class="h0">4s<span class="w84"> │ voice off</span> │ <s>1 session</s></span><span class="h1"><span class="w72">15.1k/131.1k │ <em>[█░░░░░░░░░] 12%</em> │ 13s │ ✓ 0s<span class="w104"> │ ◷ 1.7s</span><span class="w130"> │ ↑ 35 t/s │ voice off │ <s>1 session</s></span></span><span class="n72">15.1k tok │ <s>1 session</s></span></span></span><i>─</i><span class="h0 hg">~/dev/${p}</span><b class="h1"></b>`,
  agy: () => '<span class="esc">esc to cancel</span><span class="rest">? for shortcuts</span><span class="am"><i>auto</i> · Gemini Carbon · high</span>',
};
const term = (id, h, p = 'harbor', hd = true, pre = '') => `<div class="tt" id="${id}" data-h="${h}"><div class="log">${hd ? HEAD[h](p) : ''}${SMALL ? '' : pre}</div>${h === 'codex' && hd && !pre ? `${KNOT}<div class="lo">Local  <b>⌃x b</b> <span class="fa">cycle</span></div>` : ''}<div class="st"></div>${h !== 'claude' && h !== 'agy' ? '' : '<div class="rl"><span></span></div>'}<div class="inp">${MARK[h]} <span></span><i class="caret"></i><em class="hint">${HINT[h]}</em>${h === 'opencode' ? '<span class="om"><u>Build</u> · <s>Qwen4 35B</s> Ollama · <b>high</b></span>' : ''}</div><div class="ft">${FOOT[h](p, pre ? 24 : 6)}</div></div>`;
// 대화에 쌓이는 줄. 하니스마다 서브 세션에 같은 일(읽기, 검색, 명령, 파일 만들기와 고치기)을 시켜 그 터미널 기록을 재생해 옮긴 것이다. Hermes는 임시 홈의 TUI에서 가짜 모델로 같은 일을 시켰다.
const CL = '⏺\uFE0E', htm = (x) => x.replace(/&/g, '&amp;').replace(/</g, '&lt;'), base = (p) => p.split('/').pop();
const hhmm = (h24) => new Date().toLocaleTimeString('en-US', h24 ? { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' } : { hour: 'numeric', minute: '2-digit' });
const hl = (x) => htm(x).replace(/('[^']*'|"[^"]*")|\b(export|import|from|return|default|if)\b|\b(const|function|type)\b|\b(\d+(?:\.\d+)?)\b/g, (m, a, b, c) => `<i class="${a ? 'hs' : b ? 'hk' : c ? 'hc' : 'hn'}">${m}</i>`);
// 시연에서 고치는 파일의 바뀐 줄: [더함 a · 지움 d · 그대로 c, 줄 번호, 내용]
const CODE = {
  'src/booking/fares.ts': [['c', 14, 'const out = legFare(trip.out, pax);'], ['d', 15, 'const back = baseFare(trip.back);'], ['a', 15, 'const back = legFare(trip.back, pax);'], ['c', 16, 'return out + back;']],
  'src/booking/refund.ts': [['d', 18, 'const paid = order.total;'], ['a', 18, 'const fare = quote(order.trip, order.pax);'], ['a', 19, 'const paid = fare.total;']],
  'src/booking/refund.ts#fee': [['d', 19, 'return paid - order.fee;'], ['a', 19, 'const fee = within(order, 24) ? 0 : order.fee;'], ['a', 20, 'return paid - fee;']],
  'src/api/groups.ts': [['d', 6, 'const seats = find(trip, 1);'], ['a', 6, 'const seats = find(trip, party.size);'], ['a', 7, 'const hold = await holdSeats(seats, party);'], ['a', 8, 'return { hold, seats };']],
  'src/api/bookings.ts': [['d', 31, 'return { total };'], ['a', 31, 'const fares = legs.map(fareOf);'], ['a', 32, 'return { total, fares };']],
  'src/book/BookButton.tsx': [['c', 8, 'return ('], ['d', 9, '<button className="book">'], ['a', 9, '<button className="book primary">'], ['c', 10, '{label}']],
  'src/book/BookPage.tsx': [['c', 1, "import { timetable } from '../api/timetable';"], ['c', 2, "import { BookButton } from './BookButton';"], ['c', 3, ''], ['c', 4, 'export function BookPage() {'], ['c', 5, 'const trips = timetable.today();']],
  'docs/groups.md': [['a', 1, L('# Group bookings', '# 단체 예매')], ['a', 2, L('For parties of 10 or more.', '10명부터 단체로 예매합니다.')], ['a', 3, L('Seats are held for 10 minutes.', '좌석은 10분 동안 잡아 둡니다.')]],
};
const code = (rows, sign = true) => rows.map(([t, n, x]) => `<span class="cl ${t}"><s>${String(n).padStart(3)} </s>${sign ? `<u>${{ a: '+', d: '-' }[t] ?? ' '}</u>` : ''}${hl(x)}</span>`).join(''), lines = (rows, t) => rows.filter((x) => x[0] === t).length;
// 접어서 한 줄로 합치는 도구. Claude Code는 읽기 · 검색 · 명령을, Codex는 읽기와 명령을 합친다
const FOLD = { claude: ['Grep', 'Read', 'Bash'], codex: ['Read', 'Bash'] }, folds = (h, name) => FOLD[h]?.includes(name);
const many = (n, w) => `<b>${n}</b> ${w}${n > 1 ? 's' : ''}`;
const fold = (h, list, on) => {
  const [last, arg] = list.at(-1), n = (k) => list.filter((x) => x[0] === k).length, cmd = n('Bash');
  if (h === 'codex') {
    const one = last === 'Read' ? `Read ${base(arg)}` : `${on === 2 ? 'Running' : 'Ran'} ${arg}`;
    return `▸ ${list.length === 1 ? one : on ? `${list.length} tool calls · ${one}` : cmd === list.length ? `Ran ${cmd} commands` : `Explored files${cmd ? ` · ran ${cmd} command${cmd > 1 ? 's' : ''}` : ''}`}`;
  }
  const say = [n('Grep') && `${on ? 'searching' : 'searched'} for ${many(n('Grep'), 'pattern')}`, n('Read') && `${on ? 'reading' : 'read'} ${many(n('Read'), 'file')}`, cmd && `${on ? 'running' : 'ran'} ${many(cmd, 'shell command')}`].filter(Boolean).join(', ').replace(/^./, (c) => c.toUpperCase());
  return on ? `<span class="dimm">${CL}</span> ${say}…<span class="res sub">⎿ ${last === 'Bash' ? '$ ' : ''}${arg}</span>` : say;
};
// 접지 않는 도구
const HT = { Bash: 'Terminal', Read: 'Read File', Write: 'Write File', Edited: 'Patch' };
// Hermes의 도구 묶음. 도는 도구는 따로 한 묶음이었다가 끝나면 앞 묶음에 합쳐진다
const calls = (list, on) => `<span class="hc0">└─ <i>▾</i> Tool calls (${list.length})</span>${list.map(([name, arg], i) => `<span class="hc1">  ${i < list.length - 1 ? '├' : '└'}─ <i>●${on ? ' ⠞' : ''}</i> <b>${HT[name]}("${arg.replace(/"/g, '&quot;')}")${on ? ' (0.1s)' : ''}</b>${on ? '' : ` <s>(0.${name === 'Bash' ? 2 : 0}s)</s>`}</span>`).join('')}`;
const FACE = ['(¬_¬) contemplating…', '(⌐■_■) brainstorming…', '(◔_◔) analyzing…', 'ಠ_ಠ processing…'];
const AT = { Read: ['Exploring', 'Explored', 'file', ', '], Bash: ['Running', 'Ran', 'command', ' · '], Edit: ['Editing', 'Edited', 'file', ', '] };
const did = (h, name, arg, res = '', on = false) => {
  const file = arg.split('#')[0], rows = CODE[arg] ?? [];
  if (h === 'opencode') return `<span${on ? '' : ' class="dimm"'}>$ ${arg}</span>${res ? `<span class="res">${res}</span>` : ''}`;
  if (h === 'codex') return `<span class="fa">•</span> <b>Edited</b> ${file} (<span class="cp">+${lines(rows, 'a')}</span> <span class="cm">-${lines(rows, 'd')}</span>)${code(rows.filter((x) => x[0] !== 'c'))}<span class="mr">+ Show details</span>`;
  const a = lines(rows, 'a'), d = lines(rows, 'd'), total = +(`${res}`.match(/\d+/)?.[0] ?? rows.length);
  return `<span class="${on ? 'dimm' : 'ok'}">${CL}</span> <b>${name}</b>(${file})${on ? '' : name === 'Write' ? `<span class="res sub lit">⎿ Wrote ${many(total, 'line')} to <b>${file}</b></span>${code(rows, false)}${total > rows.length ? `<span class="res mr">… +${total - rows.length} lines</span>` : ''}`
    : `<span class="res sub lit">⎿ Added ${many(a, 'line')}, removed ${many(d, 'line')}</span>${code(rows)}`}`;
};
// Antigravity의 도구 줄. 이어서 같은 도구를 부르면 한 줄로 합친다
const agy = (kind, list, on) => { const [ing, ed, w, sep] = AT[kind]; return `<span class="${on ? 'ay' : 'ag1'}">${on ? '○' : '●'}</span> <b class="ay">${on ? ing : ed}</b> ${kind === 'Bash' && list.length === 1 ? '' : `${list.length} ${w}${list.length > 1 ? 's' : ''} `}<span class="an">(${list.join(sep)})<span class="xp"> (ctrl+o to expand)</span></span>`; };
// 터미널에서 한글은 두 칸이다. 글자 폭과 두 칸의 차이만큼 벌린다
let gap = 0;
const wide = (root) => {
  if (!gap) { const x = document.createElement('canvas').getContext('2d'); x.font = `100px ${getComputedStyle(root.closest('.tt') ?? root).fontFamily}`; gap = Math.max(0.01, (x.measureText('00').width - x.measureText('가').width) / 100); document.documentElement.style.setProperty('--ko', `${gap}em`); }
  const w = document.createTreeWalker(root, NodeFilter.SHOW_TEXT), list = []; while (w.nextNode()) if (/[ㄱ-ㅎ가-힣]/.test(w.currentNode.data) && !w.currentNode.parentElement.classList.contains('ko')) list.push(w.currentNode);
  list.forEach((n) => { const f = document.createDocumentFragment(); n.data.split(/([ㄱ-ㅎ가-힣]+)/).forEach((x, i) => { if (!x) return; if (i % 2) { const e = document.createElement('span'); e.className = 'ko'; e.textContent = x; f.append(e); } else f.append(x); }); n.replaceWith(f); });
};
// 넘친 대화는 터미널처럼 줄 단위로 위로 올린다. 머리말은 어중간하게 잘리지 않게 통째로 넘긴다. Hermes는 실제처럼 줄 단위로 올리고, 넘친 만큼의 막대를 오른쪽 끝에 그린다.
const roll = (tt) => {
  if (tt) wide(tt);
  const log = tt?.querySelector('.log'), f = log?.firstElementChild; if (!f) return; f.style.marginTop = '';
  const ov = log.scrollHeight - log.clientHeight; if (ov <= 0) return;
  if (tt.dataset.h === 'hermes') { log.classList.add('sb'); log.style.setProperty('--th', `${(100 * log.clientHeight) / log.scrollHeight}%`); f.style.marginTop = `-${Math.ceil(ov / 16) * 16}px`; return; }
  f.style.marginTop = `-${Math.max(Math.ceil(ov / 16) * 16, f.classList.contains('hd') ? f.offsetHeight + 16 : 0)}px`;
};
const TREE = (refund = '') => fr(0, 'src', 'src') + fr(1, 'folder', 'api', '', 'shut') + fr(1, 'folder', 'booking') + fr(2, 'ts', 'fares.ts', 'M') + fr(2, 'ts', 'refund.ts', refund) + fr(2, 'ts', 'trip.ts') + fr(0, 'test', 'tests', '', 'shut') + fr(0, 'json', 'package.json') + fr(0, 'md', 'README.md');

// 짚은 요소나 메모한 줄을 담아 프롬프트 앞에 붙는 묶음(packages/ui payload)
const block = (tag, rows) => `&lt;${tag}&gt;<br>${rows.map(([k, v]) => `${k}: ${v}`).join('<br>')}<br>&lt;/${tag}&gt;<br>`;
class Stop extends Error {}
// 장면은 자기 시계(clock)로 돈다. 멈추면 시계가 서고, 건너뛰면 그 시각까지 기다림 없이 다시 실행한다.
class Stage {
  constructor(el, scene, onEnd, onTick) { this.el = el; this.scene = scene; this.onEnd = onEnd; this.onTick = onTick; this.run = 0; this.still = STILL; this.clock = 0; this.at = 0; this.busy = []; this.paused = false; }
  start(from = 0) { this.stop(); const me = ++this.run; this.done = false; this.clock = from; this.el.classList.toggle('ff', from > 0); this.loop(me).catch((e) => { if (!(e instanceof Stop)) throw e; }); if (!this.still) this.pump(me); }
  tidy() { this.clean?.(); this.clean = null; }
  stop() { this.run++; this.done = true; this.tidy(); const w = this.waiter; this.waiter = null; w?.res(); }
  pause(on) { this.paused = on; this.el.classList.toggle('paused', on); this.settle(); }
  // 건너뛴 직후에는 움직임 없이 마지막 모습만 보인다. 다시 재생할 때 움직임을 켠다
  settle() { if (!this.paused ) requestAnimationFrame(() => requestAnimationFrame(() => { if (!this.paused) this.el.classList.remove('ff'); })); }
  seek(ms) { if (ms < this.clock || this.done) this.start(ms); else { this.el.classList.add('ff'); this.clock = ms; } }
  pump(me) {
    let last = performance.now();
    const f = (t) => {
      if (this.run !== me) return; if (!this.paused) this.clock += Math.max(0, Math.min(100, t - last)); last = t;
      const w = this.waiter; if (w && this.clock >= w.at) { this.waiter = null; w.res(); }
      this.busy = this.busy.filter((b) => b.n.isConnected && !b.n.dataset.off); this.busy.forEach((b) => b.draw());
      this.onTick?.(this.clock); requestAnimationFrame(f);
    };
    requestAnimationFrame(f);
  }
  // 화면 밖에서 기다림 없이 한 번 돌려 장면의 길이를 잰다
  static async length(scene, w, h) {
    const el = document.createElement('div'); el.className = 'app ff'; el.style.cssText = `position:fixed;left:-9999px;top:0;width:${w}px;height:${h}px;visibility:hidden`; document.body.append(el);
    const s = new Stage(el, scene, () => true); s.clock = Infinity; s.run = 1; await s.loop(1); s.tidy(); el.remove(); return s.at;
  }
  async loop(me) {
    this.me = me;
    for (let n = 0; ; n++) {
      this.tidy(); this.at = 0; this.busy = []; if (n) this.clock = 0;
      this.el.innerHTML = this.scene.html() + (this.scene.agent
        // 에이전트가 조작하는 장면의 마우스는 앱의 에이전트 마우스(tabs/browser/agent/AgentCursor.tsx)다. 하니스 색이고, 누르면 원이 퍼진다
        ? `<div class="ptr agent" style="--h:${COLOR[this.scene.agent]}"><svg viewBox="0 0 22 22"><path d="M2 2 L2 17.2 L6.2 13.4 L8.9 19.6 L11.9 18.3 L9.2 12.2 L14.9 12.2 Z"/></svg></div>`
        : '<div class="ptr"><svg viewBox="0 0 24 24"><path d="M5 2.5v17l4.6-4.3 3 6.6 3-1.4-3-6.4h6.2z" fill="#fff" stroke="#111" stroke-width="1.3"/></svg></div>');
      const s = this.api(me), all = () => this.el.querySelectorAll('.tt').forEach(roll); all();
      await s.wait(500);
      await this.scene.run(s);
      if (!this.scene.keep) this.el.querySelectorAll('.tt[id]').forEach((t) => s.idle(`#${t.id}`));
      if (!this.scene.keep) all();
      if (!this.scene.keep) this.el.querySelectorAll('.tab .dot.spin, .row.sel .dot.spin').forEach((d) => { d.outerHTML = dot(d.dataset.h, 'done'); });
      if (this.still) return;
      await s.wait(3000);
      if (this.onEnd && this.onEnd()) return;
    }
  }
  api(me) {
    const root = this.el, live = () => { if (this.run !== me) throw new Stop(); }, still = this.still;
    const q = (x) => root.querySelector(x);
    const wait = async (ms) => { live(); if (still) return; this.at += ms; if (this.clock < this.at) { this.settle(); await new Promise((res) => { this.waiter = { at: this.at, res }; }); } live(); };
    const put = (where, html) => { live(); const t = document.createElement('template'); t.innerHTML = html.trim(); const n = t.content.firstElementChild; if (!root.classList.contains('ff')) n.classList.add('in'); q(where).append(n); return n; };
    const hn = (id) => q(id).dataset.h ?? 'claude', end = (id) => q(`${id} .log`).lastElementChild, secs = (id) => Math.max(1, Math.round((this.at - (q(id).t0 ?? this.at)) / 1000));
    const add = (id, html, cls = '') => {
      const h = hn(id), l = end(id);
      // 합친 도구 줄은 다음 줄이 올 때 접힌다
      if (l?.list && FOLD[h] && l.classList.contains('live')) { l.classList.remove('live'); l.innerHTML = fold(h, l.list); }
      // Antigravity는 답이나 도구 앞에 생각한 시간을 적는다
      if (h === 'agy' && cls === 'ag' && l?.classList.contains('you')) put(`${id} .log`, `<div class="ag an">○ Thought for ${secs(id) + 2}.6s (Reading the task before touching any files.)</div>`);
      if (h === 'agy' && cls === 'ax') put(`${id} .log`, `<div class="an">▸ Thought for ${2 + (secs(id) % 7)}s, ${190 + secs(id) * 11} tokens</div>`);
      const d = put(`${id} .log`, `<div class="${cls}">${html}</div>`); roll(q(id)); return d;
    }, line = add;
    // 입력 줄 위의 선(Claude Code)과 아래 줄(Codex)에 세션 이름이 붙는다
    const named = (tt, n = tt.closest('.group')?.querySelector('.tab.on .nm')?.textContent ?? '') => { const h = tt.dataset.h; if (h === 'claude' && tt.querySelector('.rl')) tt.querySelector('.rl span').textContent = n; if (h === 'codex' && n) tt.querySelector('.ct').textContent = ` · ${n}`; if (h === 'hermes') tt.querySelector('.ft > b').textContent = tt.dataset.n = n; };
    root.querySelectorAll('.tt[data-h=claude]').forEach((tt) => named(tt));
    const tool = async (id, name, arg, res = '', ms = 700) => {
      const h = hn(id), n = q(`${id} .st`); ms = Math.max(ms, 800);
      if (folds(h, name)) {
        let d = end(id); if (!d?.list || !d.classList.contains('live')) { d = add(id, '', `fd live`); d.list = []; }
        d.list.push([name, arg]); d.innerHTML = fold(h, d.list, 2); roll(q(id)); await wait(ms); d.innerHTML = fold(h, d.list, 1); roll(q(id)); await wait(250); return;
      }
      if (h === 'agy') {
        const kind = name === 'Write' ? 'Edit' : name, x = kind === 'Bash' ? arg : base(arg), prev = end(id), d = add(id, agy(kind, [x], true), 'ag');
        n.dataset.verb = { Read: 'Reading file', Bash: 'Running command', Edit: 'Editing files' }[kind]; await wait(ms); delete n.dataset.verb;
        const to = prev?.kind === kind ? prev : d; if (to === prev) d.remove(); to.kind = kind; to.list = [...(to.list ?? []), x]; to.innerHTML = agy(kind, to.list); roll(q(id)); await wait(250); return;
      }
      if (h === 'hermes') {
        const prev = end(id), d = add(id, calls([[name, arg]], true), `htc${prev?.calls ? ' more' : ''}`); await wait(ms);
        const to = prev?.calls && name !== 'Write' ? prev : d; if (to === prev) d.remove(); else d.classList.remove('more'); to.calls = [...(to.calls ?? []), [name, arg]]; to.innerHTML = calls(to.calls); roll(q(id)); await wait(450);
        // 쓴 파일의 바뀐 줄은 답 자리에 먼저 나온다
        if (name === 'Write') { const rows = CODE[arg] ?? [], at = `/Users/mina/dev/harbor/${arg}`; add(id, '<span class="hc0"><i>└─</i> Response</span>'); add(id, `<i>┊</i>    a/${at} → b/${at}<span class="hm">@@ -0,0 +1,${rows.length} @@</span>${rows.map((x) => `<span><u>+${x[2]}</u></span>`).join('')}`, 'hdf'); await wait(300); }
        return;
      }
      const d = add(id, h === 'codex' ? '' : did(h, name, arg, '', true)); if (h === 'codex') d.hidden = true; await wait(ms); d.hidden = false; d.innerHTML = did(h, name, arg, res); roll(q(id)); await wait(450);
    };
    // 도는 동안의 상태 줄. 초는 실제로 센다.
    const busy = (id) => {
      const n = q(`${id} .st`), t0 = this.at, c = hn(id); q(id).t0 = t0; named(q(id)); delete n.dataset.off; if (still) return;
      const draw = () => {
        const t = Math.floor(Math.max(0, Math.min(this.clock, 1e7) - t0) / 1000) + 1, k = `${t}${n.dataset.verb ?? ''}`; if (n.dataset.t === k) return; n.dataset.t = k;
        n.innerHTML = { opencode: () => 'esc', hermes: () => `<span class="hl0"><i>─</i> <span class="hf">${FACE[(t >> 2) % FACE.length]}</span> · ${t}s │ qwen4 35b${t > 2 ? '<span class="w72"> │ 15.1k/131.1k</span><span class="n72"> │ 15.1k tok</span>' : ''}</span><i>─</i><b>${q(id).dataset.n ?? ''}</b>`, agy: () => `<i>${'⣾⣽⣻⢿⡿⣟⣯⣷'[t % 8]}</i> ${n.dataset.verb || 'Generating'}...`, codex: () => `<b>•</b> <span class="fa">Working (${t}s • </span><b>esc</b><span class="fa"> to interrupt)</span>`, claude: () => `${'·✢✳✶✻✽'[t % 6]} Weaving… <span>(${t}s · ↓ ${(t * 0.21).toFixed(1)}k tokens)</span>` }[c]();
      };
      delete n.dataset.t; this.busy.push({ n, draw }); draw(); roll(q(id));
    };
    // 턴이 끝난 모습. Codex는 도중의 줄을 걷고 마지막 답만 남긴다
    const idle = (id) => {
      const n = q(`${id} .st`); if (!n || n.dataset.off || q(id).t0 === undefined) return; n.dataset.off = 1; n.textContent = ''; const h = hn(id), l = end(id), t = secs(id);
      if (!l.classList.contains('you')) {
        if (h === 'claude') add(id, `✻ Worked for ${t}s · done ${hhmm()}${q(id).dataset.sh ? ' · 1 shell still running' : ''}`, 'dimm');
        if (h === 'codex') { let p = l.previousElementSibling; while (p && !p.matches('.you, .hd')) { const x = p; p = p.previousElementSibling; x.remove(); } const w = document.createElement('div'); w.className = 'fa'; w.textContent = `▸ Worked for ${t}s • ${hhmm(true)}`; l.before(w); }
      }
      roll(q(id));
    };
    const type = async (sel, text) => { const n = q(sel); if (still) { n.textContent = text; return; } for (const ch of text) { n.textContent += ch; if (KO && n.closest('.tt')) wide(n); await wait(KO ? 46 : 24); } };
    // 스킬 부르기(Claude Code). 치는 동안 맞는 스킬이 입력 줄 위에 뜨고, 이름이 채워지면 이름만 보라색이 된다
    const skill = async (id, text) => {
      const [name] = text.split(' '), n = q(`${id} .inp span`), box = document.createElement('div'); box.className = 'skl'; q(`${id} .rl`).before(box);
      for (const k of ['/', '/erg', '/ergane-', '/ergane-o']) {
        const found = Object.keys(SKILLS).filter((x) => x.startsWith(k)), list = [...found, ...Object.keys(SKILLS).filter((x) => !found.includes(x))].slice(0, 2);
        box.innerHTML = list.map((x, i) => `<div class="${i ? '' : 'hi'}"><span>${i ? ' ' : '❯'} /${x.startsWith(k) ? `<b>${k.slice(1)}</b>${x.slice(k.length)}` : x.slice(1)}</span><span>${SKILLS[x]}</span></div>`).join('');
        roll(q(id)); await type(`${id} .inp span`, k.slice(n.textContent.length)); await wait(180);
      }
      await wait(350); box.remove(); n.innerHTML = `<u class="sn">${name}</u><span></span>`; roll(q(id)); await wait(250); await type(`${id} .inp span span`, text.slice(name.length));
    };
    const move = async (sel) => { const a = q(sel).getBoundingClientRect(), b = root.getBoundingClientRect(), p = q('.ptr'); if (still) return; const first = p.classList.contains('agent') && !p.style.transform; if (first) p.style.transition = 'none'; p.style.opacity = 1; const k = b.width / root.offsetWidth; p.style.transform = `translate(${(a.left - b.left + Math.min(a.width / 2, 90 * k)) / k}px,${(a.top - b.top + a.height / 2) / k}px)`; if (first) { p.offsetWidth; p.style.transition = ''; } await wait(850); };
    const click = async (sel) => { await move(sel); const p = q('.ptr'); p.classList.add('press'); if (p.classList.contains('agent')) { p.querySelector('.rip')?.remove(); p.insertAdjacentHTML('afterbegin', '<i class="rip"></i>'); } await wait(140); p.classList.remove('press'); await wait(160); };
    return {
      after: (fn) => { this.clean = fn; }, root, q, wait, put, line, type, move, busy, idle,
      click,
      hide: () => { q('.ptr').style.opacity = 0; },
      ask: async (id, text) => {
        if (hn(id) === 'claude' && text.startsWith('/')) await skill(id, text); else await type(`${id} .inp span`, text);
        await wait(350); q(`${id} .inp span`).textContent = ''; line(id, `${MARK[hn(id)]} ${text}`, 'you'); busy(id); await wait(500); },
      tool,
      say: async (id, text, ms = 1100) => { const h = hn(id); add(id, h === 'hermes' ? `<i>┊</i>  ${text}` : `${{ claude: `${CL} `, codex: '<span class="fa">•</span> ' }[h] ?? ''}${text}`, { hermes: 'ans', agy: 'ax', codex: 'sy' }[h] ?? ''); await wait(ms); },
      state: (id, a, time) => {
        const r = q(id), t = q(`#tab-${id.slice(1)} .dot`); if (t) t.outerHTML = dot(t.dataset.h, a, 14);
        if (r) { r.dataset.a = a; r.querySelector('.dot').outerHTML = dot(r.dataset.h, a); if (time) r.querySelector('.tm').textContent = time; }
      },
      // 서브를 뒤에서 기다린다. 기다리는 동안 아래 줄에 `1 shell`이 보인다. 메인은 턴을 끝내고, 하나라도 끝나면 알림이 와서 다시 돈다(ergane-cli 스킬의 `agent check --wait`)
      later: async (id, text) => {
        await tool(id, 'Bash', 'ergane agent check --wait', '', 900); q(id).dataset.sh = 1; add(id, `${CL} ${text}`); await wait(900); idle(id); const t = q('#tab-a .dot'); if (t) t.outerHTML = dot('claude', 'done', 14);
        return () => { const m = q('#tab-a .dot'); if (m) m.outerHTML = dot('claude', 'running', 14); delete q(id).dataset.sh; busy(id); add(id, `<span class="ok">${CL}</span> Background command "${L('Wait for subagents', '서브에이전트 대기')}" completed (exit code 0)`); };
      },
      // 서브가 뜨면 앱은 부른 세션의 칸에, 보이는 탭 바로 오른쪽으로 탭을 열고 화면은 옮기지 않는다. 목록에는 메인 줄의 수로만 보이고, 수를 누르면 펼쳐진다
      sub: (i, h, n, ask = '', time = T.now, model = '') => {
        const on = q('#gbar .tab.on'), t = document.createElement('template'); on.id ||= 'tab-a'; t.innerHTML = bar([dot(h, 'running', 14), n]); t.content.firstElementChild.id = `tab-${i}`; on.after(t.content);
        if (ask) { t.innerHTML = model ? term(`t${i}`, h).replace('Opus 5.6', model) : term(`t${i}`, h); const tt = t.content.firstElementChild; tt.style.display = 'none'; q('#g').append(tt); line(`#t${i}`, `${MARK[h]} ${ask}`, 'you'); busy(`#t${i}`); named(tt, n); }
        const m = q('#a'); if (!m) return; let c = m.querySelector('.subn');
        if (!c) { m.querySelector('.r').insertAdjacentHTML('afterbegin', '<span class="subn">0</span>'); c = m.querySelector('.subn'); }
        c.textContent = +c.textContent + 1; put('#slot', row(i, h, 'running', n, time, 'child')).hidden = !m.dataset.open;
      },
      unfold: async (press = true) => { const m = q('#a'); if (!m) return; if (press) await click('#a .subn'); m.dataset.open = 1; root.querySelectorAll('#slot .row').forEach((r) => { r.hidden = false; }); },
      // 그 세션의 탭을 앞으로. 'a'가 메인이다
      focus: (i) => {
        root.querySelectorAll('#gbar .tab').forEach((t) => t.classList.toggle('on', t.id === `tab-${i}`)); root.querySelectorAll('.side .row.sel').forEach((r) => r.classList.remove('sel')); q(`#${i}`)?.classList.add('sel');
        const b = q('#gbar'), t = b.querySelector('.on'); if (t) b.scrollLeft = t.offsetLeft - (t.offsetParent === b ? 0 : b.offsetLeft) + t.offsetWidth - b.offsetWidth;
        const all = [...root.querySelectorAll('#g > .tt')], me = i === 'a' ? all[0] : q(`#t${i}`); all.forEach((t) => { t.style.display = t === me ? '' : 'none'; }); roll(me);
      },
    };
  }
}

const T = {
  fare: L('fix round-trip fares', '왕복 요금 수정'), refund: L('refund totals', '환불 합계'), now: L('now', '방금'), m: (n) => L(`${n}m`, `${n}분`), h: (n) => L(`${n}h`, `${n}시간`), d: (n) => L(`${n}d`, `${n}일`),
  seat: L('seat map layout', '좌석 배치도'), pay: L('payment retries', '결제 재시도'), group: L('group bookings', '단체 예매'),
};
const WT = [['harbor', 1], ['tide-api', 0]];
const page = (cls = '') => `<div class="web"><div class="t">${L('Harbor Ferries', '하버 페리')}</div>
  <div class="trip"><span>${L('Outbound · Fri 09:20', '가는 편 · 금 09:20')}</span><b>$24</b></div><div class="trip"><span>${L('Return · Sun 17:40', '오는 편 · 일 17:40')}</span><b>$24</b></div>
  <span class="go ${cls}" id="go">${L('Book round trip', '왕복 예매')}</span></div>`;
const bbar = (u, aim = true, ic = 'globe') => `<div class="bbar-wrap"><div class="bbar"><span class="br-ib dis">${chev('left')}</span><span class="br-ib dis">${chev('right')}</span><span class="br-ib">${icon('reload')}</span><span class="url">${icon(ic, 13)}${u}</span>${aim ? '<span class="br-ib" id="aim"><svg class="i" width="16" height="16" viewBox="0 0 24 24"><circle cx="12" cy="12" r="7.5"/><circle cx="12" cy="12" r="2.5"/></svg></span>' : ''}<span class="br-ib">${icon('more')}</span></div></div>`;
// 요소 짚기 상자(tabs/browser/PickLayer.tsx)
const pick = (h, name, el, style) => `<div class="pk-panel ovf" style="${style}"><div class="pk-nub"></div><div class="pk-who"><span class="pk-pickbtn">${dot(h, 'idle', 12)}<span class="nm">${name}</span>${chev('down', 14)}</span><span class="sp"></span><span class="pk-x">${icon('x', 12)}</span></div><div class="note2"><span id="tx"></span><i class="caret"></i></div><div class="pk-foot"><span class="pk-more">${chev('right', 14)}<span>${L('Element info', '요소 정보')}</span><span class="sep"></span><b class="brief">${el}</b></span><span class="sp"></span><span class="pk-send btn2 pri" id="send">${L('Send', '보내기')}</span></div></div>`;
const projects = (rows, tail = '') => wh('harbor') + rows + wh('tide-api') + row('k1', 'codex', 'idle', L('cache layer', '캐시 계층'), T.h(3)) + row('k2', 'claude', 'closed', L('tide model notes', '조석 모델 메모'), T.d(2)) + tail;

// 첫 시연 창은 실제 앱의 기본 창(1440×900, 화면 배율 90%)과 같은 1600×1000으로 그리고, 쓰던 화면처럼 채운다.
const past = (h, items) => items.map(([k, a, b, c], i) => {
  if (k === 'you') return `<div class="you">${MARK[h]} ${a}</div>`;
  if (k === 'say') return `<div class="${h === 'codex' ? 'sy' : ''}">${h === 'codex' ? '<span class="fa">•</span>' : CL} ${a}</div>`;
  if (k === 'end') return `<div class="dimm">✻ ${a}</div>`;
  if (!folds(h, a)) return `<div>${did(h, a, b, c)}</div>`;
  const same = (x) => x?.[0] === 'tool' && folds(h, x[1]); if (same(items[i + 1])) return ''; let n = i; while (same(items[n - 1])) n--; return `<div class="fd">${fold(h, items.slice(n, i + 1).map((x) => x.slice(1)))}</div>`;
}).join('');
const PAST = {
  fares: past('claude', [
    ['you', L('Which fare tests are flaky? Check before we touch the discount.', '요금 테스트 중에 가끔 깨지는 게 뭐야? 할인 고치기 전에 확인해 줘.')],
    ['tool', 'Bash', 'pnpm test fares --repeat 20', L('360 passed, 0 failed', '360 passed, 0 failed')],
    ['say', L('None of them. All 18 fare tests passed 20 times in a row.', '없습니다. 요금 테스트 18개가 20번 연속 통과했습니다.')],
    ['end', 'Worked for 41s · done 2:02 PM'],
    ['you', L('How does a round trip get its price?', '왕복 요금은 어떻게 계산돼?')],
    ['tool', 'Read', 'src/booking/fares.ts', L('Read 148 lines', 'Read 148 lines')],
    ['tool', 'Grep', 'pattern: "legFare|baseFare"', L('Found 9 matches in 4 files', 'Found 9 matches in 4 files')],
    ['say', L('quote() prices each leg and adds them up. The outbound leg goes through legFare(), which knows the passenger type. The return leg calls baseFare() directly, so it never sees a child or a senior.', 'quote()가 편마다 요금을 계산해 더합니다. 가는 편은 승객 유형을 받는 legFare()를 거치지만, 오는 편은 baseFare()를 바로 호출해 어린이나 경로 승객을 구분하지 못합니다.')],
    ['end', 'Worked for 23s · done 2:05 PM'],
  ]),
  book: past('claude', [
    ['you', L('Build the booking page from the timetable data.', '시간표 데이터로 예매 화면을 만들어 줘.')],
    ['tool', 'Read', 'src/api/timetable.ts', L('Read 92 lines', 'Read 92 lines')],
    ['tool', 'Write', 'src/book/BookPage.tsx', L('Wrote 118 lines', 'Wrote 118 lines')],
    ['tool', 'Write', 'src/book/BookButton.tsx', L('Wrote 24 lines', 'Wrote 24 lines')],
    ['say', L('The page lists both legs with their fares and books them together.', '두 편의 요금을 보여 주고 한 번에 예매합니다.')],
    ['end', 'Worked for 2m 8s · done 1:31 PM'],
    ['you', L('Open it and check that a round trip can be booked.', '열어서 왕복 예매가 되는지 확인해 줘.')],
    ['tool', 'Bash', 'ergane browser open localhost:5173/book', 't3'],
    ['tool', 'Bash', 'ergane browser click t3 ref_9', L('Clicked “Book round trip”', '“왕복 예매”를 눌렀습니다')],
    ['say', L('Booked. The confirmation shows both legs and $48 in total.', '예매됐습니다. 확인 화면에 두 편과 합계 $48가 나옵니다.')],
    ['end', 'Worked for 36s · done 1:40 PM'],
  ]),
  group: past('claude', [
    ['you', L('What would group bookings need?', '단체 예매를 넣으려면 뭐가 필요해?')],
    ['tool', 'Bash', 'ergane context', L('… +38 lines', '… +38 lines')],
    ['tool', 'Read', 'src/api/bookings.ts', L('Read 210 lines', 'Read 210 lines')],
    ['say', L('Two parts that do not touch each other: an API that holds seats for 10 or more people, and a form that collects the names.', '서로 독립적인 작업 두 개입니다. 10명 이상의 좌석을 잡아 두는 API와 이름을 입력받는 폼입니다.')],
    ['end', 'Worked for 52s · done 3:18 PM'],
  ]),
  tide: past('codex', [
    ['you', L('Fill the tide table from 2020.', '조석표를 2020년부터 채워 줘.')],
    ['say', L('I will fill it one year at a time.', '한 해씩 채우겠습니다.')],
    ['tool', 'Bash', 'python jobs/backfill.py --year 2020', L('8,784 rows', '8,784 rows')],
    ['tool', 'Bash', 'python jobs/backfill.py --year 2021', L('8,760 rows', '8,760 rows')],
    ['tool', 'Bash', 'python jobs/backfill.py --year 2022', L('8,760 rows', '8,760 rows')],
    ['tool', 'Bash', 'python jobs/backfill.py --year 2023', L('8,760 rows', '8,760 rows')],
    ['say', L('2020 to 2023 are in. Moving on to 2024.', '2020년부터 2023년까지 넣었습니다. 2024년으로 넘어갑니다.')],
  ]),
};
const FIXED = past('claude', [['tool', 'Update', 'src/booking/fares.ts']]);
const more = () => wh('docs-site') + row('d1', 'claude', 'idle', L('intro page', '소개 페이지'), T.h(6)) + row('d2', 'agy', 'closed', L('navigation', '메뉴 구조'), T.d(1)) + row('d3', 'codex', 'closed', L('translation', '번역'), T.d(4));
const recent = () => row('z1', 'codex', 'idle', L('cache layer', '캐시 계층'), T.h(3)) + row('z2', 'claude', 'idle', L('intro page', '소개 페이지'), T.h(6)) + row('z3', 'agy', 'closed', T.seat, T.d(1)) + row('z4', 'codex', 'closed', T.pay, T.d(1)) + row('z5', 'claude', 'closed', L('tide model notes', '조석 모델 메모'), T.d(2));
const hside = (rows) => side(projects(rows, more()), recent());
const col = (a, b) => `<div class="split column"><div class="cell" style="flex-grow:1">${a}</div><div class="gl"></div><div class="cell" style="flex-grow:1">${b}</div></div>`;
const BTREE = (refund = '') => fr(0, 'folder', 'docs', '', 'shut') + fr(0, 'src', 'src') + fr(1, 'folder', 'api') + ['bookings.ts', 'groups.ts', 'timetable.ts'].map((n) => fr(2, 'ts', n)).join('') + fr(1, 'folder', 'book') + ['BookButton.tsx', 'BookPage.tsx'].map((n) => fr(2, 'ts', n)).join('') + fr(1, 'folder', 'booking') + fr(2, 'ts', 'fares.ts', 'M') + fr(2, 'ts', 'refund.ts', refund) + fr(2, 'ts', 'seats.ts') + fr(2, 'ts', 'trip.ts') + fr(0, 'test', 'tests') + ['fares.test.ts', 'groups.test.ts', 'refund.test.ts'].map((n) => fr(1, 'ts', n)).join('') + fr(0, 'json', 'package.json') + fr(0, 'json', 'tsconfig.json') + fr(0, 'md', 'README.md');
const bigpage = () => page().replace('<span class="go', `<div class="trip"><span>${L('Passengers', '승객')}</span><b>${L('1 adult', '성인 1명')}</b></div><div class="trip"><span>${L('Total', '합계')}</span><b>$48</b></div><span class="go`).replace(/<\/div>$/, `<div class="next"><b>${L('Next departures', '다음 출발편')}</b>${[['11:45', 1], ['14:10', 2], ['16:30', 1], ['19:05', 3]].map(([t, p]) => `<div><span>${t}</span><span>${L(`Pier ${p}`, `${p}번 부두`)}</span><span>${L('Seats left', '좌석 있음')}</span></div>`).join('')}</div></div>`);

// 보드 장면의 왼쪽 목록. 카드와 같은 세션 · 상태 · 시각을 보인다
const boardSide = () => {
  const api = L('booking API', '예매 API'), form = L('group form', '단체 예매 폼'), cache = L('cache layer', '캐시 계층'), gap = L('gap report', '누락 구간 보고서'), intro = L('intro page', '소개 페이지'), nav = L('navigation', '메뉴 구조'), seed = L('sample data', '예시 데이터'), links = L('broken links', '깨진 링크');
  return side(wh('harbor') + row('a3', 'agy', 'running', form, T.m(1)) + row('a2', 'codex', 'running', api, T.m(2)) + row('a', 'claude', 'running', T.fare, T.m(3)) + row('a4', 'codex', 'idle', T.pay, T.h(1)) + row('a5', 'agy', 'closed', T.seat, T.h(20))
    + wh('tide-api') + row('b4', 'codex', 'running', cache, T.m(5)) + row('b10', 'opencode', 'running', seed, T.m(7)) + row('b5', 'claude', 'running', gap, T.m(12)) + row('b7', 'claude', 'closed', L('old spec', '이전 명세'), T.h(22))
    + wh('docs-site') + row('b6', 'claude', 'running', intro, T.m(8)) + row('b11', 'hermes', 'running', links, T.m(10)) + row('b8', 'agy', 'idle', nav, T.h(2)) + row('b9', 'codex', 'idle', L('translation', '번역'), T.h(4)),
    row('z3', 'agy', 'running', form, T.m(1)) + row('z2', 'codex', 'running', api, T.m(2)) + row('z1', 'claude', 'running', T.fare, T.m(3)) + row('z4', 'codex', 'running', cache, T.m(5)) + row('z9', 'opencode', 'running', seed, T.m(7)) + row('z6', 'claude', 'running', intro, T.m(8)) + row('z10', 'hermes', 'running', links, T.m(10)) + row('z5', 'claude', 'running', gap, T.m(12)) + row('z7', 'codex', 'idle', T.pay, T.h(1)) + row('z8', 'agy', 'idle', nav, T.h(2)));
};
// 코드 그래프: 배치와 그리기는 앱의 코드(screens/graph)를 묶은 graph.js가 맡는다. 가상 프로젝트의 파일과 관계만 여기서 정한다.
const GFILES = Object.entries({
  'src': 'main.tsx routes.tsx config.ts', 'src/account': 'AccountPage.tsx login.ts profile.ts session.ts passengers.ts', 'src/api': 'bookings.ts client.ts groups.ts refunds.ts router.ts timetable.ts auth.ts errors.ts',
  'src/book': 'BookButton.tsx BookPage.tsx GroupForm.tsx SeatMap.tsx Summary.tsx steps.ts useBooking.ts', 'src/booking': 'fares.ts refund.ts season.ts seats.ts trip.ts hold.ts types.ts', 'src/harbor': 'HarborPage.tsx piers.ts ferries.ts weather.ts delays.ts',
  'src/lib': 'money.ts dates.ts db.ts log.ts cache.ts id.ts', 'src/notify': 'email.ts push.ts templates.ts queue.ts', 'src/pay': 'checkout.ts card.ts receipt.ts retry.ts webhook.ts', 'src/ui': 'Button.tsx Card.tsx Dialog.tsx Field.tsx List.tsx Spinner.tsx Tabs.tsx theme.ts',
  'src/timetable': 'TimetablePage.tsx parse.ts search.ts filter.ts tides.ts', 'src/admin': 'AdminPage.tsx reports.ts export.ts roles.ts', 'scripts': 'seed.ts import-piers.ts backup.ts',
  'tests': 'loyalty.test.ts tickets.test.ts fares.test.ts groups.test.ts refund.test.ts seats.test.ts checkout.test.ts timetable.test.ts login.test.ts parse.test.ts',
}).flatMap(([d, fs]) => fs.split(' ').map((f) => `${d}/${f}`));
// 나머지 폴더는 큰 저장소처럼 채운다. 난수의 씨앗이 정해져 있어 늘 같은 그래프다
const GMORE = { account: 14, admin: 16, alerts: 12, analytics: 22, api: 26, auth: 14, book: 18, crew: 18, db: 24, ferries: 20, harbor: 12, i18n: 10, jobs: 18, lib: 16, loyalty: 14, maps: 16, notify: 12, pay: 20, pricing: 20, reports: 18, search: 16, support: 16, sync: 14, tickets: 18, timetable: 14, ui: 30 };
const GNAMES = 'index service store model schema query mapper guard format events hooks list detail filter sort batch policy limits adapter client worker state view table panel form row chart export import audit history status rules sync'.split(' ');
const GADD = { analytics: 'track.ts', db: 'fareTable.ts', i18n: 'currency.ts', jobs: 'reprice.ts', loyalty: 'points.ts', pricing: 'coupons.ts tax.ts caps.ts', reports: 'revenue.ts', search: 'results.ts', support: 'adjust.ts', tickets: 'print.ts' };
Object.entries(GMORE).forEach(([d, n]) => [...(GADD[d]?.split(' ') ?? []), ...GNAMES.slice(0, n).map((x) => (d === 'ui' ? `${x[0].toUpperCase()}${x.slice(1)}View.tsx` : `${d}-${x}.ts`))].forEach((x) => GFILES.push(`src/${d}/${x}`)));
const GLINKS = (() => {
  const B = 'src/booking/', at = (p) => { const i = GFILES.indexOf(p); if (i < 0) throw Error(p); return i; }, out = new Map();
  const tie = (a, ...to) => to.forEach((b) => { const k = [at(a), at(b)].sort((x, y) => x - y); if (k[0] !== k[1]) out.set(k.join(), k); });
  const dir = (d) => GFILES.filter((f) => f.startsWith(`${d}/`));
  tie(`${B}fares.ts`, 'src/api/bookings.ts', 'src/api/groups.ts', 'src/book/BookPage.tsx', 'src/pay/checkout.ts', `${B}refund.ts`, `${B}trip.ts`, `${B}season.ts`, 'src/lib/money.ts', 'tests/fares.test.ts');
  tie('src/routes.tsx', 'src/main.tsx', 'src/config.ts', 'src/account/AccountPage.tsx', 'src/book/BookPage.tsx', 'src/harbor/HarborPage.tsx', 'src/timetable/TimetablePage.tsx', 'src/admin/AdminPage.tsx');
  tie('src/api/router.ts', ...dir('src/api')); tie('src/lib/db.ts', 'src/api/bookings.ts', 'src/api/refunds.ts', 'src/api/timetable.ts', `${B}seats.ts`, `${B}hold.ts`, 'src/account/profile.ts', 'src/admin/reports.ts', 'src/notify/queue.ts', 'src/pay/webhook.ts', ...dir('scripts'));
  tie('src/lib/log.ts', 'src/api/errors.ts', 'src/pay/retry.ts', 'src/notify/queue.ts', 'src/lib/db.ts', 'src/config.ts'); tie('src/lib/dates.ts', `${B}season.ts`, `${B}trip.ts`, 'src/timetable/parse.ts', 'src/timetable/filter.ts', 'src/harbor/delays.ts', 'src/admin/reports.ts'); tie('src/lib/money.ts', `${B}refund.ts`, 'src/pay/receipt.ts', 'src/book/Summary.tsx', 'src/admin/export.ts');
  tie('src/lib/cache.ts', 'src/api/timetable.ts', 'src/harbor/weather.ts'); tie('src/lib/id.ts', `${B}hold.ts`, 'src/pay/card.ts');
  tie('src/book/BookPage.tsx', 'src/book/BookButton.tsx', 'src/book/SeatMap.tsx', 'src/book/Summary.tsx', 'src/book/GroupForm.tsx', 'src/book/useBooking.ts', 'src/book/steps.ts'); tie('src/book/useBooking.ts', 'src/api/client.ts', 'src/book/steps.ts'); tie('src/book/SeatMap.tsx', `${B}seats.ts`); tie('src/book/GroupForm.tsx', 'src/api/client.ts');
  tie(`${B}types.ts`, `${B}trip.ts`, `${B}seats.ts`, `${B}hold.ts`, `${B}refund.ts`, 'src/book/useBooking.ts', 'src/api/client.ts'); tie(`${B}hold.ts`, `${B}seats.ts`, 'src/api/groups.ts', 'src/api/bookings.ts'); tie('src/api/refunds.ts', `${B}refund.ts`, 'src/pay/card.ts');
  tie('src/pay/checkout.ts', 'src/pay/card.ts', 'src/pay/receipt.ts', 'src/pay/retry.ts', 'src/api/bookings.ts'); tie('src/pay/webhook.ts', 'src/pay/card.ts'); tie('src/notify/email.ts', 'src/notify/templates.ts', 'src/notify/queue.ts', 'src/pay/receipt.ts'); tie('src/notify/push.ts', 'src/notify/queue.ts', 'src/harbor/delays.ts', 'src/notify/templates.ts');
  tie('src/account/AccountPage.tsx', 'src/account/login.ts', 'src/account/profile.ts', 'src/account/passengers.ts', 'src/api/client.ts'); tie('src/account/session.ts', 'src/account/login.ts', 'src/api/auth.ts'); tie('src/harbor/HarborPage.tsx', 'src/harbor/piers.ts', 'src/harbor/ferries.ts', 'src/harbor/weather.ts', 'src/harbor/delays.ts');
  tie('src/timetable/TimetablePage.tsx', 'src/timetable/search.ts', 'src/timetable/filter.ts', 'src/timetable/tides.ts', 'src/api/client.ts'); tie('src/timetable/parse.ts', 'src/api/timetable.ts', 'src/timetable/search.ts'); tie('src/admin/AdminPage.tsx', 'src/admin/reports.ts', 'src/admin/export.ts', 'src/admin/roles.ts'); tie('src/admin/roles.ts', 'src/api/auth.ts');
  const pages = GFILES.filter((f) => /Page\.tsx$|Form\.tsx$/.test(f)); ['Button', 'Card', 'Field', 'List', 'Spinner', 'Tabs', 'Dialog'].forEach((u, n) => { tie(`src/ui/${u}.tsx`, 'src/ui/theme.ts', ...pages.filter((_, i) => (i + n) % 3 !== 0)); }); tie('src/book/BookButton.tsx', 'src/ui/Button.tsx');
  tie('tests/groups.test.ts', 'src/api/groups.ts'); tie('tests/refund.test.ts', `${B}refund.ts`); tie('tests/seats.test.ts', `${B}seats.ts`); tie('tests/checkout.test.ts', 'src/pay/card.ts'); tie('tests/timetable.test.ts', 'src/timetable/search.ts'); tie('tests/login.test.ts', 'src/account/login.ts'); tie('tests/parse.test.ts', 'src/timetable/parse.ts'); tie('scripts/import-piers.ts', 'src/harbor/piers.ts');
  tie(`${B}fares.ts`, ...['pricing/coupons.ts', 'pricing/tax.ts', 'pricing/caps.ts', 'db/fareTable.ts', 'i18n/currency.ts', 'jobs/reprice.ts', 'loyalty/points.ts', 'reports/revenue.ts', 'search/results.ts', 'support/adjust.ts', 'tickets/print.ts', 'analytics/track.ts', 'book/Summary.tsx', 'lib/dates.ts'].map((x) => `src/${x}`));
  tie('tests/loyalty.test.ts', 'src/loyalty/points.ts'); tie('tests/tickets.test.ts', 'src/tickets/print.ts');
  let seed = 7; const rnd = () => (seed = (seed * 16807) % 2147483647) / 2147483647, any = (l, bias = 1) => l[Math.floor(rnd() ** bias * l.length)];
  const hubs = ['src/lib/db.ts', 'src/lib/log.ts', 'src/lib/dates.ts', 'src/lib/money.ts', 'src/db/db-index.ts', 'src/db/db-query.ts', 'src/config.ts', 'src/auth/auth-guard.ts', 'src/i18n/i18n-index.ts', 'src/api/client.ts', 'src/analytics/track.ts', 'src/ui/theme.ts'], names = Object.keys(GMORE);
  names.forEach((d, k) => {
    const own = dir(`src/${d}`).filter((x) => /-[a-z]+\.ts$|View\.tsx$/.test(x)), pals = [names[(k + 3) % names.length], names[(k + 8) % names.length]];
    // 앞쪽 파일일수록 많이 쓰인다. 다른 폴더의 것은 대문 파일로 부른다
    own.forEach((x, i) => { if (i) tie(x, own[0]); for (let n = 0; n < 2 && i > 1; n++) if (rnd() < 0.75) tie(x, any(own.slice(0, i), 2)); if (rnd() < 0.5) tie(x, any(hubs, 1.4)); if (rnd() < 0.22) tie(x, any(dir(`src/${any(pals)}`).filter((y) => y !== x), 2.5)); });
    dir(`src/${d}`).filter((x) => !own.includes(x)).forEach((x) => { if (rnd() < 0.6) tie(x, any(own, 2)); });
  });
  return [...out.values()];
})();
// 펼친 파일(GraphFileResult). 둘러보기의 답(IMPACT · AFFECTED)도 이 관계를 따른 것이다
const FARES = (() => {
  const functions = [['quote', 12], ['legFare', 24], ['baseFare', 38], ['discount', 51], ['passengerType', 64], ['peakRate', 72], ['roundTrip', 84], ['multiLeg', 96], ['openReturn', 110], ['childRate', 122], ['seniorRate', 129], ['groupRate', 136], ['residentRate', 145], ['couponOff', 154], ['vehicleFare', 166], ['cargoRate', 180], ['portFee', 191], ['fuelCharge', 199], ['addTax', 208], ['applyCap', 217], ['explain', 226], ['toCurrency', 240]].map(([name, line]) => ({ name, line })), n = (x) => { const i = functions.findIndex((f) => f.name === x); if (i < 0) throw Error(x); return i; };
  const calls = 'roundTrip>quote openReturn>quote multiLeg>legFare quote>legFare quote>addTax quote>applyCap legFare>baseFare legFare>discount legFare>vehicleFare legFare>portFee baseFare>peakRate baseFare>fuelCharge discount>passengerType discount>couponOff discount>groupRate passengerType>childRate passengerType>seniorRate passengerType>residentRate vehicleFare>cargoRate explain>quote explain>toCurrency addTax>toCurrency'.split(' ').map((c) => { const [a, b] = c.split('>'); return { from: n(a), to: n(b), certain: true }; });
  const links = [['src/api/bookings.ts', 'quote', 'createBooking'], ['src/api/groups.ts', 'quote', 'holdGroup'], ['src/book/BookPage.tsx', 'quote', 'BookPage'], ['src/pay/checkout.ts', 'quote', 'checkout'], ['src/book/Summary.tsx', 'explain', 'Summary'], ['src/search/results.ts', 'roundTrip', 'withFares'], ['src/search/results.ts', 'openReturn', 'withFares'], ['src/jobs/reprice.ts', 'multiLeg', 'repriceAll'], ['src/loyalty/points.ts', 'quote', 'earn'], ['src/reports/revenue.ts', 'explain', 'byRoute'], ['src/tickets/print.ts', 'explain', 'fareLines'], ['src/support/adjust.ts', 'legFare', 'adjustLeg'], ['tests/fares.test.ts', 'quote'], ['tests/fares.test.ts', 'legFare'], ['src/booking/refund.ts', 'legFare', 'refund'],
    ['src/booking/trip.ts', 'multiLeg', 'legsOf'], ['src/lib/money.ts', 'applyCap', 'min'], ['src/lib/dates.ts', 'peakRate', 'isHoliday'], ['src/booking/season.ts', 'peakRate', 'seasonOf'], ['src/pricing/coupons.ts', 'couponOff', 'findCoupon'], ['src/pricing/tax.ts', 'addTax', 'taxFor'], ['src/pricing/caps.ts', 'applyCap', 'capFor'], ['src/db/fareTable.ts', 'baseFare', 'rowFor'], ['src/i18n/currency.ts', 'toCurrency', 'rate'], ['src/analytics/track.ts', 'quote', 'track']];
  return { functions, calls, links: links.map(([path, f, name]) => ({ path, function: n(f), name, certain: true })) };
})();
const IMPACT = ['src/booking/fares.ts:12  function quote', 'src/booking/fares.ts:96  function multiLeg', 'src/booking/refund.ts:17  function refund', 'src/support/adjust.ts:28  function adjustLeg', 'src/api/bookings.ts:31  function createBooking', 'src/api/groups.ts:22  function holdGroup', 'src/pay/checkout.ts:19  function checkout', '… +21 lines'];
const AFFECTED = ['tests/fares.test.ts', 'tests/groups.test.ts', 'tests/loyalty.test.ts', 'tests/refund.test.ts', 'tests/tickets.test.ts'];
const GTREE = () => {
  const shut = (n) => fr(1, 'folder', n, '', 'shut'), dirs = [...Object.keys(GMORE)].sort(), cut = dirs.indexOf('book') + 1;
  return fr(0, 'folder', 'scripts', '', 'shut') + fr(0, 'src', 'src') + dirs.slice(0, cut).map(shut).join('') + fr(1, 'folder', 'booking') + fr(2, 'ts', 'fares.ts', 'M').replace('<div ', '<div id="gfare" ') + ['hold.ts', 'refund.ts', 'season.ts', 'seats.ts', 'trip.ts', 'types.ts'].map((n) => fr(2, 'ts', n)).join('') + dirs.slice(cut).map(shut).join('') + ['config.ts', 'main.tsx', 'routes.tsx'].map((n) => fr(1, 'ts', n)).join('') + fr(0, 'test', 'tests', '', 'shut') + fr(0, 'json', 'package.json') + fr(0, 'md', 'README.md');
};
const graphPage = () => `<div class="graph-page"><canvas></canvas><div class="graph-tools"><span class="graph-ib">${icon('search')}</span><span class="graph-ib" id="gfit">${icon('fit')}</span><span class="graph-ib">${icon('x')}</span></div><div class="graph-head"><div class="graph-title"><h2>harbor</h2><div class="graph-path" id="gpath"></div></div></div><i class="gspot"></i></div>`;
function openGraph(s) {
  const box = s.q('.graph-page'), g = new GRAPH.GraphScene(box.querySelector('canvas')), dirs = [...new Set(GFILES.map(GRAPH.folderOf))], still = () => STILL || s.root.classList.contains('ff');
  g.setStyle('goldenLights'); g.resize(box.clientWidth, box.clientHeight); g.setData({ files: GFILES.map((path) => ({ path, symbols: 6 })), links: GLINKS });
  const lay = GRAPH.createLayout({ folders: Int32Array.from(GFILES, (f) => dirs.indexOf(GRAPH.folderOf(f))), links: Int32Array.from(GLINKS.flat()) }); let frame = 0;
  // 앱의 워커처럼 화면 한 장에 세 번 나아간다. 건너뛰는 중이면 끝까지 돌려 바로 보인다
  const end = () => { while (lay.step()); g.setPositions(lay.at, true); }, grow = () => { if (still()) return end(); let more = true; for (let n = 0; more && n < 3; n++) more = lay.step(); g.setPositions(lay.at); if (more) frame = requestAnimationFrame(grow); };
  grow(); s.after(() => { cancelAnimationFrame(frame); g.dispose(); });
  const jump = () => { if (still()) g.restore(g.view()); }, path = (t) => { s.q('#gpath').textContent = t; };
  return {
    file: (p) => g.fileIndex(p),
    open: (i, f) => { g.openFile(i, f); jump(); path(g.filePath(i)); },
    choose: (n) => { g.selectFunction(n); path(`${g.focused().path} › ${g.functionAt(n).name}`); },
    whole: () => { g.showWhole(); jump(); path(''); },
    // 커서가 갈 자리. 점은 캔버스 안이라 같은 자리에 빈 요소를 둔다
    spot: (i, n) => { const [x, y] = n === undefined ? [g.sx(g.at[i * 2]), g.sy(g.at[i * 2 + 1])] : g.functionSpot(g.focus, n, 1), e = s.q('.gspot'); e.style.left = `${x}px`; e.style.top = `${y}px`; return '.gspot'; },
  };
}

// 탭 줄 '+'의 메뉴(shell/Stage.tsx addTab)로 세션을 연다
async function addSession(s, h) {
  await s.click('#gadd'); const b = s.q('#gadd').getBoundingClientRect(), o = s.root.getBoundingClientRect(), k = o.width / s.root.offsetWidth, x = (b.left - o.left) / k, y = (b.bottom - o.top) / k + 4;
  const it = (n, id = '', more = '') => `<div class="it" ${id && `id="${id}"`}><span class="lb">${n}</span>${more}</div>`, box = (id, left, html) => `<div class="ov ovf mn" id="${id}" style="position:absolute;left:${left}px;top:${y}px">${html}</div>`;
  s.root.insertAdjacentHTML('beforeend', box('mn1', x, it(L('Session', '세션'), 'mns', `<span class="k">${chev('right', 14)}</span>`) + it(L('Terminal', '터미널')) + '<div class="sep"></div>' + it(L('Browser', '브라우저')) + it(L('Mobile', '모바일')) + it(L('Monitor', '모니터'))));
  await s.wait(350); await s.move('#mns'); s.q('#mns').classList.add('hi');
  s.root.insertAdjacentHTML('beforeend', box('mn2', x + s.q('#mn1').offsetWidth + 4, ['claude', 'codex', 'agy', 'opencode', 'hermes'].map((c) => `<div class="it" id="mn-${c}"><span class="ck">${dot(c, 'idle')}</span><span class="lb">${{ claude: 'Claude', codex: 'Codex', agy: 'Antigravity', opencode: 'OpenCode', hermes: 'Hermes' }[c]}</span></div>`).join('')));
  await s.wait(300); await s.move(`#mn-${h}`); s.q(`#mn-${h}`).classList.add('hi'); await s.click(`#mn-${h}`); s.q('#mn1').remove(); s.q('#mn2').remove();
}
const HERO = [
  { name: L('Shared context', '컨텍스트 공유'),
    html: () => app(hside(row('a', 'claude', 'done', T.fare, T.m(2), 'sel') + '<div id="slot"></div>' + row('c', 'agy', 'closed', T.seat, T.d(1)) + row('c2', 'codex', 'closed', T.pay, T.d(1))), WT,
      stage(SMALL ? group('g', bar([dot('claude', 'done'), T.fare, 1]), term('t1', 'claude')) : cells([group('f', bar([dot('claude', 'done'), T.fare, 1]), term('t1', 'claude', 'harbor', true, PAST.fares))], [group('g', bar([icon('file', 14), 'fares.ts (diff)', 1]), diff('d').replace('<div id="d"></div>', dl('ctx', 14, 14, 'const out = legFare(trip.out, pax);') + dl('del', 15, '', 'const back = baseFare(trip.back);') + dl('add', '', 15, 'const back = legFare(trip.back, pax);') + dl('ctx', 16, 16, 'return out + back;')), false)])), right('harbor', 'main', BTREE(), 1)),
    async run(s) {
      s.line('#t1', `❯ ${L('Round-trip fares lose the child discount. Fix it.', '왕복 요금에서 어린이 할인이 빠져. 고쳐 줘.')}`, 'you');
      s.line('#t1', did('claude', 'Update', 'src/booking/fares.ts'));
      s.line('#t1', `${CL} ${L('The discount now applies to both legs. Refunds still use the old total, so that is the next step.', '이제 두 편 모두에 할인이 적용됩니다. 환불은 아직 이전 합계를 쓰고 있어서 그다음에 고치면 됩니다.')}`);
      await s.wait(2000);
      if (!SMALL) { await addSession(s, 'codex'); s.q('#a').classList.remove('sel'); s.put('#slot', row('b', 'codex', 'idle', T.refund, T.now, 'sel')); }
      s.q('#gbar').innerHTML = SMALL ? bar([dot('claude', 'done'), T.fare], [dot('codex', 'running'), T.refund, 1]) : bar([icon('file', 14), 'fares.ts (diff)'], [dot('codex', 'running'), T.refund, 1]);
      s.q('#g').innerHTML = term('t2', 'codex'); s.hide(); await s.wait(600);
      s.state('#b', 'running'); await s.ask('#t2', L('Pick up where Claude left off.', 'Claude가 하던 작업 이어서 진행해'));
      await s.say('#t2', L('I will look up what Claude was working on.', 'Claude가 하던 작업을 찾아보겠습니다.'), 500); await s.tool('#t2', 'Bash', 'ergane context');
      await s.say('#t2', L('Next, the last few turns.', '최근 대화도 확인하겠습니다.'), 500); await s.tool('#t2', 'Bash', 'ergane turns --last 3');
      await s.say('#t2', L('Claude fixed the discount in fares.ts. Refunds still read the old total. Starting there.', 'Claude가 fares.ts에서 할인을 고쳤고, 환불은 아직 이전 합계를 씁니다. 그 부분부터 시작하겠습니다.'), 1600);
      await s.tool('#t2', 'Edited', 'src/booking/refund.ts', '', 700);
      if (!SMALL) { s.q('#tree').innerHTML = BTREE('M'); s.q('#gitn').textContent = 2; }
      await s.wait(500); await s.say('#t2', L('Refunds use the discounted total. 31 tests pass.', '환불도 할인된 합계를 씁니다. 테스트 31개가 통과했습니다.')); s.state('#b', 'done');
    } },
  { name: L('Subagents', '서브에이전트'),
    html: () => app(hside(row('a', 'claude', 'running', T.group, T.now, 'sel') + '<div id="slot"></div>' + row('c', 'claude', 'idle', T.fare, T.m(20)) + row('c2', 'codex', 'closed', T.pay, T.h(5))), WT,
      stage(group('g', bar([dot('claude', 'running'), T.group, 1]), term('t1', 'claude', 'harbor', true, PAST.group))), right('harbor', 'main', BTREE(), 1)),
    async run(s) {
      const api = L('01 booking API', '01 예매 API'), ui = L('02 group form', '02 단체 예매 폼'), doc = L('03 booking guide', '03 예매 안내문');
      await s.ask('#t1', L('Add group bookings. Start subagents: Codex on the API, Antigravity on the form, Hermes on the guide.', '단체 예매 추가하자. 서브에이전트 띄워서 API는 Codex, 폼은 Antigravity, 안내문은 Hermes로 진행해'));
      await s.tool('#t1', 'Bash', `ergane agent start --harness codex --isolate --title "${api}" …`); s.sub('x', 'codex', api, L('Hold seats for groups of 10 or more. Follow plan.md, step 1.', '10명 이상 단체의 좌석을 잡아 두는 API를 만들어. plan.md 1단계대로.')); await s.wait(500);
      await s.tool('#t1', 'Bash', `ergane agent start --harness agy --isolate --title "${ui}" …`); s.sub('y', 'agy', ui, L('Build the group form. Follow plan.md, step 2.', '단체 예매 폼을 만들어. plan.md 2단계대로.')); await s.wait(500);
      await s.tool('#t1', 'Bash', `ergane agent start --harness hermes --isolate --title "${doc}" …`); s.sub('z', 'hermes', doc, L('Write the group booking guide. Follow plan.md, step 3.', '단체 예매 안내문을 써. plan.md 3단계대로.')); await s.wait(500);
      const woke = await s.later('#t1', L('All three are running. I will check each one as it finishes.', '셋 다 띄웠습니다. 끝나는 대로 확인하겠습니다.'));
      await s.click('#tab-x'); s.focus('x'); s.hide(); await s.wait(300);
      await s.say('#tx', L('I will start from the booking API.', '예매 API부터 보겠습니다.'), 350); await s.tool('#tx', 'Read', 'plan.md'); await s.tool('#tx', 'Read', 'src/api/bookings.ts'); await s.tool('#tx', 'Edited', 'src/api/groups.ts');
      await s.say('#tx', L('Now the tests.', '테스트를 돌리겠습니다.'), 300); await s.tool('#tx', 'Bash', 'pnpm test groups', '', 1000); await s.say('#tx', L('Group booking API is ready. 12 tests pass.', '단체 예매 API를 완성했습니다. 테스트 12개가 통과했습니다.'), 900); s.idle('#tx'); s.state('#x', 'done'); await s.wait(900);
      await s.click('#tab-y'); s.focus('y'); s.hide(); await s.say('#ty', L('I will match the booking page.', '예매 화면에 맞춰 만들겠습니다.'), 400); await s.tool('#ty', 'Read', 'plan.md'); await s.tool('#ty', 'Read', 'src/book/BookPage.tsx'); await s.tool('#ty', 'Write', 'src/book/GroupForm.tsx', '', 1000); await s.tool('#ty', 'Bash', 'pnpm test GroupForm', '', 1000);
      await s.say('#ty', L('The form collects names and checks the group size.', '이름을 입력받고 인원수를 확인하는 폼입니다.'), 900); s.idle('#ty'); s.state('#y', 'done');
      await s.click('#tab-z'); s.focus('z'); s.hide(); await s.tool('#tz', 'Read', 'plan.md'); await s.tool('#tz', 'Write', 'docs/groups.md', '', 1000);
      await s.say('#tz', L('The guide covers the group size and the 10-minute hold.', '단체 기준 인원과 10분 좌석 확보를 안내문에 담았습니다.'), 1000); s.idle('#tz'); s.state('#z', 'done');
      await s.click('#tab-a'); s.focus('a'); s.hide(); woke(); await s.wait(500);
      for (const n of ['golden-gate', 'tower-bridge', 'rialto']) await s.tool('#t1', 'Bash', `ergane agent read ${n}`);
      for (const n of ['golden-gate', 'tower-bridge', 'rialto']) await s.tool('#t1', 'Bash', `ergane agent merge ${n}`);
      await s.say('#t1', L('All three parts are in. Group bookings work end to end.', '셋 다 합쳤습니다. 단체 예매 전체 흐름이 동작합니다.')); s.idle('#t1'); s.state('#a', 'done');
    } },
  { name: L('Code graph', '코드 그래프'),
    html: () => SMALL ? app('', WT, graphPage(), '', false) : app(hside(row('a', 'claude', 'done', T.fare, T.m(2), 'sel') + row('c', 'codex', 'idle', T.refund, T.m(30)) + row('c2', 'agy', 'closed', T.seat, T.d(1))), WT,
      stage(group('g', bar([dot('claude', 'done'), T.fare, 1]), term('t1', 'claude', 'harbor', true, PAST.fares))), right('harbor', 'main', GTREE(), 1)),
    async run(s) {
      if (!SMALL) { await s.wait(500); await s.click('#graph'); s.q('#graph').classList.add('on'); s.q('#a').classList.remove('sel'); }
      s.q('.main').className = 'main notabs'; s.q('.tbar')?.remove(); s.q('#layer').innerHTML = graphPage();
      const g = openGraph(s); s.hide(); await s.wait(3400);
      const f = g.file('src/booking/fares.ts');
      if (SMALL) await s.click(g.spot(f)); else { await s.click('#gfare'); s.q('#gfare').classList.add('sel'); }
      g.open(f, FARES); await s.wait(2600);
      const fn = FARES.functions.findIndex((x) => x.name === 'legFare');
      await s.click(g.spot(f, fn)); g.choose(fn); await s.wait(3000);
      await s.click('#gfit'); g.whole(); s.q('#gfare')?.classList.remove('sel'); s.hide(); await s.wait(900);
    } },
  { name: L('Character board', '캐릭터 보드'),
    html: () => app(boardSide(), [['harbor', 0], ['tide-api', 0], ['docs-site', 0]].slice(0, SMALL ? 2 : 3),
      '<div class="home-board-frame"><div class="home-board bd" id="board"></div></div>', '', true),
    async run(s) {
      const c = (sessionId, model, activity, name, timeAgo, closed = false) => ({ sessionId, model, activity, name, timeAgo, closed, hidden: false });
      const w = [
        { workspaceId: 'h', title: 'harbor', cards: [c('fare-1', 'claude', 'running', T.fare, T.m(3)), c('api-22', 'codex', 'running', L('booking API', '예매 API'), T.m(2)), c('form-9', 'agy', 'running', L('group form', '단체 예매 폼'), T.m(1)), c('pay-7', 'codex', 'idle', T.pay, T.h(1)), c('seat-2', 'agy', 'idle', T.seat, T.h(20), true)] },
        { workspaceId: 't', title: 'tide-api', cards: [c('cache', 'codex', 'running', L('cache layer', '캐시 계층'), T.m(5)), c('seed-1', 'opencode', 'running', L('sample data', '예시 데이터'), T.m(7)), c('gap-3', 'claude', 'running', L('gap report', '누락 구간 보고서'), T.m(12)), c('spec-4', 'claude', 'idle', L('old spec', '이전 명세'), T.h(22), true)] },
        { workspaceId: 'd', title: 'docs-site', cards: [c('intro', 'claude', 'running', L('intro page', '소개 페이지'), T.m(8)), c('links-5', 'hermes', 'running', L('broken links', '깨진 링크'), T.m(10)), c('nav-3', 'agy', 'idle', L('navigation', '메뉴 구조'), T.h(2)), c('ko-1', 'codex', 'idle', L('translation', '번역'), T.h(4))] },
      ];
      const b = mountBoard(s.q('#board'), { post() {}, layout: { kind: 'grid', cols: SMALL ? 3 : 5, rows: SMALL ? 2 : 4, scale: 4 } });
      const draw = () => b.update({ windows: w, cardSize: 'medium', hideHint: '' });
      let gone = false; const drop = () => { if (!gone) { gone = true; b.dispose(); } }; if (!STILL) s.after(drop);
      draw(); await s.wait(2600); w[0].cards[1].activity = 'done'; draw(); s.state('#a2', 'done'); s.state('#z2', 'done'); await s.wait(1600);
        w[2].cards[0].activity = 'unknown'; w[1].cards[2].activity = 'failed'; draw(); s.state('#b6', 'unknown'); s.state('#b5', 'failed'); s.state('#z6', 'unknown'); s.state('#z5', 'failed'); await s.wait(1600); w[0].cards[0].activity = 'done'; w[0].cards[2].activity = 'done'; draw(); ['#a', '#a3', '#z1', '#z3'].forEach((x) => s.state(x, 'done')); await s.wait(1400);
        await s.click('#board .card'); drop();
        s.q('.wtab.home').classList.remove('on'); s.q('#wt0').classList.add('on'); s.q('#layer').innerHTML = stage(group('g', bar([dot('claude', 'idle'), T.fare, 1]), term('t1', 'claude', 'harbor', true, PAST.fares + FIXED))); s.line('#t1', `${CL} ${L('The discount now applies to both legs. 18 fare tests pass.', '이제 두 편 모두에 할인이 적용됩니다. 요금 테스트 18개가 통과했습니다.')}`);
        s.q('#a')?.classList.add('sel'); s.state('#a', 'idle'); s.state('#z1', 'idle'); if (!SMALL) s.q('.tbar > .tool:last-child').remove(), s.q('.shell').insertAdjacentHTML('beforeend', right('harbor', 'main', BTREE(), 1)); await s.wait(700); s.hide(); await s.wait(1600);
    } },
  { name: L('Click to request changes', '클릭으로 수정 요청'),
    html: () => app(hside(row('a', 'claude', 'idle', L('booking page', '예매 화면'), T.m(1), 'sel') + row('c', 'codex', 'done', T.refund, T.m(6)) + row('c2', 'claude', 'closed', T.fare, T.h(2))), WT,
      stage(SMALL ? group('g', bar([icon('globe', 14), 'localhost:5173', 1]), `${bbar('localhost:5173/book')}${page()}<div id="t1" class="tt" data-h="claude" hidden><div class="log"></div><div class="st"></div></div>`) : cells([group('g', bar([dot('claude', 'idle'), L('booking page', '예매 화면'), 1]), term('t1', 'claude', 'harbor', true, PAST.book)), 1], [group('p', bar([icon('globe', 14), 'localhost:5173', 1]), `${bbar('localhost:5173/book')}${bigpage()}`, false), 1.15])), right('harbor', 'main', BTREE(), 1)),
    async run(s) {
      await s.click('#aim'); s.q('#aim').classList.add('on'); await s.click('#go'); s.q('#go').classList.add('pickd');
      const g = s.q('#go'), m = s.put('.web', pick('claude', L('booking page', '예매 화면'), 'button.book', `left:28px;top:${g.offsetTop + g.offsetHeight + 14}px`));
      const ask = L('Make this button bigger and green.', '버튼 더 크게 하고 초록색으로 바꿔');
      await s.type('#tx', ask); await s.click('#send'); m.remove(); s.q('#go').classList.remove('pickd'); s.q('#aim').classList.remove('on'); s.hide();
      s.line('#t1', `❯ ${block('ergane-element', [[L('Page', '문서'), 'http://localhost:5173/book'], [L('Selector', '선택자'), 'button.book'], [L('Tag', '태그'), 'button class="book"'], [L('Text', '텍스트'), L('Book round trip', '왕복 예매')], [L('Ref', '참조'), 't3 ref_9']])}${ask}`, 'you'); s.busy('#t1'); s.state('#a', 'running'); await s.wait(900);
      await s.tool('#t1', 'Update', 'src/book/BookButton.tsx'); s.q('#go').classList.add('new');
      await s.say('#t1', L('The booking button is now the primary action.', '예매 버튼을 주 버튼으로 바꿨습니다.'));
    } },
  { name: L('SSH remote', 'SSH 원격'), keep: true,
    html: () => app(side(wh('harbor') + row('a', 'claude', 'done', T.fare, T.m(9), 'sel') + row('c', 'codex', 'closed', T.refund, T.h(2)) + '<div id="slot"></div>' + more(), recent()), [['harbor', 1]], stage(group('g', bar([dot('claude', 'done'), T.fare, 1]), term('t1', 'claude', 'harbor', true, PAST.fares + FIXED))), right('harbor', 'main', BTREE(), 1)),
    async run(s) {
      s.line('#t1', `${CL} ${L('The discount now applies to both legs.', '이제 두 편 모두에 할인이 적용됩니다.')}`); await s.wait(900);
      if (!SMALL) {
        s.put('#slot', wh('tide-api', 'studio-mac')); await s.wait(300); s.put('#slot', row('r', 'codex', 'running', L('backfill tide data', '조석 데이터 백필'), T.m(41))); s.put('#slot', row('r2', 'claude', 'idle', L('gap report', '누락 구간 보고서'), T.h(3))); await s.wait(700);
        await s.click('#r'); s.q('#a').classList.remove('sel'); s.q('#r').classList.add('sel'); s.q('#wt0').classList.remove('on'); s.put('.wtabs', `<span class="wtab on"><span class="hostmark">${icon('host', 13)}</span><span class="nm">tide-api</span><span class="sp"></span><span class="x">${icon('x', 14)}</span></span>`);
        s.q('.ftree').innerHTML = `<div class="rsec">${chev()}<span class="rn">tide-api</span><span class="meta">backfill</span></div>` + fr(0, 'folder', 'data', '', 'shut') + fr(0, 'folder', 'jobs') + fr(1, 'py', 'backfill.py', 'M') + fr(1, 'py', 'gaps.py', 'U') + fr(0, 'test', 'tests', '', 'shut') + fr(0, 'md', 'README.md');
      }
      s.q('#gbar').innerHTML = bar([dot('codex', 'running'), L('backfill tide data', '조석 데이터 백필'), 1]); s.q('#g').innerHTML = term('t2', 'codex', 'tide-api', true, PAST.tide); s.busy('#t2'); s.hide();
      await s.tool('#t2', 'Bash', 'python jobs/backfill.py --year 2024', L('8,784 rows', '8,784 rows'), 900); await s.tool('#t2', 'Bash', 'python jobs/backfill.py --year 2025', L('8,760 rows', '8,760 rows'), 1100);
      await s.say('#t2', L('Two years are loaded. Checking for gaps next.', '2년치를 넣었습니다. 이제 누락 구간을 확인합니다.'));
      s.idle('#t2'); await s.wait(1200); await s.ask('#t2', L('Which gap is the longest?', '제일 긴 누락 구간이 어디야?'));
    } },
];

const TOUR = [
  { name: L('Working context', '작업 컨텍스트'), text: L('Ergane keeps a running summary and the raw conversation of every session in a project. An agent pulls what it needs, when it needs it.', '모든 세션의 대화와 자동으로 갱신되는 프로젝트 요약을 한곳에. 에이전트는 필요할 때 필요한 만큼만 참조.'),
    html: () => app(side(projects(row('a', 'hermes', 'running', T.refund, T.now, 'sel') + row('c', 'claude', 'idle', T.fare, T.d(2)))), WT, stage(group('g', bar([dot('hermes', 'running'), T.refund, 1]), term('t', 'hermes')))),
    async run(s) { await s.ask('#t', L('Why did we stop rounding fares?', '요금 반올림 왜 빼기로 했지?')); await s.tool('#t', 'Bash', 'ergane context', L('… +38 lines', '… +38 lines')); await s.tool('#t', 'Bash', 'ergane turns --last 20', L('… +412 lines', '… +412 lines')); await s.say('#t', L('You decided that with Claude on Monday. Rounding each leg made a round trip cost a cent more than two singles.', '월요일에 Claude와 정하신 내용입니다. 편마다 반올림하니 왕복 요금이 편도 두 장보다 1센트 비싸졌기 때문입니다.')); } },
  { name: L('Memory', '메모리'), text: L('Tell one agent how you work and all of them know. Memories are plain files you can read, edit, and pin.', '작업 방식을 한 번 알려 주면 모든 에이전트에 공유. 직접 편집하고 고정할 수 있는 마크다운 파일.'),
    html: () => app(side(projects(row('a', 'claude', 'running', T.fare, T.now, 'sel') + row('c', 'codex', 'idle', T.refund, T.h(1)))), WT, stage(group('g', bar([dot('claude', 'running'), T.fare, 1]), term('t', 'claude')))),
    async run(s) {
      await s.ask('#t', L('From now on, run the fare tests before you finish. Remember that.', '앞으로 작업 끝내기 전에 요금 테스트 꼭 돌려. 기억해 둬')); await s.tool('#t', 'Bash', 'ergane memory add --scope project --type feedback …', ''); await s.say('#t', L('Saved. Codex and Antigravity will follow it too.', '저장했습니다. Codex와 Antigravity에도 적용됩니다.'), 1300); s.idle('#t');
      if (SMALL) return; s.state('#a', 'done'); await s.click('#memo'); s.q('#memo').classList.add('on'); s.q('#a').classList.remove('sel');
      const m = (t, on = '') => `<div class="mi2 ${on}"><span class="t">${t}</span></div>`, g = (n, c, rows) => `<div class="mem-group"><div class="mem-gh">${n}<span class="n">${c}</span></div>${rows}</div>`;
      s.q('.main').className = 'main notabs'; s.q('.tbar').remove();
      s.q('#layer').innerHTML = `<div class="mem-page"><div class="mem-wrap" style="padding:44px 26px 0"><div class="mem-head"><h2>${L('Memory', '메모리')}</h2></div><div class="mem-cols" style="grid-template-columns:240px 1fr"><div class="mem-list"><div><div class="ui-seg mem-scope"><button>${L('Global', '전역')} <em>14</em></button><button class="on">harbor <em>6</em></button></div></div><div class="mem-rows">${g(L('Pinned', '고정'), 1, m(L('Ask before committing', '커밋 전에 확인받기')))}${g(L('Feedback', '피드백'), 3, m(L('Run fare tests first', '요금 테스트 먼저 실행'), 'on') + m(L('Small commits', '커밋은 작게')) + m(L('No new colors in UI', 'UI에 새 색 금지')))}${g(L('Reference', '참고'), 2, m(L('Timetable source', '시간표 원본 위치')) + m(L('Staging account', '스테이징 계정')))}</div></div><div style="padding:2px 0 0 26px"><div style="font-size:18px;font-weight:600;color:var(--ink)">${L('Run fare tests first', '요금 테스트 먼저 실행')}</div><div style="color:var(--dim);margin:6px 0 16px">${L('Before reporting any work as done', '작업이 끝났다고 알리기 전')}</div>${L('Run <code>pnpm test fares</code> and read the result before saying the work is done.', '작업이 끝났다고 하기 전에 <code>pnpm test fares</code>를 돌리고 결과를 확인한다.')}</div></div></div></div>`;
      s.hide(); await s.wait(1800);
    } },
  { name: L('Code graph', '코드 그래프'), text: L('Ergane maps how your files and functions connect. See the whole project at a glance, and let an agent find what a change affects before making it.', '파일과 함수의 관계를 한눈에. 고치기 전에 영향받는 곳과 돌려야 할 테스트까지 에이전트가 확인.'),
    html: () => app(side(projects(row('a', 'claude', 'running', L('fare rules', '요금 규칙'), T.now, 'sel') + row('c', 'codex', 'idle', T.refund, T.h(1)))), WT, stage(group('g', bar([dot('claude', 'running'), L('fare rules', '요금 규칙'), 1]), term('t', 'claude')))),
    async run(s) {
      await s.ask('#t', L('If I change legFare, what does it affect?', 'legFare 고치면 어디가 영향받아?'));
      await s.tool('#t', 'Bash', 'ergane graph impact src/booking/fares.ts:legFare', IMPACT.join('<br>'), 900);
      await s.tool('#t', 'Bash', 'ergane graph affected src/booking/fares.ts', AFFECTED.join('<br>'), 700);
      await s.say('#t', L('It reaches further than fares. Refunds and support adjustments call it directly, and the booking API, group bookings, checkout, and the booking page go through quote(). I will run these five test files after the change.', '요금 계산에서 끝나지 않습니다. 환불과 상담 조정이 직접 호출하고, 예매 API, 단체 예매, 결제, 예매 화면은 quote()를 거쳐 이어집니다. 고친 뒤 이 테스트 파일 다섯 개를 돌리겠습니다.'), 1800);
    } },
  { name: L('Subagents', '서브에이전트'), text: L('Ask an agent to bring in others. Each opens in its own tab under the parent session, and the parent reads the result.', '대화 중에 다른 에이전트를 실행해 작업 위임. 진행 상황은 별도 탭에서, 결과 확인은 메인 에이전트가.'),
    html: () => app(side(projects(row('a', 'claude', 'running', L('review checkout', '예매 검토'), T.now, 'sel') + '<div id="slot"></div>' + row('c', 'codex', 'idle', T.refund, T.h(1)))), WT, stage(group('g', bar([dot('claude', 'running'), L('review checkout', '예매 검토'), 1]), term('t', 'claude')))),
    async run(s) {
      const n = L('01 checkout review', '01 예매 검토');
      await s.ask('#t', L('Start Codex and Antigravity and have both review checkout.', 'Codex랑 Antigravity 띄워서 예매 코드 리뷰시켜')); await s.tool('#t', 'Bash', `ergane agent start --harness codex,agy --title "${n}" …`, 'golden-gate, tower-bridge');
      s.sub('x', 'codex', n); s.sub('y', 'agy', n); await s.wait(700); const woke = await s.later('#t', L('Both are reviewing.', '둘 다 리뷰 중입니다.')); await s.unfold(); s.hide(); await s.wait(1000); s.state('#x', 'done'); await s.wait(300); woke();
      await s.tool('#t', 'Bash', 'ergane agent read golden-gate', L('… +24 lines', '… +24 lines')); s.state('#y', 'done'); await s.tool('#t', 'Bash', 'ergane agent read tower-bridge', L('… +19 lines', '… +19 lines')); await s.say('#t', L('Both flag the same risk: a double tap can book twice.', '둘 다 같은 문제를 짚었습니다. 두 번 누르면 중복 예매가 될 수 있습니다.'));
    } },
  { name: L('Isolated worktrees', '격리 워크트리'), text: L('Give each subagent its own git worktree so edits never collide. A merge lands completely or not at all.', '서브에이전트마다 별도의 Git 워크트리. 같은 파일도 서로 영향 없이 수정하고, 원하는 결과만 병합.'),
    html: () => app(side(projects(row('a', 'claude', 'running', L('fare rules', '요금 규칙'), T.now, 'sel') + '<div id="slot"></div>')), WT,
      stage(`<div class="split column"><div class="cell" style="flex-grow:.78">${cells([group('p1', bar([icon('file', 14), 'fares.ts (diff)', 1]), diff('d1'), false)], [group('p2', bar([icon('file', 14), 'fares.ts (diff)', 1]), diff('d2'), false)])}</div><div class="gl"></div><div class="cell" style="flex-grow:1">${group('g', bar([dot('claude', 'running'), L('fare rules', '요금 규칙'), 1]), term('t', 'claude', 'harbor', false))}</div></div>`)),
    async run(s) { s.sub('x', 'codex', L('01 per-leg', '01 편별 적용'), '', T.m(4)); s.sub('y', 'agy', L('02 per-child', '02 어린이별 적용'), '', T.m(4)); await s.unfold(false); const add = async (i, rows) => { let n = 14; for (const [c, t] of rows) { s.put(i, dl(c, c === 'add' ? '' : n, c === 'del' ? '' : n, t)); if (c !== 'del') n++; await s.wait(380); } }; await add('#d1', [['ctx', 'const legs = trip.legs;'], ['del', 'return sum(legs) * rate;'], ['add', 'return sum(legs.map(off));']]); s.state('#x', 'done'); await add('#d2', [['ctx', 'const legs = trip.legs;'], ['del', 'return sum(legs) * rate;'], ['add', 'const k = legs.filter(kid);'], ['add', 'return sum(legs) - off(k);']]); s.state('#y', 'done'); await s.ask('#t', L('Merge the Codex one.', 'Codex 걸로 합쳐')); await s.tool('#t', 'Bash', 'ergane agent merge golden-gate', 'src/booking/fares.ts'); await s.say('#t', L('Merged into your folder. Nothing is committed yet.', '작업 폴더에 합쳤습니다. 아직 커밋하지는 않았습니다.')); } },
  { name: L('Orchestration', '오케스트레이션'), text: L('Hand over a plan. The main agent splits it and picks each subagent’s model by difficulty, scores, price, and remaining usage. Another model reviews the result, and what fails goes back to be fixed.', '계획 하나를 여러 서브에이전트로 분배. 난이도, 모델 점수, 가격, 남은 사용량에 맞춘 모델 선택부터 다른 모델의 검토, 수정, 병합까지.'),
    html: () => app(side(projects(row('a', 'claude', 'running', L('seat selection', '좌석 선택'), T.now, 'sel') + '<div id="slot"></div>' + row('c', 'codex', 'idle', T.refund, T.h(1)))), WT, stage(group('g', bar([dot('claude', 'running'), L('seat selection', '좌석 선택'), 1]), term('t', 'claude')))),
    async run(s) {
      const a = L('01 seat inventory', '01 좌석 재고'), b = L('02 seat map', '02 좌석 배치도'), c = L('03 review', '03 검토'), quick = (cmd, res = '') => s.tool('#t', 'Bash', cmd, res, 350);
      await s.ask('#t', L('/ergane-orchestration Build plan.md.', '/ergane-orchestration plan.md 구현 진행해')); await s.tool('#t', 'Bash', 'ergane agent models', 'gpt-6.1-terra standard<br>gemini-4-hydrogen light<br>claude-sonnet-5-6 standard', 900);
      await s.tool('#t', 'Bash', `ergane agent start --harness codex --model gpt-6.1-terra --isolate --title "${a}" …`, 'golden-gate', 450); s.sub('x', 'codex', a);
      await s.tool('#t', 'Bash', `ergane agent start --harness agy --model gemini-4-hydrogen --isolate --title "${b}" …`, 'tower-bridge', 450); s.sub('y', 'agy', b); const woke = await s.later('#t', L('Both parts are being built.', '둘 다 구현 중입니다.')); await s.unfold(); s.hide(); await s.wait(700); s.state('#x', 'done'); await s.wait(500); s.state('#y', 'done'); await s.wait(300); woke();
      await quick('ergane agent merge golden-gate'); await quick('ergane agent merge tower-bridge'); await quick(L('git commit -m "Add seat selection" …', 'git commit -m "좌석 선택 추가" …'));
      await s.tool('#t', 'Bash', `ergane agent start --harness claude --model claude-sonnet-5-6 --title "${c}" …`, 'forth-bridge', 450); s.sub('z', 'claude', c); await s.wait(1400); s.state('#z', 'done');
      await s.say('#t', L('The review found one real bug: a held seat never expires. Sending it back.', '검토에서 버그가 하나 나왔습니다. 잡아 둔 좌석이 해제되지 않습니다. 수정을 맡깁니다.'), 900);
      await quick('ergane agent send golden-gate --prompt …'); s.state('#x', 'running'); await s.wait(1300); s.state('#x', 'done'); await quick('ergane agent merge golden-gate');
      await quick('ergane agent send forth-bridge --prompt …'); s.state('#z', 'running'); await s.wait(1300); s.state('#z', 'done'); await s.wait(400);
      await s.say('#t', L('The fix passed a second review. Ready for you.', '수정분이 재검토를 통과했습니다. 확인해 주세요.'));
    } },
];
// diff 탭(tabs/diff/Body.tsx)
function dl(c, a, b, t) { return `<div class="dt-line dt-${c}" id="${c === 'add' ? 'dl-add' : ''}"><b>${a}</b><b>${b}</b><i>${{ add: '+', del: '−' }[c] ?? ''}</i><span class="dt-code">${t}</span></div>`; }
function diff(id, name = 'src/booking/fares.ts', at = '@@ -14,3 +14,4 @@') { return `<div class="diff-tab diff-root"><div class="dt-head"><span class="dt-path">${name}</span></div><div class="dt-scroll"><div class="dt-body"><div class="dt-file"><div class="dt-hunk">${at}</div><div id="${id}"></div></div></div></div></div>`; }

// 기능 카드: 같은 창의 탭 한 칸을 5:3으로 잘라 크게 보인다.
const crop = (tabs, body) => `<div class="shell">${group('g', tabs, body)}</div>`;
// 탭을 오가는 카드. 보낸 메모는 앱처럼 묶음(packages/ui payload)에 담겨 세션 프롬프트로 들어가고, 세션이 고친 결과가 원래 탭에 보인다.
const tabbed = (tabs, body) => `<div class="shell tabbed">${group('g', tabs, body)}</div>`;
const refundDiff = (add) => diff('d', 'src/booking/refund.ts', `@@ -17,4 +17,${3 + add.length} @@`).replace('<div id="d"></div>', dl('ctx', 17, 17, 'export function refund(order) {') + dl('ctx', 18, 18, '  const paid = order.total;') + dl('del', 19, '', '  return paid;') + add.map((a) => dl(...a)).join('') + '<div id="n"></div>' + dl('ctx', 20, 19 + add.length, '}'));
const report = (title) => `${bbar('docs/report.html', true, 'file')}<div class="web"><div class="t" id="h" style="display:inline-block">${title}</div><div class="trip"><span>${L('Round trips', '왕복')}</span><b>1,204</b></div><div class="trip"><span>${L('Child fares', '어린이 요금')}</span><b>318</b></div><div class="trip"><span>${L('Refunds', '환불')}</span><b>27</b></div></div>`;
async function deliver(s, h, [tag, ...rows], note, [tool, arg], said, after) {
  const show = (n, html) => { [...s.q('#gbar').children].forEach((t, i) => t.classList.toggle('on', i === n)); s.q('#g').innerHTML = html; }, mark = (a) => { s.q('#gbar .dot').outerHTML = dot(h, a); };
  await s.click('#send'); s.q('#n, .pk-panel')?.replaceChildren(); s.q('.pk-panel')?.remove(); s.q('.pickd')?.classList.remove('pickd'); mark('running'); await s.wait(350);
  await s.click('#gbar .tab:nth-child(1)'); s.hide(); show(0, term('t', h, 'harbor', false));
  s.line('#t', `${MARK[h]} ${block(tag, rows)}${note}`, 'you'); s.busy('#t'); await s.wait(1700);
  await s.tool('#t', tool, arg, '', 900); await s.say('#t', said, 1100); s.idle('#t'); mark('done'); await s.wait(500);
  await s.click('#gbar .tab:nth-child(2)'); show(1, after); s.hide(); await s.wait(1200);
}
const CARDS = [
  // 칸 하나에서 시작해 탭을 끌어다 놓을 때마다 갈라지고, 끝에 분할선을 당긴다. 놓일 자리 표시는 앱(shell/Stage.tsx)의 것이다.
  { name: L('Split view', '분할 보기'), text: L('Drag a tab to the edge to split the window. Keep sessions, terminals, browsers, and files side by side.', '탭을 가장자리로 끌어 화면 분할. 세션, 터미널, 브라우저, 파일을 나란히.'),
    html: () => `<div class="shell sv"><div class="split"><div class="cell" id="c1" style="flex-grow:1">${group('g', bar([dot('claude', 'running'), T.fare, 1], [icon('globe', 14), 'localhost:5173'], [icon('term', 14), 'zsh']), term('t', 'claude', 'harbor', false))}</div><div class="gl" id="l1" hidden></div><div class="cell" id="c2" style="flex-grow:0"><div class="split column"><div class="cell" id="c3" style="flex-grow:1">${group('q', bar([icon('globe', 14), 'localhost:5173', 1]), bbar('localhost:5173/book', false) + page('new'), false)}</div><div class="gl" id="l2" hidden></div><div class="cell" id="c4" style="flex-grow:0">${group('p', bar([icon('term', 14), 'zsh', 1]), '<div class="tt"><div class="log" id="z"></div></div>', false)}</div></div></div></div></div>`,
    async run(s) {
      const W = s.root.offsetWidth, H = s.root.offsetHeight, p = s.q('.ptr'), at = (n, x, y) => { n.style.transform = `translate(${x}px,${y}px)`; };
      const drag = async (x, y, zone, drop) => {
        const tab = s.q('#gbar .tab:nth-child(2)'); await s.move('#gbar .tab:nth-child(2)'); p.classList.add('press');
        const g = tab.cloneNode(true), [x0, y0] = p.style.transform.match(/[\d.]+/g) ?? [0, 0]; g.className = 'tab tab-ghost'; at(g, +x0 + 12, +y0 + 10); s.root.append(g); tab.classList.add('dragging'); await s.wait(250);
        at(p, x, y); at(g, x + 12, y + 10); await s.wait(520); const z = document.createElement('div'); z.className = 'drop-zone'; z.style.cssText = zone; s.root.append(z); await s.wait(900);
        z.remove(); g.remove(); tab.remove(); p.classList.remove('press'); drop(); await s.wait(700);
      };
      s.busy('#t'); await s.tool('#t', 'Update', 'src/booking/fares.ts');
      await drag(W * 0.78, H * 0.55, 'left:50%;top:26px;width:50%;bottom:0', () => { s.q('#l1').hidden = false; s.q('#c2').style.flexGrow = 1; });
      await drag(W * 0.76, H * 0.8, 'left:50%;top:calc(50% + 13px);width:50%;bottom:0', () => { s.q('#l2').hidden = false; s.q('#c4').style.flexGrow = 0.62; });
      for (const x of ['<span class="ok">➜</span> harbor pnpm dev', 'ready in 214 ms']) { s.put('#z', `<div>${x}</div>`); await s.wait(350); }
      at(p, W / 2 - 4, H * 0.45); await s.wait(800); p.classList.add('press'); await s.wait(150); s.q('#c1').style.flexGrow = 0.76; at(p, W * 0.432 - 4, H * 0.45); await s.wait(700); p.classList.remove('press'); s.hide();
      await s.say('#t', L('Fixed on both legs.', '두 편 모두 고쳤습니다.'));
    } },
  { name: L('Search everything', '통합 검색'), text: L('⌘K finds sessions, past conversations, files, and commands.', '세션, 지난 대화, 파일, 명령까지 ⌘K 하나로.'),
    html: () => `<div class="shell">${group('g', bar([dot('codex', 'done'), T.refund, 1]), term('t', 'codex'))}<div class="search-scrim"><div class="spot ovf"><div class="q has">${icon('search', 20)}<span><span id="q"></span><i class="caret"></i></span></div><div class="res" id="r"></div></div></div></div>`,
    async run(s) { await s.type('#q', L('refund', '환불')); const o = async (g, ic, a, b, e, c = '') => { s.put('#r', `<div class="st">${g}</div>`); s.put('#r', `<div class="it ${c}">${ic}<span class="t"><b>${a}</b><small>${b}</small></span><span class="w2">${e}</span></div>`); await s.wait(160); }; await o(L('Sessions', '세션'), dot('codex', 'done', 17), T.refund, 'harbor', T.m(3), 'on'); await o(L('Conversations', '대화'), icon('chat', 17), T.fare, L('… refunds still use the old total …', '… 환불은 아직 이전 합계를 쓰고 …'), T.m(9)); await o(L('Files', '파일'), icon('file', 17), L('refund.ts', '환불-규정.md'), L('harbor/src/booking', 'harbor/docs'), ''); } },
  { name: L('Review diffs', 'Diff 리뷰'), text: L('Leave a note on a changed line and the session picks it up and fixes it.', '변경된 줄에 메모를 남겨 바로 수정 요청.'),
    html: () => tabbed(bar([dot('codex', 'done'), T.refund], [icon('file', 14), 'refund.ts (diff)', 1]), refundDiff([['add', '', 19, '  return paid - order.fee;']])),
    async run(s) {
      const note = L('Fees are refundable within 24 hours.', '24시간 이내면 수수료도 환불해야 돼');
      await s.click('#dl-add'); s.put('#dl-add', `<span class="dt-plus dt-open">${icon('minus', 12)}</span>`); s.put('#n', `<div class="dt-cmt"><div class="dt-frow dt-add"><div class="dt-note ovf" style="width:94%"><div class="note2" style="margin:9px 9px 0"><span id="tx"></span><i class="caret"></i></div><div class="dt-foot"><span class="dt-pick">${dot('codex', 'done', 14)}<span class="dt-nm">${T.refund}</span>${chev('down', 14)}</span><span class="dt-sp"></span><span class="btn2">${L('Cancel', '취소')}</span><span class="btn2 pri" id="send">${L('Send', '보내기')}</span></div></div></div></div>`); await s.type('#tx', note);
      await deliver(s, 'codex', ['ergane-diff-note', [L('File', '파일'), 'src/booking/refund.ts'], [L('Lines', '줄'), L('19-19 (new file)', '19-19 (새 파일 쪽)')], [L('Code', '코드'), 'return paid - order.fee;']], note, ['Edited', 'src/booking/refund.ts#fee'], L('Fees are now refunded within 24 hours.', '이제 24시간 안에는 수수료도 환불됩니다.'),
        refundDiff([['add', '', 19, '  const fee = within(order, 24) ? 0 : order.fee;'], ['add', '', 20, '  return paid - fee;']]));
    } },
  { name: L('Built-in GitHub', 'GitHub 연동'), text: L('Read, review, and merge pull requests without leaving the app.', 'PR 확인부터 리뷰, 병합까지 앱 안에서.'),
    html: () => crop(bar([icon('pr', 14), L('#48 Child discount', '#48 어린이 할인'), 1]), `<div class="prtab"><div class="prw" style="padding:22px 24px"><div class="prh"><h1 style="font-size:20px">${L('Apply child discount to both legs', '두 편 모두에 어린이 할인 적용')} <span class="num">#48</span></h1><div class="prm"><span class="st-open" id="st">${icon('pr', 13)}Open</span><b>mina</b><code>fare-fix</code> → <code>main</code></div></div><div class="prc" style="margin-top:16px;gap:14px"><div class="prmain"><div class="box"><div class="bh"><b>mina</b><span class="dim">${L('2 hours ago', '2시간 전')}</span></div><div class="bb">${L('Refunds now read the discounted total.', '환불도 할인된 합계를 쓴다.')}</div></div><div class="tlx pending" id="c" style="margin-bottom:12px">${icon('clock', 15)}<span><b>${L('Some checks haven’t completed yet', '일부 검사 진행 중')}</b> · build · test</span></div><span class="btn" id="mg">Merge pull request</span></div></div></div></div>`),
    async run(s) { await s.wait(1300); s.q('#c').className = 'tlx passed'; s.q('#c').innerHTML = `${icon('check', 15)}<span><b>${L('All checks have passed', '모든 검사 통과')}</b> · build · test</span>`; await s.wait(700); await s.click('#mg');
      s.q('.shell').insertAdjacentHTML('beforeend', `<div class="scr" style="position:absolute"></div><div class="ov ovf dlg" style="position:absolute;top:26%"><h4>${L('Merge pull request #48?', 'PR #48을(를) 병합할까요?')}</h4><p>${L('Merge method: Squash and merge', 'Squash and merge 방식으로 병합합니다.')}</p><div class="bt"><span class="btn2">${L('Cancel', '취소')}</span><span class="btn2 pri" id="mgok">Merge pull request</span></div></div>`);
      await s.wait(700); await s.click('#mgok'); s.root.querySelectorAll('.scr, .dlg').forEach((n) => n.remove()); s.q('#st').innerHTML = `${icon('pr', 13)}Merged`; s.q('#mg').remove(); } },
  { name: L('Agents that browse', '브라우저 조작'), agent: 'claude', text: L('Agents open pages, click through them, and check their own work.', '페이지를 직접 열고 클릭하며 결과를 확인하는 에이전트.'),
    html: () => crop(bar([icon('globe', 14), 'localhost:5173', 1]).replace('class="tab on"', 'class="tab on agent" style="--agent-harness:#d97757"'), `${bbar('localhost:5173/book')}<div class="agent-summary-band"><i class="agent-summary-dot" style="background:#d97757"></i><span class="agent-summary-text" id="d">${L('Opening the booking page', '예매 화면 여는 중')}</span><span class="agent-summary-cut" style="line-height:22px">${L('Stop agent control', '제어 중지')}</span></div>${page('new')}`),
    async run(s) { await s.wait(900); s.q('#d').textContent = L('Checking the fares', '요금 확인 중'); await s.move('.trip'); await s.move('.trip:nth-of-type(3)'); s.q('#d').textContent = L('Booking a round trip', '왕복 예매 중'); await s.click('#go'); s.q('#go').textContent = L('Booked', '예매 완료'); s.q('#d').textContent = L('Checking the confirmation', '예매 결과 확인 중'); await s.wait(1200); } },
  { name: L('Mobile screens', '모바일 화면'), big: 560, text: L('Keep an iOS simulator or Android Emulator next to your agent.', 'iOS 시뮬레이터와 Android 에뮬레이터를 에이전트와 한 화면에.'),
    html: () => { const list = (c, id) => `<div class="mob-phone ${c}"><div class="ph"><b>${L('Departures', '출발편')}</b>${[['09:20', 3], ['11:45', 1], ['14:10', 2], ['17:40', 3], ['19:05', 1]].map(([t, n], i) => `<div class="d" ${i ? '' : `id="${id}"`}>${t} · ${L(`Pier ${n}`, `${n}번 부두`)}</div>`).join('')}</div></div>`; return `<div class="shell"><div class="duo">${list('ios', 'p')}${list('and', 'p2')}</div></div>`; },
    async run(s) { for (const p of ['#p', '#p2']) { await s.wait(500); await s.click(p); s.q(p).classList.add('hit'); } } },
  { name: L('Live monitor', '모니터'), big: 560, text: L('Ask an agent to chart a long job and watch it move.', '오래 걸리는 작업의 진행 상황을 실시간 차트로.'),
    html: () => crop(bar([dot('codex', 'running'), L('backfill', '데이터 백필')], [icon('chart', 14), L('Monitor', '모니터'), 1]), '<div class="mon-root"><div class="mon"></div></div>'),
    async run(s) {
      // 카드와 차트는 앱의 모니터 코드(monitor.js)가 그린다. 여기서는 에이전트가 넣는 항목(spec/02 6.9절)만 바꾼다
      const box = s.q('.mon'), m = MONITOR.mountMonitor(box, box.clientWidth - 32); s.after(m.dispose);
      const rate = [820, 910, 870, 1010, 1080, 1040, 1190, 1150, 1260, 1230, 1340, 1310, 1420, 1390, 1480, 1460, 1530, 1500, 1580, 1610, 1590, 1660], last = [700, 720, 760, 740, 790, 810, 800, 840, 830, 870, 860, 880, 900, 890, 920, 910, 940, 930, 950, 960, 955, 970], gaps = [[24, 18, 31, 12, 9], [2, 3, 5, 4, 6]];
      // 앱의 상태 색(app.css의 --run · --done · --quiet · --wait)을 항목의 color로 넣는다. 누락 구간은 줄어들수록 빨강, 노랑, 초록이 된다
      const RUN = '#5cc8ff', DONE = '#5fd38d', WARN = '#f2b544', BAD = '#ff5f57', left = (v) => (v >= 15 ? BAD : v >= 8 ? WARN : DONE);
      const items = (i) => {
        const at = { updatedAt: new Date().toISOString(), watch: { every: 5, cmd: 'python jobs/progress.py' } }, done = 3400 + i * 900, line = (v) => v.slice(i, i + 11).map((y, k) => [i + k, y]);
        return [
          { key: 'backfill', kind: 'progress', title: L('Tide data backfill', '조석 데이터 백필'), value: done, max: 14000, color: RUN, label: L(`about ${12 - i} min left`, `약 ${12 - i}분 남음`), ...at },
          { key: 'rate', kind: 'line', title: L('Rows per minute', '분당 행 수'), series: [{ label: L('This run', '이번 실행'), color: RUN, points: line(rate) }, { label: L('Last run', '지난 실행'), points: line(last) }], xLabel: L('min', '분'), yLabel: L('rows', '행'), ...at },
          { key: 'files', kind: 'donut', title: L('Files', '파일 처리'), slices: [{ label: L('Done', '완료'), value: 90 + i * 22, color: DONE }, { label: L('Queued', '대기'), value: 262 - i * 21, color: WARN }, { label: L('Retrying', '재시도'), value: 14 - i, color: BAD }], ...at },
          { key: 'gaps', kind: 'bar', title: L('Gaps by year', '연도별 누락 구간'), bars: gaps[0].map((g, k) => { const value = Math.round(g + (gaps[1][k] - g) * (i / 11)); return { label: `${2021 + k}`, value, color: left(value) }; }), unit: L('gaps', '건'), ...at },
          { key: 'log', kind: 'text', title: L('Latest log', '최근 로그'), text: [0, 1, 2].map((k) => `${new Date(Date.UTC(2024, 7 + i + k)).toISOString().slice(0, 7)}  ${(720 + ((i + k) * 7) % 24).toLocaleString()} rows  ok`).join('\n'), ...at },
        ];
      };
      for (let n = 1; n <= 5; n++) { m.update(items(0).slice(0, n)); await s.wait(160); }
      for (let i = 1; i <= 11; i++) { await s.wait(750); m.update(items(i)); if (i === 5 && !STILL) box.scrollTo({ top: box.scrollHeight, behavior: s.root.classList.contains('ff') ? 'instant' : 'smooth' }); }
      await s.wait(500);
    } },
  { name: L('Usage at a glance', '사용량'), big: 560, text: L('See what is left on each subscription and when it resets.', '구독별 남은 사용량과 초기화 시각을 한눈에.'),
    html: () => `<div class="shell"><aside class="side" style="width:100%;height:100%;border:0"><div class="list" style="padding-top:14px">${projects(row('a', 'claude', 'running', T.fare, T.m(3), 'sel') + row('b', 'codex', 'done', T.refund, T.m(6)) + row('c', 'agy', 'idle', T.seat, T.h(1)))}</div><div class="sfoot" style="position:relative;height:52px;zoom:1.35"><div class="usage" style="gap:14px"><span id="u0">${unit('claude', 81)}</span><span id="u1">${unit('codex', 62)}</span><span id="u2">${unit('agy', 44)}</span></div><span class="sp"></span><span class="ib">${icon('gear')}</span><div class="ovf usage-tip" id="tip" style="position:absolute;bottom:46px;left:10px;padding:8px 12px;border-radius:8px;font-size:12px;color:var(--fg)" hidden></div></div></aside></div>`,
    async run(s) { const d = [['Claude', 81, 74, L('Resets in 3h 42m', '3시간 42분 후 초기화')], ['Codex', 62, 90, L('Resets in 2h 15m', '2시간 15분 후 초기화')], ['Antigravity', 44, 58, L('Resets in 1h 8m', '1시간 8분 후 초기화')]]; for (let i = 0; i < 3; i++) { await s.move(`#u${i}`); const t = s.q('#tip'); t.hidden = false; t.style.left = `${10 + i * 62}px`; t.innerHTML = `<div class="h">${d[i][0]}</div><div>5h - ${d[i][1]}% | 1w - ${d[i][2]}%</div><div>${d[i][3]}</div>`; await s.wait(1300); } } },
  { name: L('HTML viewer', 'HTML 뷰어'), text: L('Open pages your agent wrote and point at what should change.', '에이전트가 만든 HTML을 열고 클릭으로 수정 요청.'),
    html: () => tabbed(bar([dot('agy', 'done'), L('fare report', '요금 보고서')], [icon('globe', 14), 'report.html', 1]), report(L('Fare report', '요금 보고서'))),
    async run(s) {
      const note = L('Add the month here.', '여기 월도 표시해');
      await s.click('#aim'); s.q('#aim').classList.add('on'); await s.click('#h'); s.q('#h').classList.add('pickd'); s.put('.web', pick('agy', L('fare report', '요금 보고서'), 'h1', 'left:28px;top:76px')); await s.type('#tx', note);
      await deliver(s, 'agy', ['ergane-element', [L('Page', '문서'), 'docs/report.html'], [L('Line', '줄'), 12], [L('Selector', '선택자'), 'h1'], [L('Tag', '태그'), 'h1'], [L('Text', '텍스트'), L('Fare report', '요금 보고서')], [L('Ref', '참조'), 't4 ref_2']], note, ['Edit', 'docs/report.html'], L('The title now shows the month.', '제목에 월을 넣었습니다.'), report(L('Fare report, December', '12월 요금 보고서')));
    } },
];
