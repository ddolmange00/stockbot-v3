/**
 * 절 값(G15 '지금 값', `ui.company_report_data.v1` — 8f f90e60e45) — 연 종목 하나의 리포트 배치 절을 리포트 없이 받는다(D1 가: 절마다
 * 지금 값 = 이것, 리포트 줄 = 리포트 문서).
 *
 * - 절이 화면 가까이 올 때(`need`) 그 절만 묻는다. 한 작업 차례(`setTimeout 0` — 절마다 관측자 콜백이 따로라 그 사이 마이크로태스크가
 *   돈다)에 필요해진 절은 한 요청으로 묶는다(서버가 요청한 절의 원천만 읽고 빌더를 한 번 돌린다 — 절마다 따로 물으면 공유 원천을 여러
 *   번 읽는다). 받은 절은 종목이 바뀔 때까지 다시 묻지 않는다 — 예외는 [다시 시도]와 새 분석 세대(`refresh` — 보이는 절만 값을 둔 채
 *   다시 받고, 안 보이는 절은 비워 그 탭이 열릴 때 새로 받는다: 서버가 절 묶음마다 수 초~20 초라 한 번에 다 묻지 않는다).
 * - 종목은 부를 때마다 함께 받는다(`market`·`symbol`) — 종목이 바뀐 첫 부름이 지난 종목의 상태를 버리고 진행 중 응답을 무시한다.
 *   페이지 효과의 실행 순서에 기대지 않는다.
 * - 서버가 요청 때 빌더를 돌린다(밸류에이션 밴드가 수 초) — 무거운 조회 제한 시간. 실패는 서버 문장 그대로(422 절·종목 · 503 빌더 사유).
 * - FIXTURE(예제) 모드에서는 묻지 않는다.
 */
import { desk } from '../../../data/client.svelte';
import { fetchCompanyReportData, type ReportValuesData, type RequestError } from '../../../data/companyReport';

/**
 * 절 하나의 상태. 받은 값은 그 요청이 물은 절 전체의 응답이다(표·입력을 절로 고르는 것은 `sectionValues`).
 * 받은 값이 있는 절을 다시 받을 때(`refresh` — 새 분석 세대)는 값을 지우지 않는다: `refreshing` = 다시 받는 중(시작 시각),
 * `refreshError` = 다시 받기 실패(직전 값을 그대로 보이고 실패는 작은 표지로 — 정민님 10-19 "왜 나왔다가 안 나왔다").
 */
export type ValuesSlot =
  | { status: 'loading'; since: number }
  | { status: 'ready'; data: ReportValuesData; refreshing?: number; refreshError?: RequestError }
  | { status: 'failed'; error: RequestError };

export class ReportDataTracker {
  private slots = $state.raw<Readonly<Record<string, ValuesSlot>>>({});
  private key: string | null = null;
  private market: 'KR' | 'US' | null = null;
  private symbol: string | null = null;
  private seq = 0;
  private pending = new Set<string>();
  private scheduled = false;
  private disposed = false;

  /** 종목 `market`·`symbol` 의 절 `section`(배치 절 id) 상태 — 그 종목을 아직 묻지 않았으면 null. */
  slot(market: 'KR' | 'US' | null, symbol: string | null, section: string): ValuesSlot | null {
    // 상태를 먼저 읽는다 — 첫 부름이 `need` 전(`key` 미정)이어도 그 읽기가 의존으로 잡혀, 값이 오면 다시 그린다(`key` 는 반응 상태가 아님).
    const slots = this.slots;
    return market && symbol && this.key === `${market}:${symbol}` ? (slots[section] ?? null) : null;
  }

  /** 절이 화면 가까이 왔다 — 아직 묻지 않았으면 이번 틱의 묶음에 넣는다. */
  need(market: 'KR' | 'US' | null, symbol: string | null, section: string): void {
    if (this.disposed || !market || !symbol || desk.fixture) return;
    this.select(market, symbol);
    if (Object.hasOwn(this.slots, section)) return;
    this.pending.add(section);
    this.slots = { ...this.slots, [section]: { status: 'loading', since: Date.now() } };
    if (this.scheduled) return;
    this.scheduled = true;
    setTimeout(() => {
      this.scheduled = false;
      void this.flush();
    }, 0);
  }

  /**
   * 한 탭에 같이 보이는 절(`order` — 문서 순서) 가운데 앞 절이 이미 이 절과 같은 상태(받는 중 · 같은 실패)를 보이는가. 그러면 이 절은
   * 그 줄을 다시 쓰지 않는다 — 한 요청으로 묶인 절들이 같은 실패를 절마다 되풀이하던 것(정민님 10-20 "지금 값을 받지 못함 — 20초 안에
   * 응답이 없음"이 블록마다). 다른 실패(다른 코드 · 문장)는 제 줄을 그대로 쓴다.
   */
  echoes(market: 'KR' | 'US' | null, symbol: string | null, order: readonly string[], section: string): boolean {
    const mine = this.slot(market, symbol, section);
    if (!mine || mine.status === 'ready') return false;
    for (const id of order) {
      if (id === section) return false;
      const s = this.slot(market, symbol, id);
      if (!s || s.status !== mine.status) continue;
      if (s.status === 'loading') return true;
      if (s.status === 'failed' && mine.status === 'failed' && s.error.code === mine.error.code && s.error.message === mine.error.message) return true;
    }
    return false;
  }

