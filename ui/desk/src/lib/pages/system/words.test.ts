/** 시스템 화면의 말 — 러너 경보 근거 · 판단 입력 축 · 날짜 묶음이 코드 없는 한국어로 나온다(2026-10-26 정민님 폰 점검). */
import { describe, expect, it, vi } from 'vitest';
import { alertWords, axisName, dayRuns, koreanOnly, slaValue, systemWords } from './words';

vi.hoisted(() => {
  vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

const CODE = /sla:|_NS|_BYTES|observed|budget|paper_manual|PAPER|@\d|[A-Z]{2,}_[A-Z]/;

describe('폰 서버 문장의 개발 이름', () => {
  it('아는 이름만 말로 · 괄호 속 개발 이름은 괄호째 · 원천 이름 괄호는 그대로 · 원문은 raw', () => {
    const jf = systemWords('러너 기록(runtime.sqlite)이 아직 없거나 열지 않아 잡주 거르개 판정 건강을 읽지 못함 — 사유는 runner_alerts 읽은 줄');
    expect(jf.text).toBe('러너 기록이 아직 없거나 열지 않아 잡주 거르개 판정 건강을 읽지 못함 — 사유는 러너 경보 기록 읽은 줄');
    expect(jf.raw).toContain('runtime.sqlite');
    expect(systemWords('러너 알림 기록(alert_event)이 아직 없음 — <state>/runtime.sqlite — 러너 기록이 아직 만들어지지 않음(자동매매 시작 전)').text).toBe(
      '러너 알림 기록이 아직 없음 — 러너 기록 파일 — 러너 기록이 아직 만들어지지 않음(자동매매 시작 전)',
    );
    expect(systemWords('활성 배포 세트 없음 — stockctl packages activate 전').text).toBe('활성 배포 세트 없음 — 배포 세트 켜기 전');
    expect(systemWords('operator:dashboard — 점검').text).toBe('운영자(데스크 화면) — 점검');
    expect(systemWords('ACCOUNT_OPEN')).toEqual({ text: '계좌 개설 상태', raw: 'ACCOUNT_OPEN' });
    expect(systemWords('ACCOUNT_OPEN 아님').text).toBe('ACCOUNT_OPEN 아님'); // 코드 하나뿐인 사유만
    expect(systemWords('공매도 거래(FINRA) 지연')).toEqual({ text: '공매도 거래(FINRA) 지연', raw: null });
    expect(systemWords('이번 달·지난달 D1 파티션에 커밋된 세대가 없음').text).toBe('이번 달·지난달 일봉 저장 기록이 없음');
    expect(systemWords('005930 timeout 외 1건').text).toBe('005930 시간 초과 외 1건');
    expect(systemWords(null)).toEqual({ text: '', raw: null });
  });
});

describe('러너 경보 근거', () => {
  it('SLA 시간 · 크기 · 횟수 — 관측 범위와 기준을 단위로(근거 순서는 시각 순이 아님)', () => {
    const step = alertWords(['sla:HOST_STEP_P99_NS:observed=369781900:budget=25000000', 'soak-sample:stock-host.execution.v1:41708-1792599981076946000:1', 'sla:HOST_STEP_P99_NS:observed=421739300:budget=25000000']);
    expect(step).toEqual({ title: '러너 한 박자 처리 시간(느린 1%)', detail: '370ms ~ 422ms — 기준 25ms', lines: [], rest: 0 });
    expect(alertWords(['sla:RSS_BYTES:observed=3536883712:budget=536870912']).detail).toBe('3.3GB — 기준 512MB');
    expect(alertWords(['sla:REACTION_P99_NS:budget=2000000000']).detail).toBe('기준 2초 넘음');
    expect(alertWords(['sla:RESTARTS:observed=1:budget=0']).detail).toBe('1회 — 기준 0회');
  });

  it('모의 계좌 수동 주문 — 레인 · 측 · 종목 · 전략 이름', () => {
    const w = alertWords([
      'paper_manual:KR-PAPER-1=buy:018880:S09_VALUE_PULLBACK_BUY@1.4.0:D1_SETUP_D3_DOWNTREND_SUPPORT_LADDER_T4:DAYS:1@1792627407919353200#KR-PAPER-1,buy:096530:S12_STRUCTURE_PULLBACK@1.1.0:D1_SETUP_C8_FVG_FILL_T4:DAYS:1@1792627405979089600#KR-PAPER-1',
    ]);
    expect(w.title).toBe('국장 모의 계좌 수동 주문 2건');
    expect(w.detail).toBe('매수 018880 가치 눌림 매수 외 1건');
    expect(w.lines).toEqual(['매수 018880 가치 눌림 매수', '매수 096530 구조 눌림']);
  });

  it('읽지 못한 모양은 코드 대신 "기타 경보"', () => {
    expect(alertWords(['weird:THING=1'])).toEqual({ title: '기타 경보', detail: null, lines: [], rest: 1 });
    expect(alertWords(null).title).toBe('기타 경보');
  });

  it('화면 글에 원장 코드가 없다', () => {
    for (const ev of [['sla:WAL_BYTES:observed=171099608:budget=67108864'], ['sla:EXECUTION_DEADLINE_MISSES:observed=1:budget=0'], ['sla:PM_DEADLINE_MISSES:observed=1:budget=0']]) {
      const w = alertWords(ev);
      expect(`${w.title} ${w.detail ?? ''} ${w.lines.join(' ')}`).not.toMatch(CODE);
    }
    expect(slaValue('WAL_BYTES', 67108864)).toBe('64MB');
    expect(slaValue('HOST_STEP_P95_NS', 1500000)).toBe('1.5ms');
  });
});

describe('판단 입력 축 이름', () => {
  it('알려진 축 · 봉 주기 조합 · 모르는 축', () => {
    expect(axisName('deploy.live_tape')).toBe('실시간 체결 시세');
    expect(axisName('pkg.OHLCV.D1')).toBe('일봉 — 전략 입력');
    expect(axisName('runtime.OHLCV.M15')).toBe('15분봉 — 러너 기록');
    expect(axisName('scan.us_cot')).toBe('미장 선물 포지션 보고');
    expect(axisName('scan.new_thing')).toBe('기타 입력');
    expect(axisName(null)).toBe('이름 없는 입력');
  });
});

describe('서버 문장 · 날짜 묶음', () => {
  it('영어 원문 · 명령줄 · 경로 문장은 내지 않는다', () => {
    expect(koreanOnly('선택 거래일 브리핑 미생성.')).toBe('선택 거래일 브리핑 미생성.');
    expect(koreanOnly("the archive did not keep date=2026-10-25's exchange directory")).toBeNull();
    expect(koreanOnly('보류 — resolve with --evidence <csv>')).toBeNull();
    expect(koreanOnly(null)).toBeNull();
  });

  it('이어진 같은 값의 날은 한 줄', () => {
    const runs = dayRuns([
      { date: '2026-10-22', value: 'A' },
      { date: '2026-10-20', value: 'A' },
      { date: '2026-10-21', value: 'A' },
      { date: '2026-10-19', value: 'B' },
      { date: '2026-10-23', value: 'A' },
    ]);
    expect(runs).toEqual([
      { label: '10.19', value: 'B' },
      { label: '10.20~10.23 4일', value: 'A' },
    ]);
  });
});
