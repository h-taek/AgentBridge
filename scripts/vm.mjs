#!/usr/bin/env node
// 윈도우 가상 머신에서 명령 하나를 돌린다.
//
// 사용법: node scripts/vm.mjs <호스트> <스레드> [--heavy] [--user] -- <PowerShell 명령>
//   <호스트>  ~/.ssh/config의 가상 머신 이름. 저장소에 적지 않는다.
//   <스레드>  가상 머신의 작업 폴더 이름(C:\Dev\wt\<스레드>). desktop이면 빌드 산출물을 데스크톱 쪽에 둔다.
//   --heavy   cargo 빌드, 전체 시험, 시간을 재는 시험. 한 번에 하나만 돈다(다른 것이 끝나기를 기다린다).
//   --user    SSH 세션(관리자 권한) 대신 로그인한 사용자 세션에서 돌린다. 심링크, 환경, pipe 권한, 창을 볼 때 쓴다.
//             켜져 있는 가상 머신이 여럿이면 ERGANE_VM에 이름을 준다.
//
// 지금 작업 폴더를 커밋하지 않은 것까지 그대로 옮긴다(브랜치에는 아무것도 남지 않는다). 명령의 출력은 가상 머신의
// C:\Dev\log\<스레드>-<번호>.log에 모두 쓰고, 끝나면 여기에 찍는다. 명령이 실패하면 1로 끝난다. 같은 스레드의 것을 겹쳐 돌리면
// 뒤의 것이 앞의 것이 쓰는 작업 폴더를 바꾼다.
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));
const cut = process.argv.indexOf('--');
const command = process.argv.slice(cut + 1).join(' ');
const head = process.argv.slice(2, cut);
const options = head.filter((a) => a.startsWith('--'));
const [host, thread] = head.filter((a) => !a.startsWith('--'));
if (cut < 0 || !command || !/^[\w-]+$/.test(thread ?? '') || options.some((o) => !['--heavy', '--user'].includes(o))) {
  console.error('사용법: node scripts/vm.mjs <호스트> <스레드> [--heavy] [--user] -- <PowerShell 명령>');
  process.exit(2);
}

const git = (args, env = {}) =>
  execFileSync('git', args, { cwd: repo, encoding: 'utf8', env: { ...process.env, ...env }, stdio: ['ignore', 'pipe', 'ignore'] }).trim();

/** PowerShell을 base64로 넘긴다. 그대로 넘기면 따옴표와 한글이 깨진다. */
const encoded = (script) =>
  Buffer.from(`$ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[Text.Encoding]::UTF8\n${script}`, 'utf16le').toString('base64');
const shell = (script) => ['powershell', '-NoProfile', '-NonInteractive', '-EncodedCommand', encoded(script)];
const ssh = (script) =>
  execFileSync('ssh', ['-o', 'LogLevel=ERROR', host, ...shell(script)], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] }).trim();

/** 켜져 있는 가상 머신의 이름. */
function vmName() {
  if (process.env.ERGANE_VM) return process.env.ERGANE_VM;
  const on = JSON.parse(execFileSync('prlctl', ['list', '-j'], { encoding: 'utf8' })).filter((v) => v.status === 'running');
  if (on.length !== 1) throw new Error(`켜져 있는 가상 머신이 ${on.length}개다. ERGANE_VM에 이름을 준다`);
  return on[0].name;
}

