#!/usr/bin/env node
/*
 * agentbridge-memory — hook 호출 시 ir.json을 markdown으로 렌더해 stdout JSON 출력.
 *
 * M3 M 청크 — architecture §14.8/§14.9. claude/codex/agy(Antigravity) 세 CLI의 hook 시스템이
 * 호출하는 헬퍼 binary. CLI host에 따라 출력 protocol이 다르다:
 *
 *   claude/codex: `{ hookSpecificOutput: { hookEventName, additionalContext }, suppressOutput: true }`
 *   agy:          (agy 1.0.0 — 검증 필요) 동일 protocol 가정. 미동작 시 라이브 테스트 후 갱신.
 *
 * Node CJS plain script — 빌드 X, ASAR unpack X. electron-builder `asarUnpack: resources/**`로
 * 패키지 안 .app/Contents/Resources/bin/agentbridge-memory.js로 들어간다 (M4 패키징 단계 검증).
 * dev에서는 <repo>/resources/bin/agentbridge-memory.js 그대로 실행.
 *
 * Hook command 형식 (0.5.0 A-3에서 동결):
 *   `<런타임> <abs-path> inject --agent <claude|codex|agy> --event <name>`
 *
 * 커맨드에 저장소 구조가 들어가지 않는다. 신원은 spawn 때 심는 AGENTBRIDGE_WS_DIR이 나르고,
 * 장기 메모리 폴더는 이 파일의 위치(<루트>/bin/)에서 계산한다. 그래서 폴더를 옮기거나 이름을
 * 바꿔도 커맨드가 그대로이고, codex 훅 신뢰가 다시 뜨지 않는다.
 *
 * 변수가 없으면 우리 앱 밖에서 켠 세션이므로 빈 컨텍스트로 조용히 끝낸다.
 */

'use strict'

// @agentbridge-helper-version 0.8.0
// (단일 설치 버전 비교용 — 이 파일을 수정하면 반드시 버전을 올릴 것)

const fs = require('fs')
const path = require('path')

// 코어 단일 소스. esbuild가 빌드 때 이 require를 인라인한다(옵션 나) — 런타임 헬퍼 옆엔
// node_modules가 없어 require('@agentbridge/core')가 불가하다.
const { extractSessionIdFromStdin, extractInvocationNum } = require('../src/globalInject')
const { getGlobalDir, profileIndexPath } = require('../src/globalPaths')
const { resolveProfile, syncProfileIndex } = require('../src/globalStore')
const { resolveProjectProfileId } = require('../src/gitRemote')
// 다섯 턴 블록 (spec §3). 카운터는 세션 폴더에 있다 — 병렬 세션이 서로 턴을 훔치지 않게.
const { readTurnCount, bumpTurnCount, isProposalTurn } = require('../src/turnCounter')
const { wrapInjectedContext } = require('../src/contextTag')
// 이 창의 실행 문자열은 스킬과 같은 출처에서 나온다 — 어긋나면 승인 창이 뜬다.
const { renderRunPrefix } = require('../src/skillTemplate')

// claude/codex/agy 모두 stdout JSON의 `hookEventName`이 *호출된 hook event 이름과 정확히 일치*
// 해야 한다. 일치 안 하면 CLI host가 "expected X but got Y" 에러로 hook을 거부 (claude는 warning,
// codex는 fatal일 수 있음 — spawn 후 자발 종료 가능성).
//
// 따라서 helper는 *고정값 emit 금지* — hookInstaller가 등록한 hook command에 `--event <name>`을
// 박아 helper가 그 값을 그대로 emit하도록 한다.
//
// agent별 *허용 가능한 이벤트* 화이트리스트는 hookInstaller가 관리. helper는 받은 값을 그대로 emit.
//
// 세션 시작 안내문은 세 하니스 모두 SessionStart로 싣는다(0.11.0). agy의 PreInvocation은 모델 호출마다
// fire하므로 매 턴 블록은 한 턴의 첫 호출에서만 싣는다.

