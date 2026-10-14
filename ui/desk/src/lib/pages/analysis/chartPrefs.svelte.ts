/**
 * 차트 보기 편의 상태(이 뷰어만) — 분봉에 장외 세션을 넣을지, 미장에서 TradingView 보조 차트를 볼지. 브라우저 저장소에 남긴다.
 * 무엇을 그릴지만 정한다: 봉 값은 서버(lake · 수집기 캐시)와 TradingView 위젯(자기 데이터) 그대로다.
 */
import { readJson, writeString } from '../../storage';

const KEY = 'analysis.chart';

export interface ChartPrefs {
  /** 분봉에 장외 세션(프리·애프터·주간거래) 포함 — 기본 켬. */
  ext: boolean;
  /** 미장 차트 칸: 우리 데이터 차트('ours') 또는 TradingView 위젯('tv'). */
  view: 'ours' | 'tv';
  /** 차트 왼쪽 위 범례를 펼쳐 둘지 — 기본 접힘(마지막 봉 OHLC 한 줄만, 2026-10-11 대표님 승인 D4 — 범례가 봉을 가리던 것). */
  legend: boolean;
  /** 첫 화면 차트의 [차트 읽기] — 켜면 지표 창 선택·계획 자리·참고 레벨까지, 끄면 겹침 예산(2026-10-14 D3 가). 기본 끔. */
  reading: boolean;
}

const DEFAULT: ChartPrefs = { ext: true, view: 'ours', legend: false, reading: false };

function isPrefs(value: unknown): value is ChartPrefs {
  if (typeof value !== 'object' || value === null) return false;
  const v = value as Record<string, unknown>;
  // legend · reading 은 나중에 더한 칸 — 이전 저장값(없음)도 받아 기본값을 채운다.
  return (
    typeof v.ext === 'boolean' &&
    (v.view === 'ours' || v.view === 'tv') &&
    (v.legend === undefined || typeof v.legend === 'boolean') &&
    (v.reading === undefined || typeof v.reading === 'boolean')
  );
}

export const chartPrefs = $state<ChartPrefs>({ ...DEFAULT, ...(readJson(KEY, isPrefs) ?? {}) });

function save(): void {
  writeString(KEY, JSON.stringify({ ...chartPrefs }));
}

export function toggleExt(): void {
  chartPrefs.ext = !chartPrefs.ext;
  save();
}

export function setLegend(open: boolean): void {
  chartPrefs.legend = open;
  save();
}

export function setReading(on: boolean): void {
  chartPrefs.reading = on;
  save();
}

export function setView(view: ChartPrefs['view']): void {
  chartPrefs.view = view;
  save();
}