const work = mkdtempSync(join(tmpdir(), 'ergane-vm-'));
const id = `${thread}-${process.pid}`;
const ref = `refs/worktree/vm-${process.pid}`;
let code = 1;
try {
  // ─── 옮기기 ───
  const index = { GIT_INDEX_FILE: join(work, 'index') };
  git(['read-tree', 'HEAD'], index);
  git(['add', '-A'], index);
  const commit = git(['commit-tree', git(['write-tree'], index), '-p', 'HEAD', '-m', 'vm']);
  git(['update-ref', ref, commit]);
  const wt = `C:\\Dev\\wt\\${thread}`;
  const known = ssh(`
New-Item -ItemType Directory -Force C:\\Dev\\wt, C:\\Dev\\target, C:\\Dev\\log | Out-Null
if (-not (Test-Path ${wt})) { git -C C:\\Dev\\01_Ergane worktree add -q --detach ${wt} }
git -C C:\\Dev\\01_Ergane for-each-ref --format='%(objectname)'
git -C ${wt} rev-parse HEAD`).split(/\s+/);
  const shared = [...new Set(known)].filter((id) => spawnSync('git', ['cat-file', '-e', `${id}^{commit}`], { cwd: repo, stdio: 'ignore' }).status === 0);
  const bundle = join(work, 'vm.bundle');
  git(['bundle', 'create', bundle, ref, ...shared.map((id) => `^${id}`)]);

  const run = join(work, 'run.ps1');
  const target = `C:\\Dev\\target\\${thread === 'desktop' ? 'desktop' : 'core'}`;
  // 표시(BOM)가 없으면 Windows PowerShell이 한글을 깨뜨린다.
  writeFileSync(run, `\uFEFF$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
. C:\\Dev\\tools\\env.ps1
$env:CARGO_TARGET_DIR = '${target}'
$env:CARGO_PROFILE_DEV_DEBUG = 'line-tables-only'
Set-Location ${wt}
if ((Get-PSDrive C).Free -lt 15GB) { 'C 드라이브의 빈 공간이 15GB 아래다. C:\\Dev\\target을 먼저 비운다'; exit 1 }
${!options.includes('--heavy') ? '' : `while ($true) {
  try { $lock = [IO.File]::Open('C:\\Dev\\target\\heavy.lock', 'OpenOrCreate', 'ReadWrite', 'None'); break } catch { Start-Sleep 2 }
}`}
$global:LASTEXITCODE = 0
${command}
exit $LASTEXITCODE
`);
  execFileSync('scp', ['-q', '-o', 'LogLevel=ERROR', bundle, `${host}:C:/Dev/target/${id}.bundle`]);
  execFileSync('scp', ['-q', '-o', 'LogLevel=ERROR', run, `${host}:C:/Dev/target/${id}.ps1`]);
  ssh(`
git -C ${wt} fetch -q C:\\Dev\\target\\${id}.bundle ${ref}
git -C ${wt} checkout -q --force --detach ${commit}
if ((git -C ${wt} rev-parse HEAD) -ne '${commit}') { throw '작업 폴더를 옮기지 못했다' }`);

  // ─── 돌리기 ───
  // 출력을 cmd가 파일로 받는다. Windows PowerShell이 받으면 도구의 표준 오류를 자기 오류 글로 감싼다.
  console.error(`vm: C:\\Dev\\log\\${id}.log`);
  const log = `C:\\Dev\\log\\${id}.log`;
  const launch = shell(`
cmd /d /c "powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File C:\\Dev\\target\\${id}.ps1 > ${log} 2>&1"
$code = $LASTEXITCODE
Get-Content ${log} -Encoding UTF8
Remove-Item C:\\Dev\\target\\${id}.*
"vm-exit $code"`);
  const [program, args] = options.includes('--user')
    ? ['prlctl', ['exec', vmName(), '--current-user', ...launch]]
    : ['ssh', ['-o', 'LogLevel=ERROR', host, ...launch]];
  // prlctl은 표준 입력이 /dev/null이면 시작하지 못한다.
  const { stdout } = spawnSync(program, args, { encoding: 'utf8', input: '', maxBuffer: 1 << 28, stdio: ['pipe', 'pipe', 'inherit'] });
  const end = /vm-exit (-?\d+)\s*$/.exec(stdout);
  process.stdout.write(end ? stdout.slice(0, end.index) : stdout);
  code = end ? Number(end[1]) : 1;
} finally {
  rmSync(work, { recursive: true, force: true });
  spawnSync('git', ['update-ref', '-d', ref], { cwd: repo });
}
process.exitCode = code === 0 ? 0 : 1;