// 턴 종료 이벤트 (0.5.0 A-2). 이 이벤트에서는 컨텍스트를 싣지 않고 종료 신호 파일만 쓴다.
// 호스트가 그 신호를 받아 transcript를 읽는다 — 폴링으로 파일이 자랐는지 훔쳐보지 않는다.
const TERMINATION_EVENTS = new Set(['Stop', 'StopFailure'])

// 턴 시작 이벤트 (0.5.0 W1). hookInstaller가 실제로 컨텍스트 주입용으로 등록하는 이벤트만
// 담는다 — claude·codex는 UserPromptSubmit, agy는 PreInvocation. 종료 이벤트가 아닌 전부를
// 대상으로 하면 향후 등록될 다른 이벤트(PostInvocation 등)가 조용히 시작 신호로 새기 쉽다.
const INJECTION_EVENTS = new Set(['UserPromptSubmit', 'PreInvocation'])

// 세션 시작 이벤트 (0.11.0 spec/01 §1). 세 하니스 모두 이 이름이다. 안내문을 한 번 싣는다 —
// claude·codex는 압축 뒤에도 같은 이벤트로 다시 불린다.
const START_EVENTS = new Set(['SessionStart'])

// 종료 페이로드를 하니스 차이 없는 한 모양으로 정규화한다.
// claude/codex: session_id·transcript_path·agent_id (research 04 §1·§2)
// agy: conversationId·transcriptPath·fullyIdle·terminationReason (§3)
// 우리 훅이 제 일을 못 했다는 사실을 호스트가 볼 수 있는 자리에 남긴다.
// stderr는 CLI가 삼키므로 파일이 유일한 통로다 (0.5.0 A-2).
function writeHookError(wsDir, agent, event, message) {
  try {
    const token = process.env.AGENTBRIDGE_WS_SESSION || ''
    if (!wsDir || !token || token !== path.basename(token)) return
    const dir = path.join(wsDir, 'sessions', token)
    fs.mkdirSync(dir, { recursive: true })
    const out = path.join(dir, 'hook-error.json')
    const tmp = out + '.' + process.pid + '.tmp'
    fs.writeFileSync(tmp, JSON.stringify({ agent, event, message: String(message), at: Date.now() }))
    fs.renameSync(tmp, out)
  } catch {
    /* 여기서 더 할 수 있는 게 없다 */
  }
}

// 이 세션의 폴더. 토큰이 없거나 단일 세그먼트가 아니면 자리를 못 정한다(다른 쓰기와 같은 가드).
function sessionDirOf(wsDir) {
  const token = process.env.AGENTBRIDGE_WS_SESSION || ''
  if (!wsDir || !token || token !== path.basename(token)) return ''
  return path.join(wsDir, 'sessions', token)
}

function buildTurnSignal(agent, event, payload) {
  const p = payload && typeof payload === 'object' ? payload : {}
  const str = (v) => (typeof v === 'string' && v.trim() ? v : '')
  if (agent === 'agy') {
    return {
      agent,
      event,
      sessionId: str(p.conversationId) || str(p.conversation_id),
      transcriptPath: str(p.transcriptPath) || str(p.transcript_path),
      // 배경 작업이 남아 있으면 턴이 아직 안 끝났다.
      complete: p.fullyIdle === true,
      terminationReason: str(p.terminationReason),
      error: str(p.error),
      at: Date.now()
    }
  }
  return {
    agent,
    event,
    sessionId: str(p.session_id),
    transcriptPath: str(p.transcript_path),
    // 자식(서브에이전트) 신호는 부모 턴이 아니다. Stop 스키마엔 원래 없지만 방어로 싣는다.
    agentId: str(p.agent_id),
    // claude는 API·모델 오류로 끊기면 Stop 대신 StopFailure가 온다 (research 04 §1).
    complete: event !== 'StopFailure',
    error: str(p.error),
    at: Date.now()
  }
}

const ALLOWED_EVENTS = new Set([
  'SessionStart',
  'UserPromptSubmit',
  'BeforeAgent',
  'PreToolUse',
  'PostToolUse',
  'Stop',
  'StopFailure',
  'PreInvocation',
  'PostInvocation'
])

