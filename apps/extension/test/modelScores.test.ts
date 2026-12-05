import { strict as assert } from 'assert';
import { promises as fsp } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import {
  MODEL_SCORES_FILE,
  modelScoresPath,
  parseModelScoreArgs,
  readModelScores,
  setModelScore,
} from '@agentbridge/core';

describe('modelScores — 모델표 파일과 인자 파싱 (0.10.0 spec/04 §2)', () => {
  let tmp: string;

  beforeEach(async () => {
    tmp = await fsp.mkdtemp(join(tmpdir(), 'ab-modelscores-'));
  });

  afterEach(async () => {
    if (tmp) await fsp.rm(tmp, { recursive: true, force: true });
  });

  it('modelScoresPath — 저장소 루트 아래 model-scores.json 경로를 돌려준다', () => {
    assert.equal(MODEL_SCORES_FILE, 'model-scores.json');
    assert.equal(modelScoresPath(tmp), join(tmp, 'model-scores.json'));
  });

  it('parseModelScoreArgs — 네 축·가격·비고를 읽는다', () => {
    const parsed = parseModelScoreArgs([
      'claude-opus-5-5',
      '--coding', '47.5',
      '--reasoning', '56.9',
      '--agent', '43.5',
      '--price', '4/20',
      '--note', '메모',
    ]);
    assert.deepEqual(parsed, {
      id: 'claude-opus-5-5',
      patch: {
        coding: 47.5,
        reasoning: 56.9,
        agent: 43.5,
        priceIn: 4,
        priceOut: 20,
        note: '메모',
      },
    });

    const decimal = parseModelScoreArgs(['gemini-4-neon', '--price', '1.5/7.5']);
    assert.deepEqual(decimal, {
      id: 'gemini-4-neon',
      patch: { priceIn: 1.5, priceOut: 7.5 },
    });
  });

  it('parseModelScoreArgs — 잘못된 입력을 거절한다', () => {
    const badCases: Array<[string, string[], RegExp]> = [
      ['id 없음 (빈 인자)', [], /모델 id가 없다/],
      ['id 없음 (플래그부터)', ['--coding', '1'], /모델 id가 없다/],
      ['공백 든 id', ['claude opus', '--coding', '1'], /모델 id에 공백/],
      ['빈 id', ['', '--coding', '1'], /모델 id가 없다/],
      ['공백만 있는 id', [' ', '--coding', '1'], /모델 id에 공백/],
      ['줄바꿈 든 id', ['claude\nopus', '--coding', '1'], /모델 id에.*제어 문자/],
      ['C0 제어 문자 든 id', ['claude\x1bopus', '--coding', '1'], /모델 id에.*제어 문자/],
      ['DEL 든 id', ['claude\x7fopus', '--coding', '1'], /모델 id에.*제어 문자/],
      ['C1 제어 문자 든 id', ['claude\u009bopus', '--coding', '1'], /모델 id에.*제어 문자/],
      ['값 없는 --coding', ['claude-opus-5-5', '--coding'], /--coding에 값이 없다/],
      ['값 없는 --reasoning', ['claude-opus-5-5', '--reasoning'], /--reasoning에 값이 없다/],
      ['값 없는 --agent', ['claude-opus-5-5', '--agent'], /--agent에 값이 없다/],
      ['값 없는 --price', ['claude-opus-5-5', '--price'], /--price에 값이 없다/],
      ['값 없는 --note', ['claude-opus-5-5', '--note'], /--note에 값이 없다/],
      ['값 자리에 다음 플래그', ['claude-opus-5-5', '--coding', '--reasoning', '1'], /--coding에 값이 없다/],
      ['--coding abc', ['claude-opus-5-5', '--coding', 'abc'], /--coding에는 0 이상의 숫자가 온다/],
      ['--coding -1', ['claude-opus-5-5', '--coding', '-1'], /--coding에는 0 이상의 숫자가 온다/],
      ['--coding 빈 문자열', ['claude-opus-5-5', '--coding', ''], /--coding에 숫자가 온다/],
      ['--coding 공백 문자열', ['claude-opus-5-5', '--coding', ' '], /--coding에 숫자가 온다/],
      ['--coding Infinity', ['claude-opus-5-5', '--coding', 'Infinity'], /--coding에는 0 이상의 숫자가 온다/],
      ['--coding NaN', ['claude-opus-5-5', '--coding', 'NaN'], /--coding에는 0 이상의 숫자가 온다/],
      ['--price 4', ['claude-opus-5-5', '--price', '4'], /--price는 입력\/출력 형식/],
      ['--price 4/x', ['claude-opus-5-5', '--price', '4/x'], /--price 출력에는 0 이상의 숫자가 온다/],
      ['--price 4/', ['claude-opus-5-5', '--price', '4/'], /--price 출력에 숫자가 온다/],
      ['--price /20', ['claude-opus-5-5', '--price', '/20'], /--price 입력에 숫자가 온다/],
      ['--price 1/2/3', ['claude-opus-5-5', '--price', '1/2/3'], /--price는 입력\/출력 형식/],
      ['--price -1/5', ['claude-opus-5-5', '--price', '-1/5'], /--price 입력에는 0 이상의 숫자가 온다/],
      ['--price 1/-5', ['claude-opus-5-5', '--price', '1/-5'], /--price 출력에는 0 이상의 숫자가 온다/],
      ['--price 공백/5', ['claude-opus-5-5', '--price', ' /5'], /--price 입력에 숫자가 온다/],
      ['--note 줄바꿈', ['claude-opus-5-5', '--note', 'a\nb'], /--note에.*제어 문자/],
      ['--note 캐리지리턴', ['claude-opus-5-5', '--note', 'a\rb'], /--note에.*제어 문자/],
      ['--note C0 제어 문자', ['claude-opus-5-5', '--note', 'a\x00b'], /--note에.*제어 문자/],
      ['--note DEL', ['claude-opus-5-5', '--note', 'a\x7fb'], /--note에.*제어 문자/],
      ['--note C1 제어 문자', ['claude-opus-5-5', '--note', 'a\u0085b'], /--note에.*제어 문자/],
      ['모르는 플래그', ['claude-opus-5-5', '--codng', '1'], /알 수 없는 옵션: --codng/],
      ['중복 --coding', ['claude-opus-5-5', '--coding', '47.5', '--coding', '56.9'], /--coding.*두 번/],
      ['중복 --reasoning', ['claude-opus-5-5', '--reasoning', '1', '--reasoning', '2'], /--reasoning.*두 번/],
      ['중복 --agent', ['claude-opus-5-5', '--agent', '1', '--agent', '2'], /--agent.*두 번/],
      ['중복 --price', ['claude-opus-5-5', '--price', '1/2', '--price', '3/4'], /--price.*두 번/],
      ['중복 --note', ['claude-opus-5-5', '--note', 'a', '--note', 'b'], /--note.*두 번/],
      ['남는 위치 인자', ['claude-opus-5-5', 'x', '--coding', '1'], /알 수 없는 인자: x/],
      ['적을 칸이 하나도 없음', ['claude-opus-5-5'], /적을 값이 하나도 없다/],
    ];

    for (const [label, args, pattern] of badCases) {
      assert.throws(() => parseModelScoreArgs(args), pattern, label);
    }

    const emptyNote = parseModelScoreArgs(['claude-opus-5-5', '--note', '']);
    assert.deepEqual(emptyNote, { id: 'claude-opus-5-5', patch: { note: '' } });

    const zeroValues = parseModelScoreArgs(['claude-opus-5-5', '--coding', '0', '--price', '0/0']);
    assert.deepEqual(zeroValues, {
      id: 'claude-opus-5-5',
      patch: { coding: 0, priceIn: 0, priceOut: 0 },
    });
  });

  it('setModelScore — 준 칸만 바꾸고 나머지는 둔다', async () => {
    const out1 = await setModelScore(tmp, 'claude-opus-5-5', { coding: 47.5 }, '2026-11-29');
    assert.equal(out1, 'claude-opus-5-5 기록 (확인 2026-11-29)');

    const out2 = await setModelScore(tmp, 'claude-opus-5-5', { reasoning: 56.9 }, '2026-11-30');
    assert.equal(out2, 'claude-opus-5-5 기록 (확인 2026-11-30)');

    const raw = JSON.parse(await fsp.readFile(modelScoresPath(tmp), 'utf8'));
    assert.deepEqual(raw, {
      models: {
        'claude-opus-5-5': {
          coding: 47.5,
          reasoning: 56.9,
          checkedAt: '2026-11-30',
        },
      },
    });
  });

  it('setModelScore — 빈 비고는 비고를 지운다', async () => {
    await setModelScore(tmp, 'claude-opus-5-5', { note: 'x' }, '2026-11-29');
    const before = await readModelScores(modelScoresPath(tmp));
    assert.equal(before.scores['claude-opus-5-5']?.note, 'x');

    await setModelScore(tmp, 'claude-opus-5-5', { note: '' }, '2026-11-30');
    const after = await readModelScores(modelScoresPath(tmp));
    assert.equal(after.error, undefined);
    assert.equal('note' in after.scores['claude-opus-5-5']!, false);
    assert.equal(after.scores['claude-opus-5-5']?.checkedAt, '2026-11-30');
  });

  it('setModelScore — 깨진 파일은 덮어쓰지 않는다', async () => {
    const file = modelScoresPath(tmp);
    const brokenCases = [
      '{broken',
      '{"models":{"x":{"coding":"abc","checkedAt":"2026-11-29"}}}',
      '{"models":[]}',
    ];

    for (const content of brokenCases) {
      await fsp.writeFile(file, content, 'utf8');

      const readRes = await readModelScores(file);
      assert.deepEqual(readRes.scores, {});
      assert.ok(readRes.error, `readModelScores는 error를 돌려줘야 한다: ${content}`);

      await assert.rejects(
        () => setModelScore(tmp, 'claude-opus-5-5', { coding: 10 }, '2026-11-29'),
        /모델표 파일을 읽지 못해 쓰지 않는다/,
      );

      const unchanged = await fsp.readFile(file, 'utf8');
      assert.equal(unchanged, content);
    }
  });

  it('setModelScore — 0은 값이다', async () => {
    await setModelScore(tmp, 'free-model', { coding: 0, priceIn: 0, priceOut: 0 }, '2026-11-29');
    const res = await readModelScores(modelScoresPath(tmp));
    assert.equal(res.error, undefined);
    assert.equal(res.scores['free-model']?.coding, 0);
    assert.equal(res.scores['free-model']?.priceIn, 0);
    assert.equal(res.scores['free-model']?.priceOut, 0);
  });

  it('setModelScore — 비고만 적어도 날짜가 바뀐다', async () => {
    await setModelScore(tmp, 'claude-opus-5-5', { coding: 1 }, '2026-11-29');
    await setModelScore(tmp, 'claude-opus-5-5', { note: 'x' }, '2026-11-30');

    const res = await readModelScores(modelScoresPath(tmp));
    assert.equal(res.error, undefined);
    assert.deepEqual(res.scores['claude-opus-5-5'], {
      coding: 1,
      note: 'x',
      checkedAt: '2026-11-30',
    });
  });

  it('readModelScores — 가격이 한쪽만 있는 항목은 모양이 다르다', async () => {
    const file = modelScoresPath(tmp);

    const onlyIn = '{"models":{"x":{"priceIn":4,"checkedAt":"2026-11-29"}}}';
    await fsp.writeFile(file, onlyIn, 'utf8');
    const resIn = await readModelScores(file);
    assert.deepEqual(resIn.scores, {});
    assert.ok(resIn.error);
    await assert.rejects(
      () => setModelScore(tmp, 'y', { coding: 1 }, '2026-11-29'),
      /모델표 파일을 읽지 못해 쓰지 않는다/,
    );
    assert.equal(await fsp.readFile(file, 'utf8'), onlyIn);

    const onlyOut = '{"models":{"x":{"priceOut":20,"checkedAt":"2026-11-29"}}}';
    await fsp.writeFile(file, onlyOut, 'utf8');
    const resOut = await readModelScores(file);
    assert.deepEqual(resOut.scores, {});
    assert.ok(resOut.error);
  });

  it('readModelScores — 없으면 빈 표, 깨졌으면 error', async () => {
    const file = modelScoresPath(tmp);

    const missing = await readModelScores(file);
    assert.deepEqual(missing, { scores: {}, tiers: {} });

    const invalidShapes = [
      '{not json',
      'null',
      '[]',
      '{}',
      '{"models":null}',
      '{"models":{"x":null}}',
      '{"models":{"x":{"coding":-1,"checkedAt":"2026-11-29"}}}',
      '{"models":{"x":{"note":123,"checkedAt":"2026-11-29"}}}',
      '{"models":{"x":{"coding":1}}}',
      '{"models":{"x":{"coding":1,"checkedAt":"2026/11/29"}}}',
    ];
    for (const content of invalidShapes) {
      await fsp.writeFile(file, content, 'utf8');
      const res = await readModelScores(file);
      assert.deepEqual(res.scores, {});
      assert.ok(res.error, `invalid shape should return error: ${content}`);
    }
  });

  it('readModelScores · setModelScore — 모르는 칸이 있는 파일은 오류로 보고 덮어쓰지 않는다', async () => {
    const file = modelScoresPath(tmp);
    const unknownKeyCases = [
      '{"models":{"x":{"agents":43,"coding":2,"checkedAt":"2026-11-29"}}}',
      '{"models":{"x":{"coding":2,"checkedAt":"2026-11-29"}},"extra":true}',
    ];

    for (const content of unknownKeyCases) {
      await fsp.writeFile(file, content, 'utf8');

      const readRes = await readModelScores(file);
      assert.deepEqual(readRes.scores, {});
      assert.match(readRes.error ?? '', /알 수 없는/);

      await assert.rejects(
        () => setModelScore(tmp, 'y', { coding: 10 }, '2026-11-29'),
        /모델표 파일을 읽지 못해 쓰지 않는다/,
      );

      assert.equal(await fsp.readFile(file, 'utf8'), content);
    }
  });

  it('readModelScores · setModelScore — id나 비고에 제어 문자가 든 파일은 오류로 보고 덮어쓰지 않는다', async () => {
    const file = modelScoresPath(tmp);
    const controlCases = [
      '{"models":{"x":{"note":"a\\nb","checkedAt":"2026-11-29"}}}',
      '{"models":{"x":{"note":"a\\u001bb","checkedAt":"2026-11-29"}}}',
      '{"models":{"x":{"note":"a\\u007fb","checkedAt":"2026-11-29"}}}',
      '{"models":{"x":{"note":"a\\u009bb","checkedAt":"2026-11-29"}}}',
      '{"models":{"x\\ny":{"coding":1,"checkedAt":"2026-11-29"}}}',
      '{"models":{"x\\u0000y":{"coding":1,"checkedAt":"2026-11-29"}}}',
    ];

    for (const content of controlCases) {
      await fsp.writeFile(file, content, 'utf8');

      const readRes = await readModelScores(file);
      assert.deepEqual(readRes.scores, {});
      assert.match(readRes.error ?? '', /제어 문자|올바르지 않다/);

      await assert.rejects(
        () => setModelScore(tmp, 'y', { coding: 10 }, '2026-11-29'),
        /모델표 파일을 읽지 못해 쓰지 않는다/,
      );

      assert.equal(await fsp.readFile(file, 'utf8'), content);
    }

    await assert.rejects(
      () => setModelScore(tmp, 'bad\x1bid', { coding: 1 }, '2026-11-29'),
      /제어 문자|올바르지 않다/,
    );
    await assert.rejects(
      () => setModelScore(tmp, 'ok-id', { note: 'line1\nline2' }, '2026-11-29'),
      /제어 문자/,
    );
  });

  // ── 등급 (0.10.0 spec/04 §2-1·§2-3) ─────────────────────────────────────

  it('parseModelScoreArgs — --tier를 읽고, 다섯 밖과 두 번은 거절한다', () => {
    assert.deepEqual(parseModelScoreArgs(['x', '--tier', 'smart']), { id: 'x', patch: { tier: 'smart' } });
    for (const t of ['frontier', 'smart', 'standard', 'light', 'off']) {
      assert.equal(parseModelScoreArgs(['x', '--tier', t]).patch.tier, t);
    }
    assert.throws(() => parseModelScoreArgs(['x', '--tier', 'best']));
    assert.throws(() => parseModelScoreArgs(['x', '--tier', 'Smart']));
    assert.throws(() => parseModelScoreArgs(['x', '--tier', '']));
    assert.throws(() => parseModelScoreArgs(['x', '--tier']));
    assert.throws(() => parseModelScoreArgs(['x', '--tier', 'smart', '--tier', 'light']));
  });

  it('setModelScore — 등급만 적으면 기존 점수 항목의 날짜를 그대로 둔다', async () => {
    await setModelScore(tmp, 'x', { coding: 1 }, '2026-11-29');
    const out = await setModelScore(tmp, 'x', { tier: 'smart' }, '2026-12-05');
    assert.equal(out, 'x 등급 smart');
    const raw = JSON.parse(await fsp.readFile(modelScoresPath(tmp), 'utf8'));
    assert.deepEqual(raw, {
      models: { x: { coding: 1, checkedAt: '2026-11-29' } },
      tiers: { x: 'smart' },
    });
  });

  it('setModelScore — 등급만 적으면 점수 항목을 만들지 않는다', async () => {
    await setModelScore(tmp, 'y', { tier: 'off' }, '2026-11-29');
    const raw = JSON.parse(await fsp.readFile(modelScoresPath(tmp), 'utf8'));
    assert.deepEqual(raw, { models: {}, tiers: { y: 'off' } });
    const res = await readModelScores(modelScoresPath(tmp));
    assert.deepEqual(res, { scores: {}, tiers: { y: 'off' } });
  });

  it('setModelScore — 점수와 등급을 함께 주면 날짜는 그날이 되고, 점수만 적어도 등급은 남는다', async () => {
    await setModelScore(tmp, 'x', { tier: 'light' }, '2026-11-29');
    await setModelScore(tmp, 'x', { coding: 2, tier: 'standard' }, '2026-12-01');
    await setModelScore(tmp, 'x', { reasoning: 3 }, '2026-12-02');
    const res = await readModelScores(modelScoresPath(tmp));
    assert.deepEqual(res.scores.x, { coding: 2, reasoning: 3, checkedAt: '2026-12-02' });
    assert.deepEqual(res.tiers, { x: 'standard' });
  });

  it('readModelScores · setModelScore — tiers 모양이 다르면 오류로 보고 덮어쓰지 않는다', async () => {
    const file = modelScoresPath(tmp);
    const bad = [
      '{"models":{},"tiers":[]}',
      '{"models":{},"tiers":null}',
      '{"models":{},"tiers":{"x":"best"}}',
      '{"models":{},"tiers":{"x":1}}',
      '{"models":{},"tiers":{"a b":"smart"}}',
      '{"models":{},"tiers":{"a\\nb":"smart"}}',
    ];
    for (const content of bad) {
      await fsp.writeFile(file, content, 'utf8');
      const res = await readModelScores(file);
      assert.ok(res.error, content);
      assert.deepEqual(res.tiers, {});
      await assert.rejects(setModelScore(tmp, 'z', { tier: 'smart' }, '2026-11-29'));
      assert.equal(await fsp.readFile(file, 'utf8'), content);
    }
  });
});
