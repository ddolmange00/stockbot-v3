<script lang="ts">
  /**
   * P-07 섹터 퀵 모달(§6 — 가운데 720px · 폰 전체 시트). ui.sector_flow.v1 의 구획마다 상태 칩 + 기준일 + 낡으면 흐리게(§4.6):
   * 국장 = 강도(`kr_rs` — RS·순위·시총가중 수익률 vs 시장·구성 종목 수·생산자 선도/부진 표지) · 수급(`sector_flows` 의 같은 섹터 행 —
   * 키 이름표 사전(원 키는 툴팁), 금액 단위는 서버 `source_unit` 원문, coverage 만 백분율) · 분석(`analysis` — 상태 · 가격/수급 기준일 ·
   * 생산자 결합 거부 사유 원문 · 그 섹터 행의 signal 코드 · direction 라벨 · 수치 — 규칙 문장은 서버가 싣지 않는다). 미장 = 섹터 ETF 행
   * (실시간/일간 축을 섞지 않음) · 투자자 수급 미지원. 행 값은 구조 렌더러(ValueView)로 — 원문 JSON 문자열로 찍지 않는다.
   * 구성 종목 상·하위 5 와 관련 이벤트 3 은 계약 공백(D9) — 상·하위는 전 종목 오늘 등락 생산자가 없고(§21 day_change), 사건 행에는
   * 섹터 귀속이 없다. 구성 종목 명단 자체는 [지도에서 보기](§21 업종 멤버).
   * 부제는 시장·섹터만 — 한 구획의 상태가 모달 전체의 상태처럼 보이지 않게 한다.
   * 펀드 · ETF 분기 포지셔닝(N-PORT, plan/UI.md §26.5) = 흐름 지도 섹터 상세와 같은 칸 · 같은 응답 — 미장은 섹터 ETF 행의 서버 `atlas_sector`
   * (선언 매핑 fund_sectors)로 그 섹터를 찾는다(화면이 ETF → 섹터를 짐작하지 않음). 국장은 생산 전 공백.
   */
  import type { Row, SectionState } from '../../data/briefing';
  import { demandTopics, desk, retryTopic } from '../../data/client.svelte';
  import { currentError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { codeTip, say, term } from '../../glossary';
  import { now } from '../../now.svelte';
  import RowDefects from '../../pages/brief/RowDefects.svelte';
  import StateLine from '../../pages/brief/StateLine.svelte';
  import ValueView from '../../pages/brief/ValueView.svelte';
  import { ratioPct, textField } from '../../pages/brief/view';
  import { router } from '../../router.svelte';
  import SkKeyValues from '../../widgets/skeleton/SkKeyValues.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Unsupported from '../../widgets/state/Unsupported.svelte';
  import SectorFundPanel from '../../pages/atlas/flow/SectorFundPanel.svelte';
  import Modal from '../Modal.svelte';
  import { overlays, type OverlayEntry } from '../overlay.svelte';
  import { tip } from '../tooltip.svelte';

  let { entry, market, sector }: { entry: OverlayEntry; market: string; sector: string } = $props();

  // 브리핑 밖(지도·종목분석)에서 열려도 값이 오도록 열려 있는 동안 요구한다.
  $effect(() => demandTopics(`p07-${entry.id}`, ['sectorFlow']));

  const topic = $derived(desk.sectorFlow);
  const data = $derived(topic.env?.data ?? null);
  const error = $derived(currentError(topic));
  const kr = $derived(market === 'KR' && data ? (data.kr_rs.sectors?.find((s) => s.sector === sector) ?? null) : null);
  /**
   * 같은 이름의 수급 행 전부 — KIS 업종코드는 보드마다 따로라(코스피 0013 · 코스닥 1028 '전기·전자') 한 이름이 두 행일 수 있다.
   * 첫 행만 고르지 않고 모두 보이며, 보드는 생산자 `board` 원문으로만 가른다(코드 앞자리로 추정하지 않음 — 없으면 "보드 미표기").
   */
  const krFlows = $derived(market === 'KR' && data ? (data.sector_flows.sectors?.filter((r) => textField(r, 'sector') === sector) ?? []) : []);
  /** 행 머리 — 보드 글자(사전) · 업종코드 원문, 보드가 없으면 생산자 사유 또는 "보드 미표기". */
  function flowHead(r: Row): { board: string; code: string | null; tip: string | null } {
    const board = textField(r, 'board');
    const code = textField(r, 'sector_code');
    if (board !== null) return { board: say('exchange', board), code, tip: codeTip(term('exchange', board)) };
    const why = textField(r, 'board_blank_reason');
    return { board: '보드 미표기', code, tip: why ?? '생산자 행에 board 없음(이전 스냅샷)' };
  }
  /** 분석 행(형식 미정) 중 같은 섹터 — `sector` 문자열이 같은 객체만. */
  const krAnalysis = $derived.by(() => {
    if (market !== 'KR' || !data?.analysis.rows) return null;
    const hit = data.analysis.rows.find((r) => r !== null && typeof r === 'object' && !Array.isArray(r) && (r as Record<string, unknown>).sector === sector);
    return (hit as Record<string, unknown> | undefined) ?? null;
  });
  /** 미장 — 실시간 축에 있으면 그 행, 없으면 일간 축의 행(두 축을 섞지 않고 어느 축인지 함께 적는다). */
  const us = $derived.by(() => {
    if (market !== 'US' || !data) return null;
    const bySymbol = (rows: Row[] | null) => rows?.find((r) => textField(r, 'symbol') === sector) ?? null;
    const live = bySymbol(data.us_sectors.live.rows);
    if (live) return { axis: '실시간', date: data.us_sectors.live.fetched_at, row: live };
    const daily = bySymbol(data.us_sectors.daily.rows);
    return daily ? { axis: `일간${data.us_sectors.daily.kst_date ? ` ${data.us_sectors.daily.kst_date}` : ''}`, date: null, row: daily } : null;
  });

  /** 수급 행 키 이름표(원 키는 툴팁 — 사전에 없는 키는 원문 키 그대로). */
  const FLOW_LABELS: Readonly<Record<string, string>> = {
    foreign_net: '외국인 순매수',
    institution_net: '기관 순매수',
    total_net: '외국인+기관 합계',
    symbol_count: '업종 종목 수',
    covered_count: '수급 확보 종목 수',
    coverage: '커버리지',
    sector_code: '업종코드',
    board: '보드',
    board_blank_reason: '보드 공백 사유',
  };
  /** coverage = 0~1 비율 → 백분율(원값은 툴팁). */
  const FLOW_FORMATS: Readonly<Record<string, (v: number) => string>> = { coverage: ratioPct };

  /** §4.6 — STALE 구획의 값은 흐리게 유지(0·빈칸으로 바꾸지 않음). */
  const stale = (s: SectionState | null) => s?.health === 'STALE';
  const pctText = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}%`);

  /** 흐름 지도(§5.7.2)로 — 국장은 섹터 이름이 지도 분야·섹터 이름과 글자가 같으면 그 단계로 연다(짐작해 잇지 않음). */
  function openMap() {
    overlays.close(entry.id, false);
    router.navigate(market === 'KR' ? `/brief/map/KR/${encodeURIComponent(sector)}?view=flow` : `/brief/map/${market === 'US' ? 'US' : 'KR'}?view=flow`);
  }
</script>

<Modal {entry} title="섹터 퀵 · {sector}">
  {#snippet subtitle()}
    <span class="ids">
      <span class="mkt mono">{market}</span>
      <span>{sector}</span>
    </span>
  {/snippet}

  <div class="sec-body">
    {#if data === null}
      {#if error}
        <ErrorState {error} retryAt={topic.kind === 'error' ? topic.retryAt : null} pending={topic.kind === 'loading'} onretry={() => retryTopic('sectorFlow')} />
      {:else}
        <SkKeyValues labels={['RS', '순위', '시총가중 수익률', '시장 수익률', '구성 종목 수', '선도·부진']} />
      {/if}
    {:else if market === 'KR'}
      <section aria-labelledby="sm-{entry.id}-rs">
        <h3 id="sm-{entry.id}-rs">강도</h3>
        <StateLine state={data.kr_rs.state} date={data.kr_rs.ref_date ? `기준일 ${data.kr_rs.ref_date}` : null} />
        {#if data.kr_rs.sectors === null}
          <Blank reason={data.kr_rs.state.blank_reason ?? data.kr_rs.blank_reason} compact />
        {:else if kr}
          <dl class="kv" class:dim={stale(data.kr_rs.state)}>
            <div><dt>RS</dt><dd class="tnum">{kr.rs_pct === null ? '—' : kr.rs_pct.toFixed(2)}</dd></div>
            <div><dt>순위</dt><dd class="tnum">{kr.rank ?? '—'}{kr.rank !== null ? ` / ${data.kr_rs.sectors.length}` : ''}</dd></div>
            <div><dt>시총가중 수익률</dt><dd class="tnum">{pctText(kr.cap_weighted_return_pct)}</dd></div>
            <div><dt>시장 수익률</dt><dd class="tnum">{pctText(kr.market_return_pct)}</dd></div>
            <div><dt>구성 종목 수</dt><dd class="tnum">{kr.member_count ?? '—'}</dd></div>
            <!-- 생산자 표지(is_leading · is_lagging)만 옮긴다 — 둘 다 아니면 표지 없음("—"), 화면이 판정을 만들지 않는다. -->
            <div><dt>선도·부진</dt><dd>{kr.is_leading ? '선도' : kr.is_lagging ? '부진' : '—'}</dd></div>
          </dl>
        {:else}
          <p class="dim">kr_rs {data.kr_rs.sectors.length}섹터 중 이 섹터 없음({sector})</p>
        {/if}
      </section>

      <section aria-labelledby="sm-{entry.id}-flow">
        <h3 id="sm-{entry.id}-flow">수급</h3>
        <StateLine
          state={data.sector_flows.state}
          date={[data.sector_flows.data_date ? `기준일 ${data.sector_flows.data_date}` : null, data.sector_flows.source_unit ? `단위 ${data.sector_flows.source_unit}` : null]
            .filter(Boolean)
            .join(' · ') || null}
        />
        {#if data.sector_flows.sectors === null}
          <Blank reason={data.sector_flows.state.blank_reason ?? data.sector_flows.blank_reason} compact />
        {:else if krFlows.length > 0}
          <!-- 행 원문 값 그대로(구조 렌더러) — 키는 이름표 사전(원 키는 툴팁), coverage(0~1 비율)만 백분율(원값은 툴팁).
               금액 단위는 서버 source_unit 원문 그대로(위 상태 줄) — 생산자가 공식 문서 미확인이라 적어 환산하지 않는다.
               같은 이름이 보드별로 여러 행이면 행마다 머리(섹터 · 보드 · 업종코드)를 달아 가른다. -->
          {#each krFlows as r, i (i)}
            {@const h = flowHead(r)}
            <div class:faded={stale(data.sector_flows.state)}>
              <p class="row-head">{sector} · <span use:tip={h.tip}>{h.board}</span>{#if h.code}<span class="dim-code mono"> {h.code}</span>{/if}</p>
              <ValueView value={r} labels={FLOW_LABELS} formats={FLOW_FORMATS} />
            </div>
          {/each}
        {:else}
          <p class="dim">업종 수급 {data.sector_flows.sectors.length}개 업종 중 {sector} 없음</p>
        {/if}
        <RowDefects defects={data.row_defects} cuts={data.list_cuts} prefixes={['$.data.sector_flows']} />
      </section>

      <section aria-labelledby="sm-{entry.id}-an">
        <h3 id="sm-{entry.id}-an">분석 · analysis</h3>
        <StateLine
          state={data.analysis.state}
          date={[data.analysis.price_date ? `가격 ${data.analysis.price_date}` : null, data.analysis.flow_date ? `수급 ${data.analysis.flow_date}` : null]
            .filter(Boolean)
            .join(' · ') || null}
        />
        <!-- 생산자가 결합을 거부한 사유(날짜 불일치 등)는 원문 그대로 — 상태 줄이 이미 사유를 싣고 있으면(정상 아님) 다시 적지 않는다. -->
        {#if data.analysis.state.blank_reason && data.analysis.state.health === 'LIVE'}<Blank reason={data.analysis.state.blank_reason} compact />{/if}
        {#if krAnalysis}
          <!-- 그 섹터 행 = signal 코드 · direction 라벨 · 수치(생산자 원문, 규칙 문장 없음). -->
          <div class:faded={stale(data.analysis.state)}>
            <dl class="kv">
              {#if textField(krAnalysis, 'signal') !== null}<div><dt>signal</dt><dd class="mono">{textField(krAnalysis, 'signal')}</dd></div>{/if}
              {#if textField(krAnalysis, 'direction') !== null}<div><dt>direction</dt><dd>{textField(krAnalysis, 'direction')}</dd></div>{/if}
            </dl>
            <ValueView value={Object.fromEntries(Object.entries(krAnalysis).filter(([k]) => k !== 'signal' && k !== 'direction' && k !== 'sector'))} />
          </div>
        {:else if data.analysis.rows !== null}
          <p class="dim">analysis {data.analysis.rows.length}행 중 이 섹터 행 없음</p>
        {/if}
      </section>
    {:else}
      <section aria-labelledby="sm-{entry.id}-us">
        <h3 id="sm-{entry.id}-us">섹터 ETF{us ? ` · ${us.axis}` : ''}</h3>
        <StateLine state={data.us_sectors.state} missing="us_sectors 구획 상태 없음" date={us?.date ? `수신 ${kstStamp(us.date, now.ms)}` : null} />
        {#if us}
          <!-- 아틀라스 섹터(서버 atlas_sector)는 아래 펀드 포지셔닝 칸이 쓴다 — 원 행 표에는 다시 적지 않는다. -->
          <ValueView value={Object.fromEntries(Object.entries(us.row).filter(([k]) => !k.startsWith('atlas_sector')))} />
        {:else}
          <p class="dim">
            us_sectors 실시간·일간 축에 이 심볼이 없습니다({sector}){data.us_sectors.live.blank_reason ? ` — 실시간: ${data.us_sectors.live.blank_reason}` : ''}{data
              .us_sectors.daily.blank_reason
              ? ` · 일간: ${data.us_sectors.daily.blank_reason}`
              : ''}
          </p>
        {/if}
      </section>
      <section aria-labelledby="sm-{entry.id}-uf">
        <h3 id="sm-{entry.id}-uf">수급</h3>
        <p><Unsupported market="미장" reason={data.us_flows_blank_reason ?? '미장 대체지표 계약 공백'} /></p>
      </section>
    {/if}

    <section aria-label="펀드 · ETF 분기 포지셔닝">
      {#if market === 'US'}
        {@const atlas = us ? textField(us.row, 'atlas_sector') : null}
        {#if atlas}
          <SectorFundPanel market="US" sectorId={atlas} />
        {:else}
          <h3>펀드 · ETF 분기 포지셔닝</h3>
          <p class="dim">{us ? (textField(us.row, 'atlas_sector_blank_reason') ?? '이 섹터 ETF 의 아틀라스 섹터를 서버가 적지 않음') : '이 섹터 ETF 행이 응답에 없어 아틀라스 섹터를 정하지 못함'}</p>
        {/if}
      {:else}
        <SectorFundPanel market="KR" sectorId={sector} />
      {/if}
    </section>

    <section aria-labelledby="sm-{entry.id}-mv">
      <h3 id="sm-{entry.id}-mv">상승·하락 상위 5</h3>
      <ContractGap field="구성 종목 상·하위 5" reason="전 종목 오늘 등락 생산자 없음(지도 day_change 공백과 같음) — 구성 종목 명단은 [지도에서 보기]" compact />
    </section>

    <section aria-labelledby="sm-{entry.id}-ev">
      <h3 id="sm-{entry.id}-ev">관련 이벤트 3</h3>
      <ContractGap field="관련 이벤트" reason="사건 행에 섹터 귀속이 없음 — 사건을 섹터로 묶는 생산자 없음" compact />
    </section>
  </div>

  {#snippet footer()}
    <div class="actions">
      <button type="button" class="act" onclick={openMap}>지도에서 보기</button>
    </div>
  {/snippet}
</Modal>

<style>
  .ids {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 10px;
  }

  .mkt {
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 0 6px;
  }

  .dim {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .row-head {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .dim-code {
    color: var(--ink3);
  }

  .sec-body {
    display: grid;
    gap: 18px;
  }

  section {
    display: grid;
    gap: 6px;
  }

  h3 {
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink3);
  }

  .kv {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    column-gap: 12px;
    margin: 0;
  }

  .kv div {
    display: contents;
  }

  dt,
  dd {
    display: flex;
    align-items: center;
    min-height: var(--kv-row-h);
    font-size: var(--fs-13);
  }

  dt {
    color: var(--ink3);
  }

  dd {
    margin: 0;
    color: var(--ink);
  }

  /* STALE 구획 — 값은 흐리게 유지(§4.6). */
  .kv.dim dd {
    color: var(--ink3);
  }

  .faded {
    opacity: 0.6;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
  }

  .act {
    height: 34px;
    padding: 0 12px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--s1);
    color: var(--ink);
    font-size: var(--fs-14);
    transition: background var(--dur-hover) var(--ease);
  }

  .act:hover {
    background: var(--s2);
  }

</style>