function parseArgs(argv) {
  // 형식: inject --agent <kind> --event <name>
  const out = {
    cmd: argv[0] || null,
    agent: null,
    event: null
  }
  for (let i = 1; i < argv.length; i++) {
    const a = argv[i]
    const next = argv[i + 1]
    if (a === '--agent' && next) {
      out.agent = next
      i++
    } else if (a === '--event' && next) {
      out.event = next
      i++
    }
  }
  return out
}

// hook 입력(stdin)을 best-effort로 읽는다. claude/codex는 UserPromptSubmit JSON을 stdin으로 pipe.
// TTY면 즉시 빈값(대화형 실행 — hang 금지). 비-TTY인데 close 안 하는 host(agy 등)는 짧은 타임아웃으로 포기.
function readStdin(timeoutMs) {
  return new Promise((resolve) => {
    if (process.stdin.isTTY) {
      resolve('')
      return
    }
    let data = ''
    let done = false
    const finish = () => {
      if (done) return
      done = true
      try { process.stdin.pause() } catch { /* noop */ }
      resolve(data)
    }
    const timer = setTimeout(finish, timeoutMs)
    if (timer && typeof timer.unref === 'function') timer.unref()
    process.stdin.setEncoding('utf8')
    process.stdin.on('data', (c) => { data += c })
    process.stdin.on('end', () => { clearTimeout(timer); finish() })
    process.stdin.on('error', () => { clearTimeout(timer); finish() })
  })
}


// 훅이 나르는 것 (0.11.0 spec/01).
//
// 세션 시작 때 한 번 안내문을 싣는다 — 무엇이 보관되는지, 기억 목차의 자리, 하니스 자체 메모리
// 금지, 서브에이전트, 답 언어. 언제 무엇을 찾아볼지와 명령의 쓰임은 `agentbridge-cli` 스킬이 맡는다.
// 매 턴 훅은 다섯 턴마다 기록을 돌아보라는 한 블록만 싣는다.
//
// 기억 본문은 밀지 않는다. 목차(식별자·제목·한 줄 요약)의 자리만 알리고, 어느 본문을 열지는
// 모델이 목차를 읽고 정한다 — 단어 겹침 점수로 골라 주던 0.6.0의 매칭을 대신한다.

// 이 세션이 서브인지 (0.9.0 spec/03 §2). 판정은 세션 기록의 parentSessionId다 — 작업 폴더로 가르지
// 않는다. 기록을 못 읽거나 자기 세션이 없으면 메인으로 본다. 그래야 지금 동작이 안 깨진다.
function isSubSession(wsDir, sessionToken) {
  if (!sessionToken || sessionToken !== path.basename(sessionToken)) return false
  try {
    const sessions = JSON.parse(fs.readFileSync(path.join(wsDir, 'workspace.json'), 'utf8')).sessions || []
    const mine = sessions.find((s) => s.sessionId === sessionToken)
    return !!(mine && mine.parentSessionId)
  } catch {
    return false
  }
}

// 이 창의 CLI. 창이 PTY에 넘긴 AGENTBRIDGE_CLI가 저장소 루트 아래의 agentbridge.js면 그것을
// 쓴다(개발 창은 dev-bin). 아니면 공용 bin이다 (0.10.0).
function cliPathFor(storageRoot) {
  const fromEnv = process.env.AGENTBRIDGE_CLI || ''
  if (fromEnv && path.isAbsolute(fromEnv) && path.basename(fromEnv) === 'agentbridge.js') {
    let real = fromEnv
    try {
      real = fs.realpathSync(fromEnv)
    } catch {
      return path.join(storageRoot, 'bin', 'agentbridge.js') // 없는 파일이면 받지 않는다
    }
    const rel = path.relative(storageRoot, real)
    if (rel && !rel.startsWith('..') && !path.isAbsolute(rel)) return fromEnv
  }
  return path.join(storageRoot, 'bin', 'agentbridge.js')
}

