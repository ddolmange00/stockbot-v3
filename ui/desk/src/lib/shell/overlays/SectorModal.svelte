<script lang="ts">
  /**
   * P-07 섹터 퀵 모달(§6 — 가운데 720px · 폰 전체 시트). ui.sector_flow.v1 의 구획마다 상태 칩 + 기준일 + 낡으면 흐리게(§4.6):
   * 국장 = 수급(`sector_flows` 의 같은 섹터 행 — 키 이름표 사전(원 키는 툴팁), 금액 단위는 서버 `source_unit` 원문, coverage 만
   * 백분율). 옛 강도(`kr_rs`)·분석(`analysis`) 칸은 퇴역 생산자와 함께 지웠다(FIX-1021 B6). 미장 = 섹터 ETF 행(실시간/일간 축을 섞지
   * 않음) · 투자자 수급 미지원. 행 값은 구조 렌더러(ValueView)로 — 원문 JSON 문자열로 찍지 않는다.
   * 국장 구성 종목 상승·하락 상위 5 = 시장 지도(`ui.market_map.v1`)에서 이름이 같은 업종(보드별 같은 이름이면 모두)의 종목 등락 —
   * 장중 스윕이 LIVE 면 오늘 등락, 아니면 지난 완료 세션 종가 등락(한 목록에 섞지 않음, pages/atlas/dayChange.ts). 미장은 섹터 ETF →
   * 지도 섹터 매핑이 없어 공백. 관련 이벤트 3 은 계약 공백 — 사건 행에 섹터 귀속이 없다.
   * 부제는 시장·섹터만 — 한 구획의 상태가 모달 전체의 상태처럼 보이지 않게 한다.
   * 펀드 · ETF 분기 포지셔닝(N-PORT, plan/UI.md §26.5) = 흐름 지도 섹터 상세와 같은 칸 · 같은 응답 — 미장은 섹터 ETF 행의 서버 `atlas_sector`
   * (선언 매핑 fund_sectors)로 그 섹터를 찾는다(화면이 ETF → 섹터를 짐작하지 않음). 국장은 생산 전 공백.
   */
  import type { Row, SectionState } from '../../data/briefing';
  import { bpPct, dayChanges, sectorMovers } from '../../pages/atlas/dayChange';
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
  $effect(() => demandTopics(`p07-${entry.id}`, market === 'KR' ? ['sectorFlow', 'atlasMapKr', 'atlasIntradayKr'] : ['sectorFlow']));

  const topic = $derived(desk.sectorFlow);
  const data = $derived(topic.env?.data ?? null);
  const error = $derived(currentError(topic));
  /** 국장 상승·하락 상위 5 — 지도에서 이름(또는 업종코드)이 같은 업종 전부의 구성 종목. */
  const movers = $derived.by(() => {
    const map = market === 'KR' ? (desk.atlasMapKr.env?.data ?? null) : null;
    if (map === null) return null;
    const ch = dayChanges(map, desk.atlasIntradayKr.env?.data ?? null);
    const hits = map.sectors.map((g, i) => ({ g, i })).filter(({ g }) => g.name === sector || g.code === sector);
    const parts = hits.map(({ i }) => sectorMovers(map, i, ch, 5));
    const all = parts.flatMap((p) => [...p.up, ...p.down]);
    return {
      ch,
      found: hits.length > 0,
      up: [...all].filter((r) => r.bp > 0).sort((a, b) => b.bp - a.bp).slice(0, 5),
      down: [...all].filter((r) => r.bp < 0).sort((a, b) => a.bp - b.bp).slice(0, 5),
      members: parts.reduce((n, p) => n + p.members, 0),
      known: parts.reduce((n, p) => n + p.known, 0),
      dates: [...new Set(parts.flatMap((p) => p.dates))].sort().reverse(),
    };
  });
  const moversError = $derived(market === 'KR' ? currentError(desk.atlasMapKr) : null);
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
        <SkKeyValues labels={['수급', '기준일', '업종코드']} />
      {/if}
    {:else if market === 'KR'}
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

    {#if market === 'KR'}
      <section aria-labelledby="sm-{entry.id}-mv">
        <h3 id="sm-{entry.id}-mv">상승·하락 상위 5</h3>
        {#if movers === null}
          {#if moversError}
            <ErrorState error={moversError} retryAt={desk.atlasMapKr.kind === 'error' ? desk.atlasMapKr.retryAt : null} pending={desk.atlasMapKr.kind === 'loading'} onretry={() => retryTopic('atlasMapKr')} />
          {:else}
            <SkKeyValues labels={['상승', '하락']} />
          {/if}
        {:else if !movers.found}
          <p class="dim">시장 지도 업종에 '{sector}' 이름이 없음 — 구성 종목은 [지도에서 보기]</p>
        {:else}
          <p class="dim" use:tip={movers.ch.rule}>
            {movers.ch.basis === 'LIVE'
              ? `오늘 · 장중 스윕${movers.ch.asOf ? ` ${kstStamp(movers.ch.asOf, now.ms)}` : ''}`
              : `지난 세션 종가 등락${movers.dates.length ? ` · ${movers.dates[0]}${movers.dates.length > 1 ? ` 외 ${movers.dates.length - 1}일` : ''}` : ''}`}
            · 값 있는 종목 {movers.known}/{movers.members}
          </p>
          <div class="movers">
            {#each [['상승', movers.up], ['하락', movers.down]] as const as [label, rows] (label)}
              <div>
                <h4>{label}</h4>
                {#if rows.length === 0}
                  <p class="dim">{label} 종목 없음</p>
                {:else}
                  <ol>
                    {#each rows as r (r.code)}
                      <li><span class="nm">{r.name}</span> <span class="mono dim-code">{r.code}</span> <span class="tnum {r.bp > 0 ? 'up' : 'down'}" title={r.date ? `종가 ${r.date}` : undefined}>{bpPct(r.bp)}</span></li>
                    {/each}
                  </ol>
                {/if}
              </div>
            {/each}
          </div>
        {/if}
      </section>
    {:else}
      <ContractGap field="섹터 퀵 › 상승·하락 상위 5(미장)" reason="섹터 ETF → 시장 지도 섹터 매핑이 서버에 없음(atlas_sector 는 펀드 분류)" />
    {/if}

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

  .movers {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
    gap: 8px 18px;
  }

  h4 {
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  ol {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: baseline;
    gap: 6px;
    min-height: var(--kv-row-h);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  li .nm {
    min-width: 0;
  }

  li .tnum {
    margin-left: auto;
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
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