  /** 실패한 절과 같은 실패를 보인 같은 탭의 절(`order`)을 한 번에 다시 묻는다(한 요청 묶음). */
  retryAlike(market: 'KR' | 'US' | null, symbol: string | null, order: readonly string[], section: string): void {
    const mine = this.slot(market, symbol, section);
    if (mine?.status !== 'failed') return this.retry(market, symbol, section);
    for (const id of order) {
      const s = this.slot(market, symbol, id);
      if (s?.status === 'failed' && s.error.code === mine.error.code && s.error.message === mine.error.message) this.retry(market, symbol, id);
    }
  }

  /** 실패한 절을 다시 묻는다(다시 받기에 실패한 절은 값을 둔 채 다시 받는다). */
  retry(market: 'KR' | 'US' | null, symbol: string | null, section: string): void {
    const s = this.slot(market, symbol, section);
    if (s?.status === 'ready' && s.refreshError) return this.again([[section, s.data]]);
    if (s?.status !== 'failed') return;
    this.slots = Object.fromEntries(Object.entries(this.slots).filter(([id]) => id !== section));
    this.need(market, symbol, section);
  }

  /**
   * 새 분석 세대가 나왔다 — 보이는 절(`visible`)은 값을 그대로 두고 `refreshing` 을 달아 다시 받고, 그 밖의 받은 절은 비워 그 탭이 열릴 때
   * `need` 로 새로 받는다(안 보이는 절까지 한 요청에 묶으면 제한 시간을 넘긴다). 받는 중 · 실패한 절은 건드리지 않는다.
   */
  refresh(market: 'KR' | 'US' | null, symbol: string | null, visible: readonly string[]): void {
    if (this.disposed || !market || !symbol || desk.fixture || this.key !== `${market}:${symbol}`) return;
    const ready = Object.entries(this.slots).flatMap(([id, s]) => (s.status === 'ready' ? [[id, s.data] as [string, ReportValuesData]] : []));
    const hidden = new Set(ready.filter(([id]) => !visible.includes(id)).map(([id]) => id));
    if (hidden.size) this.slots = Object.fromEntries(Object.entries(this.slots).filter(([id]) => !hidden.has(id)));
    this.again(ready.filter(([id]) => visible.includes(id)));
  }

  /** 받은 값을 둔 채 그 절들을 이번 틱 묶음으로 다시 묻는다. */
  private again(ready: [string, ReportValuesData][]): void {
    if (!ready.length) return;
    const since = Date.now();
    const next: Record<string, ValuesSlot> = { ...this.slots };
    for (const [id, data] of ready) next[id] = { status: 'ready', data, refreshing: since };
    this.slots = next;
    for (const [id] of ready) this.pending.add(id);
    if (this.scheduled) return;
    this.scheduled = true;
    setTimeout(() => {
      this.scheduled = false;
      void this.flush();
    }, 0);
  }

  /** 멈추고 버린다(페이지를 떠날 때). */
  dispose(): void {
    this.disposed = true;
    this.seq++;
    this.pending.clear();
  }

  /** 다른 종목이면 지난 종목의 상태와 묶음을 버린다(진행 중 응답은 `seq` 로 무시). */
  private select(market: 'KR' | 'US', symbol: string): void {
    const key = `${market}:${symbol}`;
    if (this.key === key) return;
    this.key = key;
    this.market = market;
    this.symbol = symbol;
    this.seq++;
    this.slots = {};
    this.pending.clear();
  }

  /** 지금 종목의 묶음을 보낸다(묶는 사이 종목이 바뀌었으면 새 종목의 것 — `select` 가 지난 묶음을 버렸다). */
  private async flush(): Promise<void> {
    const { market, symbol } = this;
    const asked = [...this.pending];
    this.pending.clear();
    if (this.disposed || !market || !symbol || asked.length === 0) return;
    const seq = this.seq;
    const got = await fetchCompanyReportData(market, symbol, asked);
    if (seq !== this.seq) return;
    const next: Record<string, ValuesSlot> = { ...this.slots };
    for (const section of asked) {
      const was = next[section];
      if (got.ok) next[section] = { status: 'ready', data: got.value.data };
      // 다시 받기 실패 — 직전 값을 지우지 않는다.
      else if (was?.status === 'ready') next[section] = { status: 'ready', data: was.data, refreshError: got.error };
      else next[section] = { status: 'failed', error: got.error };
    }
    this.slots = next;
  }
}

/** 한 절의 몫 — 그 절의 표 · 그 표가 읽는 입력 · 근거 · 요지 상태(리스크 절일 때). */
export interface SectionValues {
  tableIds: string[];
  tables: ReportValuesData['tables'];
  inputs: ReportValuesData['inputs'];
  evidence: ReportValuesData['evidence'];
  digest: ReportValuesData['disclosure_digest'];
  as_of: string;
}

/** 응답에서 절 `section` 의 몫만 고른다(값은 그대로). */
export function sectionValues(data: ReportValuesData, section: string): SectionValues {
  const tableIds = [...data.tables.values()].filter((t) => t.section === section).map((t) => t.id);
  const reads = new Set(tableIds.flatMap((id) => data.tables.get(id)?.inputs ?? []));
  return {
    tableIds,
    tables: data.tables,
    inputs: data.inputs.filter((i) => reads.has(i.id)),
    evidence: data.evidence,
    digest: section === 'risks' ? data.disclosure_digest : null,
    as_of: data.as_of,
  };
}
