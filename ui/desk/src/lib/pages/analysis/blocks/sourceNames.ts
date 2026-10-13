/**
 * 근거 구획의 원천 id → 화면 이름(2026-10-14 개편, 명세 문제 10 — `opendart_company+kis_sector_taxonomy+…`·`FHKST663300C0` 같은 id 가 화면에 그대로였다).
 * 표현 전용 사전이다: 값·판정을 만들지 않는다. 원 id 는 툴팁에 남는다. 사유 코드 레지스트리의 입력 이름 목록(`inputs.toml`, 백엔드 공백 G8)이
 * 생기면 그 생성 사전으로 옮기고 이 파일은 지운다.
 */
const NAMES: Readonly<Record<string, string>> = {
  opendart_company: '전자공시 기업 개황',
  opendart_document: '전자공시 사업보고서 원문',
  opendart_full_financial: '전자공시 전체 재무제표',
  opendart_multi_account: '전자공시 주요 계정',
  opendart_disclosure_list: '전자공시 공시 목록',
  structured_endpoints: '전자공시 구조화 공시',
  elestock: '임원·주요주주 소유 보고',
  majorstock: '대량보유 보고',
  tsstkAqDecsn: '자기주식 취득 결정',
  tsstkDpDecsn: '자기주식 처분 결정',
  cvbdIsDecsn: '전환사채 발행 결정',
  bdwtIsDecsn: '신주인수권부사채 발행 결정',
  piicDecsn: '유상증자 결정',
  kis_sector_taxonomy: 'KIS 업종 분류',
  kis_daily_market_cap: 'KIS 일별 시가총액',
  kis_quote_and_daily_history: 'KIS 시세 · 일봉',
  kis_value_master: 'KIS 밸류 자료',
  kis_FHPST04760000: 'KIS 신용잔고',
  FHKST663300C0: 'KIS 증권사 의견',
  FHKST663400C0: 'KIS 목표가 이력',
  FHPST04830000: 'KIS 공매도 일별',
  HHPST074500C0: 'KIS 대차 잔고',
  lake_bars_m1: '저장소 1분봉',
  derived_from_pinned_bars: '고정된 일봉에서 계산',
  naver_news_search: '네이버 뉴스 검색',
  investor_flows: '투자자별 매매(정산)',
  krx_short_interest: 'KRX 공매도 잔고',
  krx_openapi_daily: 'KRX 일별 자료',
  sec_edgar_companyfacts: 'SEC 재무 사실',
  sec_companyfacts_book: 'SEC 자본 · 주식 수',
  sec_facts_compact: 'SEC 요약 재무',
  sec_edgar_submissions: 'SEC 제출 목록',
  nasdaq_screener: '나스닥 종목 자료',
  finra_short_volume: 'FINRA 공매도 거래',
  finra_short_interest: 'FINRA 공매도 잔고',
};

/** `a+b+c` 꼴 원천 → 이름들. 사전에 없는 id 는 `unknown` 에 모은다(화면은 개수만, 원 id 는 툴팁). */
export function sourceNames(raw: string | null): { names: string[]; unknown: string[]; raw: string | null } {
  if (raw === null || raw === '') return { names: [], unknown: [], raw };
  const names: string[] = [];
  const unknown: string[] = [];
  for (const id of raw.split('+').map((x) => x.trim()).filter(Boolean)) {
    const n = Object.hasOwn(NAMES, id) ? NAMES[id] : null;
    if (n) names.push(n);
    else unknown.push(id);
  }
  return { names, unknown, raw };
}

/** 화면 글자 — 이름을 " · " 로, 사전에 없는 원천은 "이름 없는 원천 n". */
export function sourceText(raw: string | null): string {
  const r = sourceNames(raw);
  if (!r.names.length && !r.unknown.length) return '—';
  return [...r.names, ...(r.unknown.length ? [`이름 없는 원천 ${r.unknown.length}`] : [])].join(' · ');
}