// 스킬에 박힌 실행 명령은 공용 bin이다. 개발 창(dev-bin)에서만 그것과 달라지므로, 그때만 이 창의
// 명령을 알린다 — 안 그러면 개발 창 세션이 설치본 CLI를 불러 개발 중인 CLI를 시험할 수 없다.
function windowRunNote(storageRoot) {
  const here = renderRunPrefix({ execPath: process.execPath, cliPath: cliPathFor(storageRoot) })
  const skill = renderRunPrefix({
    execPath: process.execPath,
    cliPath: path.join(storageRoot, 'bin', 'agentbridge.js')
  })
  if (here === skill) return ''
  return [
    'In this window, run every command as below, not with the path in the skill:',
    '',
    '    ' + here + ' <command>'
  ].join('\n')
}

const SUB_MAIN = [
  'When the user asks you to start a subagent, start another agent session with',
  '`agent start`. Handing work to another agent or model, getting a second opinion,',
  'and running several in parallel count as this too. In that case do not use the',
  'subagent tool built into the agent program you are running in. How to use it is',
  'in the `Subagents` section of the `agentbridge-cli` skill. When you split up',
  'work on your own without the user asking, you may use the built-in tool.'
]

const SUB_SUB = [
  'This session is a subagent that another agent session (the main session)',
  'started. Do not start subagents or new sessions. Do not use the subagent tool',
  'built into the agent program you are running in either. If the work needs more',
  'hands, say so in your report; the main session decides whether to start more.'
]

// 읽었다는 보고는 memory read를 실제로 돌린 id만 적게 한다 — 목차 요약만 보고 넘어가는 것을
// 드러내기 위해서다. 형식은 영어로 고정해 읽기 기록과 맞춰 보기 쉽게 한다. 서브는 보고하지 않는다.
const PINNED_REPORT_MAIN = [
  '3. Begin your first answer with one line, in English even when the rest of the',
  '   answer is in another language: `Pinned memory read: <id>, <id>`. List only',
  '   the ids whose body you received from `memory read` in this session. If there',
  '   are no `Pinned` entries, write `Pinned memory read: none`.'
]

const READ_REPORT_MAIN = [
  '',
  'In any turn where you run `memory read` for an entry outside `Pinned`, begin',
  'that turn\'s answer with one line, in English: `Memory read: <id>, <id>`. List',
  'only the ids whose body you received from `memory read` in that turn.'
]

// 세션 시작 안내문 (0.11.0 spec/01 §2). indexPaths는 동기화에 성공했거나 이미 있는 목차만 담긴다.
function buildStartInstructions(storageRoot, opts) {
  const o = opts || {}
  const out = []
  const push = (...lines) => out.push(...lines)

  push(
    'AgentBridge keeps the conversations and working state of this project across',
    'sessions and across agents (claude, codex, agy), and runs other agents as',
    'subagents. None of what it keeps is in this prompt; you get it by running a',
    'command. Which command to run and when is in the `agentbridge-cli` skill. Open',
    'that skill before you run a command.'
  )
  const note = windowRunNote(storageRoot)
  if (note) push('', note)

  push('', '## Long-term memory', '')
  const idx = o.indexPaths || {}
  const indexLines = []
  if (idx.user) indexLines.push('- User memory index: ' + idx.user)
  if (idx.project) indexLines.push("- This project's memory index: " + idx.project)
  if (indexLines.length === 0) {
    push('No long-term memory index is available in this session.')
  } else {
    push(
      "Long-term memory is the record of how this user works and of this project's",
      'rules and decisions. Each entry in the index files below has an id',
      '(`<category>/<slug>`), a title and a one-line summary; the bodies are not there.',
      '',
      ...indexLines,
      '',
      'Before your first answer in this session, do these steps in order:',
      '',
      '1. Read the index files above.',
      '2. For each entry under `Pinned`, run `memory read <id>`. Pinned entries are',
      '   rules the user fixed for every task in this session. The summary in the',
      '   index does not stand in for the body: reading the summary is not reading',
      '   the entry.',
      ...(o.isSub ? [] : PINNED_REPORT_MAIN),
      '',
      'For the other entries, read a body with `memory read <id>` only when the entry',
      "bears on the user's request. When the topic of the request changes during the",
      'session, look again in the index you already read.',
      ...(o.isSub ? [] : READ_REPORT_MAIN)
    )
  }

  push(
    '',
    "## Your agent's own memory",
    '',
    'Do not write to the memory feature that the agent program you are running in',
    "provides on its own (for example Claude Code's memory directory and MEMORY.md).",
    'When something is worth remembering, record it only with AgentBridge',
    '`memory add`. What to record is set out in the `Recording something` section of',
    'the `agentbridge-cli` skill.',
    '',
    '## Subagents',
    '',
    ...(o.isSub ? SUB_SUB : SUB_MAIN),
    '',
    '## Language',
    '',
    'Answer in the language the user writes in, even though this notice is in',
    'English. When languages are mixed, follow the language of the most recent user',
    'message.'
  )
  return out.join('\n')
}

