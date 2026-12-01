import { strict as assert } from 'assert';
import { EventEmitter } from 'events';
import { PassThrough } from 'stream';
import type { ChildProcess } from 'child_process';
import {
  parseClaudeModels,
  parseCodexModels,
  parseAgyModels,
  buildModelTable,
  renderModelTable,
  validateModelSelections,
  HOST_AGENT_MODELS,
  type CliKind,
  type EnvProbe,
  type HarnessRunner,
  type HarnessTable,
} from '@agentbridge/core';
import { promises as fsp } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import type { ModelScores, UsageSnapshot } from '@agentbridge/core';
import { createHarnessRunner, createModelsHandler, type SpawnFn } from '../src/core/modelLookup';

// research/06 §5-1 실측 기반 claude control_response 픽스처
const CLAUDE_FIXTURE = {
  type: 'control_response',
  response: {
    subtype: 'success',
    request_id: 'req-1',
    response: {
      models: [
        {
          value: 'default',
          displayName: 'Default',
          resolvedModel: 'claude-opus-5-5',
          supportsEffort: true,
          supportedEffortLevels: ['low', 'medium', 'high', 'xhigh', 'max'],
        },
        {
          value: 'opus',
          displayName: 'Opus',
          resolvedModel: 'claude-opus-5-5',
          supportsEffort: true,
          supportedEffortLevels: ['low', 'medium', 'high', 'xhigh', 'max'],
        },
        {
          value: 'sonnet',
          displayName: 'Sonnet',
          resolvedModel: 'claude-sonnet-5-5',
          supportsEffort: true,
          supportedEffortLevels: ['low', 'medium', 'high', 'xhigh', 'max'],
        },
        {
          value: 'haiku',
          displayName: 'Haiku',
          resolvedModel: 'claude-haiku-5-5',
          supportsEffort: true,
          supportedEffortLevels: ['low', 'medium', 'high', 'xhigh', 'max'],
        },
        {
          value: 'claude-opus-4-6',
          displayName: 'Opus 4.6',
          resolvedModel: 'claude-opus-4-6',
          supportsEffort: true,
          supportedEffortLevels: ['low', 'medium', 'high', 'max'],
        },
        {
          value: 'claude-haiku-4-5-20251001',
          displayName: 'Haiku 4.5',
          resolvedModel: 'claude-haiku-4-5-20251001',
          supportsEffort: false,
        },
      ],
    },
  },
};

// research/06 §5-2 실측 기반 codex app-server model/list 쪽 픽스처
const CODEX_PAGES_FIXTURE = [
  {
    id: 2,
    result: {
      data: [
        {
          model: 'gpt-6.1-sol',
          hidden: false,
          isDefault: true,
          defaultReasoningEffort: 'high',
          supportedReasoningEfforts: [
            { reasoningEffort: 'low' },
            { reasoningEffort: 'medium' },
            { reasoningEffort: 'high' },
            { reasoningEffort: 'xhigh' },
            { reasoningEffort: 'max' },
            { reasoningEffort: 'ultra' },
          ],
        },
        {
          model: 'gpt-6-luna',
          hidden: false,
          isDefault: false,
          defaultReasoningEffort: 'high',
          supportedReasoningEfforts: [
            { reasoningEffort: 'low' },
            { reasoningEffort: 'medium' },
            { reasoningEffort: 'high' },
            { reasoningEffort: 'xhigh' },
            { reasoningEffort: 'max' },
          ],
        },
      ],
      nextCursor: 'page-2',
    },
  },
  {
    id: 3,
    result: {
      data: [
        {
          model: 'gpt-5-nano',
          hidden: false,
          isDefault: false,
          supportedReasoningEfforts: [],
        },
      ],
      nextCursor: null,
    },
  },
];

// research/06 §3·§4 실측 기반 agy models stdout 픽스처
const AGY_STDOUT_FIXTURE = [
  'gemini-4-hydrogen-low\tGemini 4 Hydrogen (Low)',
  'gemini-4-hydrogen-medium\tGemini 4 Hydrogen (Medium)',
  'gemini-4-hydrogen-high\tGemini 4 Hydrogen (High)',
  'gemini-4-hydrogen-xhigh\tGemini 4 Hydrogen (XHigh)',
  'gemini-3.8-flash-low\tGemini 3.8 Flash (Low)',
  'gemini-3.8-flash-medium\tGemini 3.8 Flash (Medium)',
  'gemini-3.8-flash-high\tGemini 3.8 Flash (High)',
  'gemini-pro-orchestrator-g1-pro\tGemini Pro Orchestrator',
  'gpt-oss-120b-medium\tGPT-OSS 120B (Medium)',
].join('\n');

const SOURCE_LINE = '코딩·추론·에이전트·가격: llm-stats.com (https://llm-stats.com)';

function usageSnap(
  cli: CliKind,
  planName: string | null,
  windows: UsageSnapshot['windows'],
  groups?: UsageSnapshot['groups'],
): UsageSnapshot {
  return { cli, planName, windows, ...(groups ? { groups } : {}), fetchedAt: 0, status: 'ok' };
}

