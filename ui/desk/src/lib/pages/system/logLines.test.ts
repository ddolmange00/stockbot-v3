import { describe, expect, it } from 'vitest';
import { latestLog, parseLogLine } from './logLines';

describe('로그 폰 줄(10-27)', () => {
  it('JSON 줄 — 시각(마이크로초 · 시간대) · msg, 오류는 글자 모양(ERROR · Traceback)', () => {
    const l = parseLogLine('{"ts": "2026-09-15T14:48:11.839381+00:00", "level": "ERROR", "logger": "discord.client", "msg": "Ignoring exception in on_ready", "exc": "Traceback (most recent call last)"}', 7);
    expect(l).toMatchObject({ no: 7, at: '2026-09-15T14:48:11.839Z', wall: null, msg: 'Ignoring exception in on_ready', err: true, warn: false });
    const info = parseLogLine('{"ts": "2026-09-08T23:57:33.121072+00:00", "level": "INFO", "logger": "discord.gateway", "msg": "Shard ID None has successfully RESUMED session"}', 1);
    expect(info).toMatchObject({ at: '2026-09-08T23:57:33.121Z', err: false, msg: 'Shard ID None has successfully RESUMED session' });
  });

  it('ISO 시각 + [꼬리표] 줄 — 꼬리표 뒤가 내용, exit=1 은 오류 모양', () => {
    const l = parseLogLine('2026-10-27T00:20:06Z [ingest_daily] 기준지수 KOSDAQ 최근 5거래일 exit=0', 3);
    expect(l).toMatchObject({ at: '2026-10-27T00:20:06.000Z', msg: '기준지수 KOSDAQ 최근 5거래일 exit=0', err: false });
    expect(parseLogLine('2026-10-27T00:20:06Z [ingest_daily] done market=KR exit=1', 4).err).toBe(true);
  });

  it('시간대 없는 시각 줄은 옮기지 않고 글자 그대로(등급 낱말은 내용에서 뺌)', () => {
    const l = parseLogLine('2026-09-25 14:00:00 WARNING tick 60 appkey=*** price=71000', 1);
    expect(l).toMatchObject({ at: null, wall: '2026-09-25 14:00:00', msg: 'tick 60 appkey=*** price=71000', warn: true, err: false });
  });

  it('모르는 모양 · 깨진 JSON 은 원문이 곧 내용(줄을 버리지 않음)', () => {
    expect(parseLogLine('thread main panicked at src/x.rs', 2)).toMatchObject({ at: null, wall: null, msg: 'thread main panicked at src/x.rs', err: true });
    expect(parseLogLine('{"ts": broken', 2)).toMatchObject({ at: null, msg: '{"ts": broken' });
  });

  it('긴 JSON 배열은 개수로(10-28 미장 일봉 적재 줄 — 세션 40 + 기준지수 1), 원문은 그대로', () => {
    const days: string[] = [];
    for (const d = new Date(Date.UTC(2026, 8, 1)); d.getTime() <= Date.UTC(2026, 9, 27); d.setUTCDate(d.getUTCDate() + 1)) {
      const iso = d.toISOString().slice(0, 10);
      if (d.getUTCDay() !== 0 && d.getUTCDay() !== 6 && iso !== '2026-09-07') days.push(iso);
    }
    const results = [
      ...days.map((date, i) => (i === days.length - 1 ? `{"date": "${date}", "exit": 0, "refill": []}` : `{"date": "${date}", "exit": 0, "skipped": true}`)),
      '{"benchmark": "SPY", "exit": 0, "sessions": 40}',
    ];
    expect(days.length).toBe(40);
    expect(results.length).toBe(41);
    const text = `2026-10-27T21:40:12Z [ingest_daily] done market=US exit=0 results=[${results.join(', ')}]`;
    const l = parseLogLine(text, 9);
    expect(l).toMatchObject({ text, at: '2026-10-27T21:40:12.000Z', msg: 'done market=US exit=0 results=[41건]', err: false });
  });

  it('짧은 JSON 은 그대로, 따옴표 안 괄호는 셈에서 뺌, 짝은 맞는데 JSON 아닌 묶음(파이썬 repr)은 말줄임', () => {
    expect(parseLogLine('2026-10-27T00:20:06Z [ingest_daily] done market=KR exit=0 refill=[] last={"exit": 0}', 1).msg).toBe('done market=KR exit=0 refill=[] last={"exit": 0}');
    expect(parseLogLine('2026-10-27T00:20:06Z [ingest_daily] ids=["x]1", "y[2", "z}3", "w{4", "v5", "u6", "t7"] ok', 1).msg).toBe('ids=[7건] ok');
    expect(parseLogLine("2026-09-25 14:00:00 INFO refill dates=['2026-09-01', '2026-09-02', '2026-09-03', '2026-09-04'] done", 1).msg).toBe('refill dates=[…] done');
    expect(parseLogLine("2026-09-25 14:00:00 INFO state={'session': 'abc', 'seq': 42, 'resumed': True, 'shard': None}", 1).msg).toBe('state={…}');
  });

  it('긴 JSON 객체는 키 수로 — JSON 줄의 msg 안에서도', () => {
    const text = JSON.stringify({ ts: '2026-09-08T23:57:33.121072+00:00', level: 'INFO', logger: 'discord.gateway', msg: 'gateway state {"session": "abc", "seq": 42, "resumed": true, "shard": null}' });
    const l = parseLogLine(text, 2);
    expect(l).toMatchObject({ text, at: '2026-09-08T23:57:33.121Z', msg: 'gateway state {키 4개}' });
  });

  it('기본 로그 = 읽은 것 가운데 마지막 수정이 가장 늦은 것, 없으면 첫 로그', () => {
    const logs = [
      { id: 'discord', status: 'OK', modified_at: '2026-09-15T14:48:11.896758Z' },
      { id: 'kr', status: 'OK', modified_at: '2026-10-27T00:20:06.039746Z' },
      { id: 'us', status: 'MISSING', modified_at: null },
    ];
    expect(latestLog(logs)?.id).toBe('kr');
    expect(latestLog([{ id: 'x', status: 'MISSING', modified_at: null }])?.id).toBe('x');
    expect(latestLog([])).toBeNull();
  });
});