// 다섯 턴마다 기록할 것이 있었는지 돌아보게 한다 (0.11.0 spec/01 §3). 기준은 스킬에 있다.
function buildProposalBlock() {
  return [
    'Look back over the last five turns against the bar in the `Recording something`',
    'section of the `agentbridge-cli` skill. If something clears it, record it with',
    '`memory add`. If nothing does, which is most of the time, do nothing.'
  ].join('\n')
}

// 사용자 지식과 지금 프로젝트의 프로필 id를 찾는다.
//
// 프로젝트 지식의 자리는 정규화한 git remote로 정해지므로 `git`을 한 번 부른다. 세션 시작에만
// 도므로 캐시를 두지 않는다.
async function resolveProfileIds(wsDir) {
  let project = null
  try {
    const workspacePath = JSON.parse(
      fs.readFileSync(path.join(wsDir, 'workspace.json'), 'utf8')
    ).workspacePath
    if (typeof workspacePath === 'string' && workspacePath) {
      project = await resolveProjectProfileId(workspacePath)
    }
  } catch {
    /* 프로젝트 지식 자리를 모르면 사용자 지식만 싣는다 */
  }
  return { user: resolveProfile(path.basename(wsDir)), project }
}

// 목차를 기억 파일에 맞추고 실을 경로를 돌려준다. 맞추기가 실패해도 이미 있는 목차면 싣는다.
async function indexPathFor(globalDir, profileId, scope) {
  if (!profileId) return null
  try {
    return await syncProfileIndex(globalDir, profileId, scope)
  } catch (e) {
    process.stderr.write('agentbridge-memory: index sync skipped — ' + String(e && e.message ? e.message : e) + '\n')
    const existing = profileIndexPath(globalDir, profileId, scope)
    return fs.existsSync(existing) ? existing : null
  }
}