describe('modelTable — 파서·조합·렌더 (0.8.0 §1·§2)', () => {
  it('parseClaudeModels — default 행을 빼고 supportsEffort가 거짓이면 빈 effort를 낸다', () => {
    const rows = parseClaudeModels(CLAUDE_FIXTURE);
    assert.equal(rows.some((r) => r.name === 'default'), false);
    assert.deepEqual(rows[0], {
      name: 'claude-opus-5-5',
      efforts: ['low', 'medium', 'high', 'xhigh', 'max'],
      aliases: ['opus'],
    });
    assert.deepEqual(rows.find((r) => r.name === 'claude-opus-4-6'), {
      name: 'claude-opus-4-6',
      efforts: ['low', 'medium', 'high', 'max'],
      aliases: [],
    });
    assert.deepEqual(rows.find((r) => r.name === 'claude-haiku-4-5-20251001'), {
      name: 'claude-haiku-4-5-20251001',
      efforts: [],
      aliases: [],
    });
  });

  it('parseClaudeModels — 별칭 행을 전체 id로 합친다', () => {
    const rows = parseClaudeModels({
      models: [
        { value: 'opus', resolvedModel: 'claude-opus-5-5', supportsEffort: true, supportedEffortLevels: ['low', 'high'] },
        { value: 'claude-opus-5-5', resolvedModel: 'claude-opus-5-5', supportsEffort: true, supportedEffortLevels: ['low', 'high'] },
        { value: 'claude-fable-5-1', resolvedModel: 'claude-fable-5-1', supportsEffort: false },
      ],
    });
    assert.equal(rows.length, 2);
    assert.deepEqual(rows[0], { name: 'claude-opus-5-5', efforts: ['low', 'high'], aliases: ['opus'] });
    assert.deepEqual(rows[1], { name: 'claude-fable-5-1', efforts: [], aliases: [] });
  });

  it('parseClaudeModels — 전체 id를 알 수 없는 별칭 행은 뺀다', () => {
    assert.deepEqual(parseClaudeModels({ models: [{ value: 'opus' }] }), []);
    assert.deepEqual(parseClaudeModels({ models: [{ value: 'claude-haiku-4-5-20251001' }] }), [
      { name: 'claude-haiku-4-5-20251001', efforts: [], aliases: [] },
    ]);
  });

  it('parseClaudeModels — default 행은 별칭으로 섞이지 않는다', () => {
    const rows = parseClaudeModels(CLAUDE_FIXTURE);
    assert.equal(rows[0]!.name, 'claude-opus-5-5');
    assert.equal(rows[0]!.aliases.includes('default'), false);
    assert.equal(rows.some((r) => r.aliases.includes('default')), false);
  });

  it('parseClaudeModels — 오류 응답이나 다른 형식은 예외를 던진다', () => {
    assert.throws(
      () =>
        parseClaudeModels({
          type: 'control_response',
          response: { subtype: 'error', error: 'unsupported' },
        }),
      /unsupported/,
    );
    assert.throws(() => parseClaudeModels({ wrong: true }), /형식이 다르다/);
  });

  it('parseCodexModels — nextCursor로 나뉜 쪽을 이어 model과 reasoningEffort를 모은다', () => {
    const rows = parseCodexModels(CODEX_PAGES_FIXTURE);
    assert.deepEqual(rows, [
      { name: 'gpt-6.1-sol', efforts: ['low', 'medium', 'high', 'xhigh', 'max', 'ultra'], aliases: [] },
      { name: 'gpt-6-luna', efforts: ['low', 'medium', 'high', 'xhigh', 'max'], aliases: [] },
      { name: 'gpt-5-nano', efforts: [], aliases: [] },
    ]);
  });

  it('parseAgyModels — 허용된 effort 꼬리만 묶고 꼬리 없는 id는 effort 없음으로 둔다', () => {
    const rows = parseAgyModels(
      [
        AGY_STDOUT_FIXTURE,
        'experimental-a-minimal\tExp A Minimal',
        'experimental-a-max\tExp A Max',
        'experimental-a-ultra\tExp A Ultra',
      ].join('\n'),
    );
    assert.deepEqual(rows, [
      { name: 'gemini-4-hydrogen', efforts: ['low', 'medium', 'high', 'xhigh'], aliases: [] },
      { name: 'gemini-3.8-flash', efforts: ['low', 'medium', 'high'], aliases: [] },
      { name: 'gemini-pro-orchestrator-g1-pro', efforts: [], aliases: [] },
      { name: 'gpt-oss-120b', efforts: ['medium'], aliases: [] },
      { name: 'experimental-a', efforts: ['minimal', 'max', 'ultra'], aliases: [] },
    ]);
  });

  it('parseAgyModels — effort 꼬리가 섞여 나와도 낮은 순으로 맞춘다', () => {
    const rows = parseAgyModels(
      ['gemini-4-argon-high\tA', 'gemini-4-argon-low\tA', 'gemini-4-argon-medium\tA'].join('\n'),
    );
    assert.deepEqual(rows, [{ name: 'gemini-4-argon', efforts: ['low', 'medium', 'high'], aliases: [] }]);
  });

  it('parseAgyModels — 탭 구분이 없는 낯선 출력은 형식 오류로 던진다', () => {
    assert.throws(() => parseAgyModels('not logged in\nplease login'), /형식이 다르다/);
  });

  it('buildModelTable — 셋을 동시에 돌리고 한 하니스가 실패·시한 초과여도 나머지를 낸다', async () => {
    const started: CliKind[] = [];
    let agyAborted = false;

    const run: HarnessRunner = async (harness, signal) => {
      started.push(harness);
      if (harness === 'claude') return CLAUDE_FIXTURE;
      if (harness === 'codex') throw new Error('codex 실행 실패');
      // agy는 시한 초과까지 대기
      return new Promise((_, reject) => {
        signal.addEventListener('abort', () => {
          agyAborted = true;
          reject(new Error('aborted'));
        });
      });
    };

    const tables = await buildModelTable(['claude', 'codex', 'agy'], run, { timeoutMs: 40 });
    assert.deepEqual(started, ['claude', 'codex', 'agy']);
    assert.equal(agyAborted, true);

    assert.equal(tables[0]!.harness, 'claude');
    assert.ok('rows' in tables[0]!);
    assert.deepEqual(tables[1], { harness: 'codex', error: 'codex 실행 실패' });
    assert.equal(tables[2]!.harness, 'agy');
    assert.ok('error' in tables[2]! && /시간 초과/.test(tables[2]!.error));
  });

  it('buildModelTable — 빈 목록이면 그 하니스만 오류로 처리한다', async () => {
    const tables = await buildModelTable(['claude', 'agy'], async (h) => {
      if (h === 'claude') return CLAUDE_FIXTURE;
      return '';
    });
    assert.ok('rows' in tables[0]!);
    assert.deepEqual(tables[1], { harness: 'agy', error: '모델 목록이 비어 있다' });
  });

  it('renderModelTable — spec §2 모양과 조회 실패 문구를 그린다', () => {
    const text = renderModelTable([
      {
        harness: 'claude',
        rows: [
          { name: 'claude-opus-5-5', efforts: ['low', 'medium', 'high', 'xhigh', 'max'], aliases: ['opus'] },
          { name: 'claude-haiku-4-5-20251001', efforts: [], aliases: [] },
        ],
      },
      { harness: 'agy', error: '15초 시간 초과' },
    ]);

    assert.equal(
      text,
      [
        '## claude',
        '',
        `  ${'claude-opus-5-5'.padEnd(27)}등급 없음  표에 없음   effort low medium high xhigh max`,
        `  ${'claude-haiku-4-5-20251001'.padEnd(27)}등급 없음  표에 없음   (effort 없음)`,
        '',
        '## agy',
        '',
        '  조회 실패 (15초 시간 초과)',
        '',
        SOURCE_LINE,
      ].join('\n'),
    );
  });

  it('renderModelTable — 머리줄에 요금제와 사용량', () => {
    const text = renderModelTable(
      [{ harness: 'claude', rows: [{ name: 'claude-opus-5-5', efforts: [], aliases: [] }] }],
      {
        usage: {
          claude: usageSnap('claude', 'Max 20x', [
            { id: 'session', usedPercent: 30, resetsAt: new Date(2026, 10, 29, 15, 0).getTime() },
            { id: 'weekly', usedPercent: 60, resetsAt: new Date(2026, 11, 3, 9, 0).getTime() },
          ]),
        },
      },
    );
    const lines = text.split('\n');
    assert.equal(lines[0], '## claude — Max 20x');
    assert.equal(lines[1], '   5시간 70% 남음 (15:00 초기화) · 주간 40% 남음 (12/03 초기화)');
    assert.equal(lines[2], '');
  });

  it('renderModelTable — 받은 지 1분이 넘은 사용량은 머리줄에 몇 분 전 값인지 적는다', () => {
    const now = new Date(2026, 11, 1, 18, 0).getTime();
    const head = (fetchedAt: number, planName: string | null = 'Max 20x'): string =>
      renderModelTable(
        [{ harness: 'claude', rows: [{ name: 'claude-opus-5-5', efforts: [], aliases: [] }] }],
        {
          now,
          usage: {
            claude: { ...usageSnap('claude', planName, [{ id: 'session', usedPercent: 30, resetsAt: null }]), fetchedAt },
          },
        },
      ).split('\n')[0];
    assert.equal(head(now - 59_999), '## claude — Max 20x');
    assert.equal(head(now - 60_000), '## claude — Max 20x (사용량은 1분 전 값)');
    assert.equal(head(now - 5 * 60_000 - 30_000), '## claude — Max 20x (사용량은 5분 전 값)');
    assert.equal(head(now - 2 * 60_000, null), '## claude (사용량은 2분 전 값)');
  });

  it('renderModelTable — agy 묶음 줄, 창 없는 하니스, codex 요금제', () => {
    // normalizeUsage가 만드는 모양: windows는 Gemini 묶음의 창이고 groups에 두 묶음이 다 있다.
    const geminiWindows: UsageSnapshot['windows'] = [
      { id: 'session', usedPercent: 10, resetsAt: new Date(2026, 10, 29, 8, 5).getTime() },
      { id: 'weekly', usedPercent: 25, resetsAt: new Date(2026, 11, 3, 9, 0).getTime() },
    ];
    const thirdPartyWindows: UsageSnapshot['windows'] = [
      { id: 'session', usedPercent: 0, resetsAt: null },
      { id: 'weekly', usedPercent: 50.5, resetsAt: null },
    ];
    const text = renderModelTable(
      [
        { harness: 'codex', rows: [{ name: 'gpt-6-luna', efforts: [], aliases: [] }] },
        { harness: 'agy', rows: [{ name: 'gemini-4-hydrogen', efforts: [], aliases: [] }] },
      ],
      {
        usage: {
          codex: usageSnap('codex', 'pro', []),
          agy: usageSnap('agy', null, geminiWindows, [
            { id: 'gemini', windows: geminiWindows },
            { id: '3p', windows: thirdPartyWindows },
          ]),
        },
      },
    );
    const lines = text.split('\n');
    assert.equal(lines[0], '## codex — Pro');
    assert.equal(lines[1], '', '창이 없는 하니스는 사용량 줄이 없다');
    const agyAt = lines.indexOf('## agy');
    assert.ok(agyAt > 0);
    assert.equal(
      lines[agyAt + 1],
      `   Gemini 묶음${' '.repeat(6)}5시간 90% 남음 (08:05 초기화) · 주간 75% 남음 (12/03 초기화)`,
    );
    assert.equal(lines[agyAt + 2], '   Claude·GPT 묶음  5시간 100% 남음 · 주간 50% 남음');
    assert.equal(lines[agyAt + 3], '', '묶음 줄 둘 말고 windows 줄이 더 그려지지 않는다');
    assert.equal(lines.filter((l) => l.startsWith('   5시간')).length, 0);
  });

  it('renderModelTable — 점수·없음·표에 없음', () => {
    const text = renderModelTable(
      [
        {
          harness: 'claude',
          rows: [
            { name: 'claude-opus-5-5', efforts: ['low', 'high'], aliases: ['opus'] },
            { name: 'claude-fable-5-1', efforts: ['low'], aliases: [] },
          ],
        },
      ],
      {
        scores: {
          'claude-opus-5-5': { coding: 47.5, reasoning: 56.9, priceIn: 4, priceOut: 20, checkedAt: '2026-11-29' },
        },
      },
    );
    const opus = text.split('\n').find((l) => l.includes('claude-opus-5-5'))!;
    assert.match(opus, /코딩 47\.5 {3}추론 56\.9 {3}에이전트 없음 {3}가격 \$4 \/ \$20 {3}확인 11\/29 {3}effort low high$/);
    const fable = text.split('\n').find((l) => l.includes('claude-fable-5-1'))!;
    assert.match(fable, /표에 없음 +effort low$/);
    assert.doesNotMatch(fable, /확인/);
  });

  it('renderModelTable — 출처 줄과 비고', () => {
    const text = renderModelTable(
      [
        { harness: 'claude', rows: [{ name: 'claude-fable-5-1', efforts: [], aliases: [] }] },
      ],
      {
        scores: {
          'claude-fable-5-1': { note: 'llm-stats에 없음 (출시 직후)', checkedAt: '2026-11-29' },
          'claude-not-listed': { coding: 1, note: '표에 없는 모델의 비고', checkedAt: '2026-11-29' },
        },
      },
    );
    const lines = text.split('\n');
    assert.ok(lines.includes(SOURCE_LINE));
    const noteAt = lines.indexOf('비고');
    assert.ok(noteAt > lines.indexOf(SOURCE_LINE));
    assert.deepEqual(lines.slice(noteAt), [
      '비고',
      '  claude-fable-5-1  llm-stats에 없음 (출시 직후). 확인 2026-11-29.',
    ]);
    assert.doesNotMatch(text, /claude-not-listed/);
  });

  it('renderModelTable — 모델표를 못 읽으면 경고 한 줄과 모든 행 표에 없음', () => {
    const text = renderModelTable(
      [{ harness: 'claude', rows: [{ name: 'claude-opus-5-5', efforts: [], aliases: [] }] }],
      {
        scores: { 'claude-opus-5-5': { coding: 1, checkedAt: '2026-11-29' } },
        scoresError: 'Unexpected token',
      },
    );
    const lines = text.split('\n');
    const warnAt = lines.indexOf('모델표를 읽지 못했다 (Unexpected token)');
    assert.ok(warnAt > 0);
    assert.equal(lines[warnAt + 1], SOURCE_LINE, '경고 줄은 출처 줄 바로 위다');
    assert.match(lines[2]!, /표에 없음/);
    assert.doesNotMatch(text, /코딩 \d/);
  });

  it('renderModelTable — 비고만 있는 모델도 표에 없음이고 coding 0은 값이다', () => {
    const text = renderModelTable(
      [
        {
          harness: 'claude',
          rows: [
            { name: 'claude-fable-5-1', efforts: [], aliases: [] },
            { name: 'claude-zero-1', efforts: [], aliases: [] },
          ],
        },
      ],
      {
        scores: {
          'claude-fable-5-1': { note: '출시 직후', checkedAt: '2026-11-29' },
          'claude-zero-1': { coding: 0, checkedAt: '2026-11-28' },
        },
      },
    );
    const fable = text.split('\n').find((l) => l.startsWith('  claude-fable-5-1'))!;
    assert.match(fable, /표에 없음/);
    assert.doesNotMatch(fable, /확인/);
    const zero = text.split('\n').find((l) => l.startsWith('  claude-zero-1'))!;
    assert.match(zero, /코딩 0 {3}추론 없음/);
    assert.match(zero, /확인 11\/28/);
    assert.match(text, /비고\n {2}claude-fable-5-1 +출시 직후\. 확인 2026-11-29\./);
  });

  it('renderModelTable — 칸 맞춤은 화면 폭', () => {
    const text = renderModelTable(
      [
        {
          harness: 'claude',
          rows: [
            { name: 'claude-opus-5-5', efforts: ['low'], aliases: [] },
            { name: 'claude-fable-5-1', efforts: ['low'], aliases: [] },
          ],
        },
      ],
      { scores: { 'claude-opus-5-5': { coding: 47.5, checkedAt: '2026-11-29' } } },
    );
    const effortCol = (line: string): number => {
      const prefix = line.slice(0, line.indexOf('effort'));
      return prefix.length + (prefix.match(/[가-힣]/g)?.length ?? 0);
    };
    const [a, b] = text.split('\n').filter((l) => l.includes('effort low'));
    assert.equal(effortCol(a!), effortCol(b!));
  });

  it('renderModelTable — 자릿수가 달라도 점수 축끼리 세로로 맞춘다', () => {
    const text = renderModelTable(
      [
        {
          harness: 'agy',
          rows: [
            { name: 'gemini-4-neon', efforts: ['low'], aliases: [] },
            { name: 'gemini-4-argon', efforts: ['low'], aliases: [] },
          ],
        },
      ],
      {
        scores: {
          'gemini-4-neon': { coding: 43.64, reasoning: 56.97, agent: 45.34, priceIn: 3, priceOut: 15, checkedAt: '2026-11-29' },
          'gemini-4-argon': { coding: 40.91, reasoning: 50.2, agent: 39.32, priceIn: 2, priceOut: 10, checkedAt: '2026-11-29' },
        },
      },
    );
    const col = (line: string, word: string): number => {
      const prefix = line.slice(0, line.indexOf(word));
      return prefix.length + (prefix.match(/[가-힣]/g)?.length ?? 0);
    };
    const [a, b] = text.split('\n').filter((l) => l.includes('effort low'));
    for (const word of ['추론', '에이전트', '가격', '확인', 'effort']) {
      assert.equal(col(a!, word), col(b!, word), `${word} 칸이 어긋난다`);
    }
  });

  it('renderModelTable — 비고는 모델당 한 번', () => {
    const text = renderModelTable(
      [
        { harness: 'claude', rows: [{ name: 'claude-opus-5-5', efforts: [], aliases: [] }] },
        { harness: 'agy', rows: [{ name: 'claude-opus-5-5', efforts: [], aliases: [] }] },
      ],
      { scores: { 'claude-opus-5-5': { coding: 1, note: '메모', checkedAt: '2026-11-29' } } },
    );
    assert.equal(text.split('\n').filter((l) => l.includes('메모')).length, 1);
  });

  it('renderModelTable — 가격이 없으면 가격 없음', () => {
    const text = renderModelTable(
      [{ harness: 'claude', rows: [{ name: 'claude-opus-5-5', efforts: [], aliases: [] }] }],
      { scores: { 'claude-opus-5-5': { coding: 1, reasoning: 2, agent: 3, checkedAt: '2026-11-29' } } },
    );
    assert.match(text, /에이전트 3 {3}가격 없음 {3}확인 11\/29/);
  });

  it('renderModelTable — 조회 실패 하니스와 출처 줄', () => {
    const allFailed = renderModelTable(
      [
        { harness: 'claude', error: '15초 시간 초과' },
        { harness: 'codex', error: 'codex CLI를 찾을 수 없다' },
      ],
      {
        usage: {
          claude: usageSnap('claude', 'Max 20x', [{ id: 'session', usedPercent: 30, resetsAt: null }]),
        },
        scoresError: 'Unexpected token',
      },
    );
    assert.doesNotMatch(allFailed, /llm-stats/);
    assert.doesNotMatch(allFailed, /모델표를 읽지 못했다/);
    assert.match(allFailed, /^## claude — Max 20x\n {3}5시간 70% 남음\n\n {2}조회 실패 \(15초 시간 초과\)/);

    const oneFailed = renderModelTable([
      { harness: 'claude', error: '15초 시간 초과' },
      { harness: 'agy', rows: [{ name: 'gemini-4-hydrogen', efforts: [], aliases: [] }] },
    ]);
    assert.ok(oneFailed.split('\n').includes(SOURCE_LINE));
  });

  it('renderModelTable — 모델 id가 Object 상속 속성 이름이어도 표에 없음', () => {
    const text = renderModelTable(
      [
        {
          harness: 'agy',
          rows: [
            { name: 'toString', efforts: [], aliases: [] },
            { name: 'constructor', efforts: [], aliases: [] },
          ],
        },
      ],
      // 프로토타입에 점수가 실려 있어도 자기 키가 아니면 집지 않는다.
      {
        scores: Object.create({
          toString: { coding: 99, note: 'leak', checkedAt: '2026-11-29' },
          constructor: { coding: 98, note: 'leak', checkedAt: '2026-11-29' },
        }) as ModelScores,
      },
    );
    const rows = text.split('\n').filter((l) => /^ {2}(toString|constructor)/.test(l));
    assert.equal(rows.length, 2);
    for (const r of rows) assert.match(r, /표에 없음/);
    assert.doesNotMatch(text, /코딩 \d/);
    assert.doesNotMatch(text, /leak/);
    assert.doesNotMatch(text, /비고/);
  });

  it('validateModelSelections — 별칭은 전체 id를 적어 거절한다', () => {
    const tables: HarnessTable[] = [{ harness: 'claude', rows: parseClaudeModels(CLAUDE_FIXTURE) }];
    assert.deepEqual(validateModelSelections({ claude: 'opus' }, {}, tables), [
      'claude의 opus는 별칭이다. claude-opus-5-5로 쓴다',
    ]);
    assert.deepEqual(validateModelSelections({ claude: 'opus' }, { claude: 'high' }, tables), [
      'claude의 opus는 별칭이다. claude-opus-5-5로 쓴다',
    ]);
    assert.deepEqual(validateModelSelections({ claude: 'claude-opus-5-5' }, { claude: 'high' }, tables), []);
  });

  it('validateModelSelections — 표와 일치하면 빈 배열을 내고 어긋난 항목은 모두 모은다', () => {
    const tables: HarnessTable[] = [
      { harness: 'claude', rows: parseClaudeModels(CLAUDE_FIXTURE) },
      { harness: 'codex', rows: parseCodexModels(CODEX_PAGES_FIXTURE) },
      { harness: 'agy', rows: parseAgyModels(AGY_STDOUT_FIXTURE) },
    ];

    assert.deepEqual(
      validateModelSelections(
        { claude: 'claude-opus-5-5', agy: 'gemini-pro-orchestrator-g1-pro' },
        { claude: 'high' },
        tables,
      ),
      [],
    );

    assert.deepEqual(
      validateModelSelections({ claude: 'claude-opus-5-5' }, {}, tables),
      ['claude의 claude-opus-5-5에 --effort가 없다. 받는 값: low medium high xhigh max'],
    );

    assert.deepEqual(
      validateModelSelections({}, { claude: 'high' }, tables),
      ['claude에 --effort만 있다. --model과 함께 쓴다'],
    );

    assert.deepEqual(
      validateModelSelections(
        { claude: 'claude-haiku-4-5-20251001' },
        { claude: 'low' },
        tables,
      ),
      ['claude의 claude-haiku-4-5-20251001은 effort를 받지 않는다'],
    );

    assert.deepEqual(
      validateModelSelections({ agy: 'gemini-4-hydrogen' }, { agy: 'max' }, tables),
      [
        'agy의 gemini-4-hydrogen은 --effort max를 받지 않는다. 받는 값: low medium high xhigh. 전체는 agent models로 본다',
      ],
    );

    assert.deepEqual(
      validateModelSelections({ agy: 'gemini-4-hydrogen-high' }, { agy: 'high' }, tables),
      [
        'agy에 gemini-4-hydrogen-high 모델이 없다. 받는 모델: gemini-4-hydrogen, gemini-3.8-flash, gemini-pro-orchestrator-g1-pro, gpt-oss-120b. 전체는 agent models로 본다',
      ],
    );

    const withError: HarnessTable[] = [
      tables[0]!,
      { harness: 'codex', error: '15초 시간 초과' },
    ];
    assert.deepEqual(
      validateModelSelections(
        { claude: 'missing-model', codex: 'gpt-6-luna' },
        { claude: 'high', codex: 'high' },
        withError,
      ),
      [
        'claude에 missing-model 모델이 없다. 받는 모델: claude-opus-5-5, claude-sonnet-5-5, claude-haiku-5-5, claude-opus-4-6, claude-haiku-4-5-20251001. 전체는 agent models로 본다',
        'codex의 모델 목록을 받지 못해 검사할 수 없다 (15초 시간 초과)',
      ],
    );
  });
});

// ─── modelLookup 실행기 + 처리기 (가짜 spawn / 가짜 runner) ──────────────────

function makeFakeChild() {
  const child = new EventEmitter() as ChildProcess & EventEmitter & {
    stdin: PassThrough;
    stdout: PassThrough;
    stderr: PassThrough;
    kills: string[];
  };
  child.stdin = new PassThrough();
  child.stdout = new PassThrough();
  child.stderr = new PassThrough();
  child.kills = [];
  child.kill = ((sig?: NodeJS.Signals | number) => {
    child.kills.push(String(sig ?? 'SIGTERM'));
    return true;
  }) as ChildProcess['kill'];
  return child;
}

describe('modelLookup — 가짜 실행기와 호스트 처리기', () => {
  const fakeEnvProbe = (resolved: Partial<Record<CliKind, string>>): EnvProbe => ({
    probe(cli) {
      const p = resolved[cli];
      return p ? { found: true, path: cli, resolvedPath: p } : { found: false };
    },
    getShellEnv() {
      return { PATH: '/usr/bin', TERM: 'xterm-256color' };
    },
  });

  it('createHarnessRunner — claude control_request/response와 프로세스 종료를 수행한다', async () => {
    let spawnedCmd = '';
    let spawnedArgs: string[] = [];
    let killed = false;

    const fakeSpawn = ((cmd: string, args: string[]) => {
      spawnedCmd = cmd;
      spawnedArgs = args;
      const child = makeFakeChild();
      child.kill = (() => {
        killed = true;
        return true;
      }) as ChildProcess['kill'];
      let buf = '';
      child.stdin.on('data', (chunk: Buffer) => {
        buf += chunk.toString('utf8');
        const nl = buf.indexOf('\n');
        if (nl === -1) return;
        const req = JSON.parse(buf.slice(0, nl));
        // 다른 줄과 다른 request_id가 먼저 와도 무시하고 같은 request_id만 받아야 한다.
        child.stdout.write(JSON.stringify({ type: 'system', subtype: 'init' }) + '\n');
        child.stdout.write(
          JSON.stringify({
            type: 'control_response',
            response: { subtype: 'success', request_id: 'other-id', response: { models: [] } },
          }) + '\n',
        );
        child.stdout.write(
          JSON.stringify({
            ...CLAUDE_FIXTURE,
            response: { ...CLAUDE_FIXTURE.response, request_id: req.request_id },
          }) + '\n',
        );
      });
      return child;
    }) as unknown as SpawnFn;

    const runner = createHarnessRunner({
      envProbe: fakeEnvProbe({ claude: '/opt/bin/claude' }),
      spawn: fakeSpawn,
    });
    const raw = await runner('claude', new AbortController().signal);
    assert.equal(spawnedCmd, '/opt/bin/claude');
    assert.deepEqual(spawnedArgs, [
      '-p',
      '--input-format',
      'stream-json',
      '--output-format',
      'stream-json',
      '--verbose',
    ]);
    assert.equal(killed, true);
    assert.equal(parseClaudeModels(raw).length, 5);
  });

  it('createHarnessRunner — codex initialize → initialized → model/list nextCursor를 따른다', async () => {
    const receivedMethods: string[] = [];
    let stdinEnded = false;

    const fakeSpawn = ((_cmd: string, args: string[]) => {
      assert.deepEqual(args, ['app-server']);
      const child = makeFakeChild();
      let buf = '';
      child.stdin.on('data', (chunk: Buffer) => {
        buf += chunk.toString('utf8');
        const lines = buf.split('\n');
        buf = lines.pop() ?? '';
        for (const l of lines) {
          if (!l.trim()) continue;
          const msg = JSON.parse(l);
          receivedMethods.push(msg.method);
          if (msg.method === 'initialize') {
            child.stdout.write(JSON.stringify({ id: msg.id, result: {} }) + '\n');
          } else if (msg.method === 'model/list') {
            const page = msg.params?.cursor ? CODEX_PAGES_FIXTURE[1]! : CODEX_PAGES_FIXTURE[0]!;
            child.stdout.write(JSON.stringify({ id: msg.id, result: page.result }) + '\n');
          }
        }
      });
      child.stdin.on('end', () => {
        stdinEnded = true;
        child.emit('close', 0);
      });
      return child;
    }) as unknown as SpawnFn;

    const runner = createHarnessRunner({
      envProbe: fakeEnvProbe({ codex: '/opt/bin/codex' }),
      spawn: fakeSpawn,
    });
    const pages = (await runner('codex', new AbortController().signal)) as unknown[];
    assert.deepEqual(receivedMethods, ['initialize', 'initialized', 'model/list', 'model/list']);
    assert.equal(stdinEnded, true);
    assert.equal(parseCodexModels(pages).length, 3);
  });

  it('createHarnessRunner — agy models stdout을 반환하고 0이 아닌 종료는 실패한다', async () => {
    let failMode = false;
    const fakeSpawn = ((_cmd: string, args: string[]) => {
      assert.deepEqual(args, ['models']);
      const child = makeFakeChild();
      process.nextTick(() => {
        if (failMode) {
          child.stderr.write('agy error\n');
          child.emit('close', 1);
        } else {
          child.stdout.write(AGY_STDOUT_FIXTURE + '\n');
          child.emit('close', 0);
        }
      });
      return child;
    }) as unknown as SpawnFn;

    const runner = createHarnessRunner({
      envProbe: fakeEnvProbe({ agy: '/opt/bin/agy' }),
      spawn: fakeSpawn,
    });
    const out = await runner('agy', new AbortController().signal);
    assert.equal(parseAgyModels(out as string).length, 4);

    failMode = true;
    await assert.rejects(() => runner('agy', new AbortController().signal), /agy error/);
  });

  it('createModelsHandler — 기본 세 하니스를 돌리고 알 수 없는 하니스는 거절한다', async () => {
    const seen: CliKind[] = [];
    const handler = createModelsHandler({
      run: async (h) => {
        seen.push(h);
        if (h === 'claude') return CLAUDE_FIXTURE;
        if (h === 'codex') return CODEX_PAGES_FIXTURE;
        return AGY_STDOUT_FIXTURE;
      },
    });

    const out = await handler({ id: '1', kind: HOST_AGENT_MODELS, at: 0, payload: {} });
    assert.deepEqual(seen, ['claude', 'codex', 'agy']);
    assert.match(out, /^## claude/m);
    assert.match(out, /^## codex/m);
    assert.match(out, /^## agy/m);
    assert.match(out, /gemini-pro-orchestrator-g1-pro\s+등급 없음\s+표에 없음\s+\(effort 없음\)/);

    await assert.rejects(
      () => handler({ id: '2', kind: HOST_AGENT_MODELS, at: 0, payload: { harnesses: ['nope'] } }),
      /모르는 하니스/,
    );
  });

  describe('createModelsHandler — 사용량과 모델표', () => {
    let dir: string;
    let scoresFile: string;
    const claudeOnly = { id: 'u', kind: HOST_AGENT_MODELS, at: 0, payload: { harnesses: ['claude'] } };
    const run: HarnessRunner = async () => CLAUDE_FIXTURE;
    // 방금 받은 사용량. 받은 지 1분이 넘으면 머리줄에 몇 분 전 값인지 붙는다.
    const maxPlan = (usedPercent = 30, fetchedAt = Date.now()): Partial<Record<CliKind, UsageSnapshot>> => ({
      claude: { ...usageSnap('claude', 'Max 20x', [{ id: 'session', usedPercent, resetsAt: null }]), fetchedAt },
    });

    beforeEach(async () => {
      dir = await fsp.mkdtemp(join(tmpdir(), 'ab-models-'));
      scoresFile = join(dir, 'model-scores.json');
      await fsp.writeFile(
        scoresFile,
        JSON.stringify({
          models: {
            'claude-opus-5-5': { coding: 47.5, reasoning: 56.9, priceIn: 4, priceOut: 20, checkedAt: '2026-11-29' },
          },
        }),
      );
    });
    afterEach(async () => {
      await fsp.rm(dir, { recursive: true, force: true });
    });

    it('사용량과 모델표를 함께 그린다', async () => {
      const handler = createModelsHandler({ run, usage: maxPlan, scoresFile: () => scoresFile });
      const out = await handler(claudeOnly);
      assert.match(out, /^## claude — Max 20x\n {3}5시간 70% 남음\n/);
      assert.match(out, /claude-opus-5-5 +등급 없음 +코딩 47\.5 {3}추론 56\.9 {3}에이전트 없음 {3}가격 \$4 \/ \$20 {3}확인 11\/29/);
      assert.match(out, /llm-stats\.com/);
    });

    it('모델표 파일이 깨져 있으면 경고하고 표는 그린다', async () => {
      await fsp.writeFile(scoresFile, '{ 깨짐');
      const out = await createModelsHandler({ run, scoresFile: () => scoresFile })(claudeOnly);
      assert.match(out, /^모델표를 읽지 못했다 \(/m);
      assert.match(out, /claude-opus-5-5 +등급 없음 +표에 없음/);
    });

    it('usage가 동기 예외를 던져도 표는 나온다', async () => {
      const handler = createModelsHandler({
        run,
        usage: () => {
          throw new Error('boom');
        },
        scoresFile: () => scoresFile,
      });
      const out = await handler(claudeOnly);
      assert.match(out, /^## claude\n/);
      assert.match(out, /코딩 47\.5/);
    });

    it('refreshUsage가 reject해도 그 뒤 usage() 스냅샷으로 그린다', async () => {
      let refreshed = false;
      const handler = createModelsHandler({
        run,
        usage: () => (refreshed ? maxPlan() : {}),
        refreshUsage: async () => {
          refreshed = true;
          throw new Error('조회 실패');
        },
      });
      const out = await handler(claudeOnly);
      assert.match(out, /^## claude — Max 20x/);
    });

    it('스냅샷이 있어도 부를 때마다 다시 받고 새 값으로 그린다', async () => {
      let calls = 0;
      let used = 0;
      const handler = createModelsHandler({
        run,
        usage: () => maxPlan(used),
        refreshUsage: async () => {
          calls += 1;
          used = 28; // 서브가 돈 뒤 다시 받은 값
        },
      });
      const out = await handler(claudeOnly);
      assert.equal(calls, 1);
      assert.match(out, /^## claude — Max 20x\n {3}5시간 72% 남음\n/);
    });

    it('다시 받기가 늦으면 받아 둔 값으로 그리고 머리줄에 몇 분 전 값인지 적는다', async () => {
      const handler = createModelsHandler({
        run,
        usage: () => maxPlan(30, Date.now() - 6 * 60_000),
        refreshUsage: () => new Promise<void>(() => {}),
        usageWaitMs: 50,
      });
      const out = await handler(claudeOnly);
      assert.match(out, /^## claude — Max 20x \(사용량은 6분 전 값\)\n {3}5시간 70% 남음\n/);
    });

    it('사용량이 비어 있으면 한 번 기다린다', async () => {
      let filled = false;
      const handler = createModelsHandler({
        run,
        usage: () => (filled ? maxPlan() : {}),
        refreshUsage: () =>
          new Promise<void>((resolve) => {
            setTimeout(() => {
              filled = true;
              resolve();
            }, 1000);
          }),
      });
      const out = await handler(claudeOnly);
      assert.match(out, /^## claude — Max 20x\n {3}5시간 70% 남음/);
    });

    it('refreshUsage가 끝나지 않으면 usageWaitMs 뒤 사용량 없이 표를 낸다', async () => {
      const handler = createModelsHandler({
        run,
        usage: () => ({}),
        refreshUsage: () => new Promise<void>(() => {}),
        usageWaitMs: 50,
      });
      const started = Date.now();
      const out = await handler(claudeOnly);
      assert.ok(Date.now() - started < 2000);
      assert.match(out, /^## claude\n\n {2}claude-opus-5-5/);
    });
  });

  it('renderModelTable — 이름 바로 뒤에 등급, 없으면 등급 없음, 칸은 화면 폭으로 맞춘다', () => {
    const text = renderModelTable(
      [
        {
          harness: 'claude',
          rows: [
            { name: 'claude-opus-5-5', efforts: ['low'], aliases: [] },
            { name: 'claude-fable-5-1', efforts: ['low'], aliases: [] },
            { name: 'toString', efforts: ['low'], aliases: [] },
          ],
        },
      ],
      {
        scores: { 'claude-opus-5-5': { coding: 47.5, checkedAt: '2026-11-29' } },
        tiers: { 'claude-opus-5-5': 'smart' },
      },
    );
    const lines = text.split('\n');
    const opus = lines.find((l) => l.includes('claude-opus-5-5'))!;
    const fable = lines.find((l) => l.includes('claude-fable-5-1'))!;
    const proto = lines.find((l) => l.includes('toString'))!;
    assert.match(opus, /^ {2}claude-opus-5-5 +smart {6}코딩 47\.5/);
    assert.match(fable, /^ {2}claude-fable-5-1 +등급 없음 {2}표에 없음/);
    assert.match(proto, /등급 없음/);
    // '등급 없음'(폭 9)이 가장 넓다: 'smart'(5)는 폭 11까지 공백을 채워 점수 칸이 한 줄로 맞는다.
    const col = (l: string, needle: string): number => {
      let w = 0;
      for (const ch of l.slice(0, l.indexOf(needle))) w += ch.codePointAt(0)! >= 0x1100 ? 2 : 1;
      return w;
    };
    assert.equal(col(opus, '코딩'), col(fable, '표에 없음'));
  });

  it('renderModelTable — 파일을 읽지 못하면 등급도 모두 등급 없음이다', () => {
    const text = renderModelTable(
      [{ harness: 'claude', rows: [{ name: 'claude-opus-5-5', efforts: [], aliases: [] }] }],
      { tiers: { 'claude-opus-5-5': 'frontier' }, scoresError: '깨짐' },
    );
    assert.match(text, /등급 없음/);
    assert.doesNotMatch(text, /frontier/);
  });
});