async function main() {
  const parsed = parseArgs(process.argv.slice(2))
  if (parsed.cmd !== 'inject') {
    process.stderr.write(
      'agentbridge-memory: usage: inject --agent <claude|codex|agy> --event <name>\n'
    )
    process.exit(2)
  }
  if (parsed.agent !== 'claude' && parsed.agent !== 'codex' && parsed.agent !== 'agy') {
    process.stderr.write('agentbridge-memory: --agent must be claude|codex|agy\n')
    process.exit(2)
  }
  if (!parsed.event || !ALLOWED_EVENTS.has(parsed.event)) {
    process.stderr.write(
      'agentbridge-memory: --event required, one of: ' + Array.from(ALLOWED_EVENTS).join('|') + '\n'
    )
    process.exit(2)
  }
  // 저장소 루트는 이 파일의 자리에서 계산한다 — <루트>/bin/agentbridge-memory.js.
  // 양쪽을 실경로로 맞춘다: node는 __filename을 심링크 해소해서 주는데(macOS /var → /private/var)
  // 환경변수로 오는 경로는 해소 전일 수 있어, 그대로 비교하면 같은 자리를 다른 곳으로 본다.
  const realpath = (v) => {
    try {
      return fs.realpathSync(v)
    } catch {
      return path.resolve(v)
    }
  }
  const storageRoot = realpath(path.dirname(path.dirname(__filename)))
  const wsDir = process.env.AGENTBRIDGE_WS_DIR ? realpath(process.env.AGENTBRIDGE_WS_DIR) : ''
  if (!wsDir) {
    // 우리 앱 밖에서 켠 세션이다. 전역 설치라 훅은 돌지만 여기서 할 일은 없다.
    process.stdout.write(JSON.stringify(buildHookOutput(parsed.agent, parsed.event, '')))
    process.exit(0)
  }
  const rel = path.relative(storageRoot, wsDir)
  if (!rel || rel.startsWith('..') || path.isAbsolute(rel)) {
    process.stderr.write('agentbridge-memory: AGENTBRIDGE_WS_DIR must live under the storage root\n')
    writeHookError(wsDir, parsed.agent, parsed.event, 'AGENTBRIDGE_WS_DIR가 저장소 루트 밖을 가리킨다')
    process.stdout.write(JSON.stringify(buildHookOutput(parsed.agent, parsed.event, '')))
    process.exit(0)
  }
  const stdinRaw = await readStdin(200)

  // 세션 id 결정적 캡처 — spawn 때 우리가 심은 env 토큰으로 키잉한 파일에 stdin의 native id를
  // 기록한다. best-effort: 어떤 실패도 컨텍스트 주입(아래)을 막지 않는다. claude는 우리가 id를
  // 발급하므로 대상 아님.
  try {
    const token = process.env.AGENTBRIDGE_WS_SESSION || ''
    let sid = extractSessionIdFromStdin(stdinRaw, parsed.agent)
    if (!sid) {
      if (parsed.agent === 'agy') sid = process.env.ANTIGRAVITY_CONVERSATION_ID || ''
      else if (parsed.agent === 'codex') sid = process.env.CODEX_THREAD_ID || ''
    }
    // 세션 시작 훅은 캡처하지 않는다(0.11.0 spec/01 §1) — 첫 턴 훅이 맡는다.
    const captureHere = !START_EVENTS.has(parsed.event)
    if (captureHere && parsed.agent !== 'claude' && token && sid && token === path.basename(token)) {
      const dir = path.join(wsDir, 'sessions', token)
      // 폴더가 없으면 캡처가 통째로 유실된다. 폴백을 걷어낸 뒤로 여기가 유일한 유실 경로다.
      fs.mkdirSync(dir, { recursive: true })
      const out = path.join(dir, 'captured.json')
      const tmp = out + '.' + process.pid + '.tmp'
      fs.writeFileSync(
        tmp,
        JSON.stringify({
          agent: parsed.agent,
          modelSessionId: sid,
          ppid: process.ppid,
          capturedAt: Date.now()
        })
      )
      fs.renameSync(tmp, out)
    }
  } catch (e) {
    const msg = String(e && e.message ? e.message : e)
    process.stderr.write('agentbridge-memory: capture write skipped — ' + msg + '\n')
    writeHookError(wsDir, parsed.agent, parsed.event, '세션 id 캡처 실패 — ' + msg)
  }

  // 턴 시작 신호 (0.5.0 W1) — 주입 훅이 도는 시점을 파일로 남긴다. 종료 신호와 같은 폴더·
  // 같은 규약(tmp→rename, 매번 덮어쓰기, best-effort). 내용은 트리거가 아니라 시각이 전부다.
  // agy는 한 턴에 PreInvocation이 여러 번 올 수 있으나 시각만 갱신하므로 판정이 흔들리지 않는다.
  if (INJECTION_EVENTS.has(parsed.event)) {
    try {
      const token = process.env.AGENTBRIDGE_WS_SESSION || ''
      if (token && token === path.basename(token)) {
        const sid = extractSessionIdFromStdin(stdinRaw, parsed.agent)
        const dir = path.join(wsDir, 'sessions', token)
        fs.mkdirSync(dir, { recursive: true })
        const out = path.join(dir, 'turn-start.json')
        const tmp = out + '.' + process.pid + '.tmp'
        fs.writeFileSync(
          tmp,
          JSON.stringify({ agent: parsed.agent, event: parsed.event, sessionId: sid, at: Date.now() })
        )
        fs.renameSync(tmp, out)
      }
    } catch (e) {
      const msg = String(e && e.message ? e.message : e)
      process.stderr.write('agentbridge-memory: turn start write skipped — ' + msg + '\n')
      writeHookError(wsDir, parsed.agent, parsed.event, '턴 시작 신호 쓰기 실패 — ' + msg)
    }
  }

  // 턴 종료 신호 — 호스트가 이걸 받아 transcript를 읽는다 (0.5.0 A-2).
  // 캡처와 같은 폴더에 쓰고, 매번 덮어쓴다. 신호를 하나 놓쳐도 다음 신호에 증분으로 따라잡으므로
  // 누적할 필요가 없다.
  if (TERMINATION_EVENTS.has(parsed.event)) {
    try {
      const token = process.env.AGENTBRIDGE_WS_SESSION || ''
      if (token && token === path.basename(token)) {
        let payload = null
        try {
          payload = JSON.parse(stdinRaw)
        } catch {
          payload = null
        }
        const dir = path.join(wsDir, 'sessions', token)
        fs.mkdirSync(dir, { recursive: true })
        const out = path.join(dir, 'turn-signal.json')
        const tmp = out + '.' + process.pid + '.tmp'
        fs.writeFileSync(tmp, JSON.stringify(buildTurnSignal(parsed.agent, parsed.event, payload)))
        fs.renameSync(tmp, out)
      }
    } catch (e) {
      const msg = String(e && e.message ? e.message : e)
      process.stderr.write('agentbridge-memory: turn signal write skipped — ' + msg + '\n')
      writeHookError(wsDir, parsed.agent, parsed.event, '턴 종료 신호 쓰기 실패 — ' + msg)
    }
    // 턴 수를 여기서 센다 (0.6.0 spec/03 §2-1). 주입 이벤트에서 세지 않는 이유는 agy의
    // PreInvocation이 한 턴에 모델 호출 수만큼 뜨기 때문이다. StopFailure는 세지 않는다 —
    // 모델·API 오류로 끊긴 턴에는 돌아볼 것이 없다.
    if (parsed.event === 'Stop') {
      try {
        await bumpTurnCount(sessionDirOf(wsDir))
      } catch {
        /* best-effort — 카운터 때문에 종료 응답을 미루지 않는다 */
      }
    }
    process.stdout.write(JSON.stringify(buildTerminationOutput(parsed.agent)))
    process.exit(0)
  }

  // 세션 시작 (0.11.0 spec/01 §2). 불린 사유(startup·resume·clear·compact·fork)는 보지 않고 매번 싣는다.
  // 목차를 먼저 기억 파일에 맞춘다 — 기억은 여러 길로 바뀌므로 읽힐 때 다시 만든다(spec §4).
  if (START_EVENTS.has(parsed.event)) {
    const indexPaths = { user: null, project: null }
    try {
      const ids = await resolveProfileIds(wsDir)
      const globalDir = getGlobalDir(storageRoot)
      indexPaths.user = await indexPathFor(globalDir, ids.user, 'user')
      indexPaths.project = await indexPathFor(globalDir, ids.project, 'project')
    } catch (e) {
      process.stderr.write('agentbridge-memory: index skipped — ' + String(e && e.message ? e.message : e) + '\n')
    }
    const isSub = isSubSession(wsDir, process.env.AGENTBRIDGE_WS_SESSION || '')
    process.stdout.write(
      JSON.stringify(
        buildHookOutput(
          parsed.agent,
          parsed.event,
          wrapInjectedContext(buildStartInstructions(storageRoot, { indexPaths, isSub }))
        )
      )
    )
    process.exit(0)
  }

  // 주입 이벤트 밖(등록하지 않은 이벤트)은 싣지 않는다.
  if (!INJECTION_EVENTS.has(parsed.event)) {
    process.stdout.write(JSON.stringify(buildHookOutput(parsed.agent, parsed.event, '')))
    process.exit(0)
  }

  // agy는 PreInvocation이 모델 호출마다 뜬다 — 도구를 n번 쓰면 한 턴에 n+1번이다
  // (research 03 §1-3). 사용자 입력 한 번에 주입 한 번이 되도록 첫 호출에서만 낸다.
  // 값을 못 읽으면(null) 게이트를 걸지 않는다 — 판정 불가로 맥락을 통째로 버리지 않는다.
  if (parsed.agent === 'agy') {
    const n = extractInvocationNum(stdinRaw)
    if (n !== null && n !== 0) {
      process.stdout.write(JSON.stringify(buildHookOutput(parsed.agent, parsed.event, '')))
      process.exit(0)
    }
  }

  // 매 턴 — 다섯 턴째에만 기록 돌아보기 블록을 싣는다 (spec §3). best-effort.
  let proposal = ''
  try {
    if (isProposalTurn(await readTurnCount(sessionDirOf(wsDir)))) proposal = buildProposalBlock()
  } catch {
    /* 카운터를 못 읽으면 싣지 않는다 */
  }
  process.stdout.write(
    JSON.stringify(
      buildHookOutput(parsed.agent, parsed.event, proposal ? wrapInjectedContext(proposal) : '')
    )
  )
  process.exit(0)
}

// 종료 훅 출력. 종료를 막지 않는 최소 응답을 낸다.
// agy는 `decision`이 required이고 "continue"만 종료를 막는다 → 다른 값을 준다 (research 04 §3).
// claude/codex는 `decision`의 유일한 허용값이 "block"이라 아예 싣지 않는다 (§2).
function buildTerminationOutput(agent) {
  if (agent === 'agy') return { decision: 'stop' }
  return { suppressOutput: true }
}

function buildHookOutput(agent, event, additionalContext) {
  if (agent === 'agy') {
    // 낼 것이 없으면 스텝을 만들지 않는다. 빈 ephemeralMessage도 transcript에 한 줄로 남는다.
    if (!additionalContext) return {}
    // protojson: HookInjectedStep.ephemeral_message는 string field (object 아님).
    // 라이브 검증: agy 1.0.0이 `invalid value for string field ephemeralMessage: {` 에러를 던짐.
    // 같은 binary에 CortexStepEphemeralMessage.content가 있지만 그건 별개 컨텍스트의 동명 타입 —
    // HookInjectedStep 안에서는 직접 string으로 받는다.
    return {
      injectSteps: [{ ephemeralMessage: additionalContext }]
    }
  }
  // claude / codex — hookEventName은 *받은 값 그대로* emit. CLI host가 "expected X but got Y" 에러를
  // 피하려면 정확히 일치해야 한다.
  return {
    hookSpecificOutput: {
      hookEventName: event,
      additionalContext
    },
    suppressOutput: true
  }
}

main().catch((err) => {
  // 에러여도 CLI 흐름을 깨지 않게 stdout은 안전한 빈 컨텍스트로 출력하고 stderr만 진단 메시지.
  process.stderr.write('agentbridge-memory: ' + String(err && err.stack ? err.stack : err) + '\n')
  let fallbackEvent = 'UserPromptSubmit'
  let fallbackAgent = 'claude'
  try {
    const parsed = parseArgs(process.argv.slice(2))
    if (parsed.event && ALLOWED_EVENTS.has(parsed.event)) fallbackEvent = parsed.event
    if (parsed.agent === 'claude' || parsed.agent === 'codex' || parsed.agent === 'agy') {
      fallbackAgent = parsed.agent
    }
  } catch {
    /* noop */
  }
  process.stdout.write(JSON.stringify(buildHookOutput(fallbackAgent, fallbackEvent, '')))
  process.exit(0)
})
