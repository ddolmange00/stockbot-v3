<script lang="ts">
  /**
   * 주주·지배구조 절의 펀드 · ETF 보유(N-PORT, plan/UI.md §26.1) — "등록 펀드 · ETF 가 이 종목을 얼마나 들고 있고, 각자 직전 보고보다
   * 늘렸나 줄였나". 원천 = `ui.nport_stock_holders.v1`(8f nport_models) 그대로: 합 · 비율 · 상태 · 집중도는 서버 값, 화면은 자리만 옮긴다.
   * 13F 표(같은 절의 절 값) 바로 아래 — 첫 줄이 두 집계가 다르다는 한 문장(리드 10-15, 경고 상자 없음). 보고는 분기 셋째 달 기준이고 공개가
   * 늦다 — 서버의 지연 문장을 그대로 머리에. 국장은 원천(KIS ETF 구성종목)이 들어오기 전 공백.
   * 폰(≤ 760px, 2026-10-26): 요약 네 줄 = 한 행씩(`PhoneRow`), 펀드 표(일곱 칸) = 펀드마다 한 행(이름 | 직전 대비 변화, 회색 줄 = 상태 ·
   * 발행주식 대비 · 펀드 안 비중) → 누르면 시트에 그 행 칸 전부와 [종목 화면 열기].
   */
  import type { StockHoldersData, StockHoldersEnvelope } from '../../../data/nport';
  import { exactValue, isMissing, scaledValue } from '../../../data/nport';
  import type { FetchError } from '../../../data/protocol';
  import type { LineSeries } from '../../../components/lineChart';
  import LineChart from '../../../components/LineChart.svelte';
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import Sheet from '../../../shell/Sheet.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import FactList, { type Fact } from '../../../widgets/FactList.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import ErrorState from '../../../widgets/state/ErrorState.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import {
    hhiText,
    measuredWhy,
    missingWhy,
    NPORT_VS_13F,
    nsStamp,
    ratioPctText,
    SHARES_BASIS_WORD,
    sharesText,
    signedSharesText,
    statusTone,
    statusWord,
    tipOf,
    usdText,
  } from '../nportView';

  let {
    market,
    env,
    error,
    pending,
    since,
    onretry,
  }: {
    market: 'KR' | 'US';
    env: StockHoldersEnvelope | null;
    error: FetchError | null;
    pending: boolean;
    since: number | null;
    onretry: () => void;
  } = $props();

  /** 처음 보이는 펀드 수 — 나머지는 [모두 보기]. */
  const FIRST = 15;
  let all = $state(false);

  const d = $derived<StockHoldersData | null>(env?.data ?? null);
  const shown = $derived(d ? (all ? d.funds : d.funds.slice(0, FIRST)) : []);
  const so = $derived(d ? d.shares_outstanding : null);
  const soWhy = $derived(so && isMissing(so) ? missingWhy(so) : null);
  const series = $derived<LineSeries[]>(
    d && d.by_report_month.length > 1
      ? [{ id: 'shares', label: '보유 주식 수 합', points: d.by_report_month.map((m) => ({ x: m.report_month, y: exactValue(m.shares) })), tone: 'ink' }]
      : [],
  );

  const phone = $derived(viewport.narrow);
  type Fund = StockHoldersData['funds'][number];
  let picked = $state.raw<Fund | null>(null);
  let sheetOpen = $state(false);
  function fundFacts(f: Fund): Fact[] {
    const pos = f.current ?? f.previous;
    const pctWhy = measuredWhy(f.pct_of_outstanding);
    const wWhy = measuredWhy(f.weight_in_fund);
    return [
      { label: '직전 대비', value: statusWord(f.status), hint: f.previous_blank_reason },
      { label: '보유 주식', value: f.current ? sharesText(f.current.shares) : null, why: f.current_blank_reason ?? '현재 보고 없음' },
      { label: '변화', value: f.shares_change ? signedSharesText(f.shares_change) : null, why: f.shares_change_blank_reason ?? '직전 보고 없음', tone: (exactValue(f.shares_change) ?? 0) > 0 ? 'up' : (exactValue(f.shares_change) ?? 0) < 0 ? 'down' : null },
      { label: '발행주식 대비', value: ratioPctText(f.pct_of_outstanding), hint: pctWhy?.tip ?? null },
      { label: '펀드 안 비중', value: ratioPctText(f.weight_in_fund), hint: wWhy ? `${wWhy.text} · ${wWhy.tip}` : null },
      {
        label: '보고일',
        value: pos?.report_date ?? null,
        why: '보고 없음',
        hint: pos ? `제출 ${pos.filing_date ?? pos.filing_date_blank_reason ?? '날짜 없음'} · 공개 ${nsStamp(pos.available_at_ns)} · 접수번호 ${pos.accession}${f.previous && f.current ? ` · 직전 보고 ${f.previous.report_date}` : ''}` : null,
      },
    ];
  }
</script>

{#if market !== 'KR'}
<section class="np" aria-label="펀드 · ETF 보유(N-PORT)">
  <h3 class="sub">펀드 · ETF 보유 <span class="dim">— N-PORT 분기 공개분</span></h3>
  <p class="dim">{NPORT_VS_13F}.</p>
  {#if error && !env}
    <ErrorState {error} {pending} {onretry} />
  {:else if !d}
    <SkLines lines={4} label="펀드 · ETF 보유" {since} />
  {:else}
    <p class="lag dim">{d.lag}</p>
    {#each d.coverage_gaps as g (g.data_set)}
      <p class="dim gap">{g.data_set} 분기 데이터셋의 펀드별 기여분 적재 전 — {g.affects_report_dates_through} 이전 보고일 합에서 그 데이터셋 펀드가 빠져 있을 수 있음</p>
    {/each}
    {#if d.summary.holders === 0 && d.funds.length === 0}
      <p class="dim">이 시점까지 공개된 N-PORT 보고에 이 종목을 든 펀드 없음.</p>
    {:else}
      {@const s = d.summary}
      {#if phone}
        {@const pw = s.pct_of_outstanding.value === null ? (measuredWhy(s.pct_of_outstanding) ?? soWhy) : null}
        <div class="plist">
          <PhoneRow
            title="보유 펀드 · ETF"
            line={[sharesText(s.shares), `평가액 ${usdText(s.value_usd)}`, s.report_dates ? `${s.report_dates.from} ~ ${s.report_dates.to} 보고` : s.report_dates_blank_reason].filter(Boolean).join(' · ')}
            value={`${s.holders.toLocaleString('ko-KR')}곳`}
          />
          <PhoneRow title="발행주식 대비" line={pw ? pw.text : null} value={s.pct_of_outstanding.value !== null ? ratioPctText(s.pct_of_outstanding) : '—'} />
          <PhoneRow title="집중도" line={`HHI ${hhiText(s.hhi)}${measuredWhy(s.top10_share) ? ` · ${measuredWhy(s.top10_share)?.text}` : ''}`} value={ratioPctText(s.top10_share, 1)} note="상위 10곳 몫" />
          <PhoneRow
            title="직전 보고 대비"
            line={`새로 ${s.changes.new} · 늘림 ${s.changes.added} · 줄임 ${s.changes.cut} · 그대로 ${s.changes.unchanged} · 빠짐 ${s.changes.exited} · 처음 보임 ${s.changes.first_seen}`}
            value={signedSharesText(s.net_shares_change)}
            note="순 변화"
          />
        </div>
      {:else}
      <dl class="sum">
        <div class="row">
          <dt>보유 펀드 · ETF{#if s.report_dates}<span class="d"> {s.report_dates.from} ~ {s.report_dates.to} 보고</span>{:else if s.report_dates_blank_reason}<span class="d"> — {s.report_dates_blank_reason}</span>{/if}</dt>
          <dd>
            <span><b>{s.holders.toLocaleString('ko-KR')}곳</b></span>
            <span use:tip={`숫자였던 보유 행 ${s.shares.n.toLocaleString('ko-KR')}개의 합`}>{sharesText(s.shares)}</span>
            <span class="dim" use:tip={`숫자였던 보유 행 ${s.value_usd.n.toLocaleString('ko-KR')}개의 합`}>평가액 {usdText(s.value_usd)}</span>
          </dd>
        </div>
        <div class="row">
          <dt>발행주식 대비</dt>
          <dd>
            {#if s.pct_of_outstanding.value !== null}
              {@const basis = so && !isMissing(so) ? `${SHARES_BASIS_WORD[so.basis] ?? '기준 사전에 없음'} ${scaledValue(so.value).toLocaleString('en-US')}주 · ${so.as_of_kind === 'SHARES_AS_OF' ? '그 수의 기준일' : '관측일'} ${so.as_of} · 공개 ${nsStamp(so.available_at_ns)}` : null}
              <span use:tip={basis}><b>{ratioPctText(s.pct_of_outstanding)}</b></span>
            {:else}
              {@const w = measuredWhy(s.pct_of_outstanding) ?? soWhy}
              <span class="dim" use:tip={w?.tip ?? null}>— {w?.text ?? ''}</span>
            {/if}
          </dd>
        </div>
        <div class="row">
          <dt>집중도</dt>
          <dd>
            <span use:tip={'상위 10곳 주식 수 합 ÷ 보유 펀드 전체 주식 수 합(서버 값)'}>상위 10곳 몫 <b>{ratioPctText(s.top10_share, 1)}</b></span>
            <span use:tip={'10,000 × Σ(펀드 주식 수 ÷ 전체)² — 0~10,000, 클수록 소수 펀드에 몰림(서버 값)'}>HHI <b>{hhiText(s.hhi)}</b></span>
            {#if measuredWhy(s.top10_share)}{@const w = measuredWhy(s.top10_share)}<span class="dim" use:tip={w?.tip ?? null}>{w?.text}</span>{/if}
          </dd>
        </div>
        <div class="row">
          <dt>직전 보고 대비</dt>
          <dd>
            <span class="up">새로 {s.changes.new}</span>
            <span class="up">늘림 {s.changes.added}</span>
            <span class="down">줄임 {s.changes.cut}</span>
            <span>그대로 {s.changes.unchanged}</span>
            <span class="down">빠짐 {s.changes.exited}</span>
            <span class="dim" use:tip={'레이크에 그 펀드의 직전 보고가 없음 — 새로 산 것과 다르다'}>처음 보임 {s.changes.first_seen}</span>
            <span use:tip={`직전 보고가 있는 펀드 ${s.net_shares_change.n.toLocaleString('ko-KR')}개의 (현재 − 직전) 합`}>순 {signedSharesText(s.net_shares_change)}</span>
          </dd>
        </div>
      </dl>
      {/if}

      {#if series.length}
        <figure>
          <figcaption>보고월마다 보유 주식 수 합 <span class="dim">— 그때 공개된 보고</span></figcaption>
          <LineChart {series} height={120} yFormat={(v) => `${Math.round(v).toLocaleString('en-US')}주`} yTickFormat={(v) => `${(v / 1e6).toLocaleString('en-US', { maximumFractionDigits: 0 })}M`} label="보고월 보유 주식 수 합" />
        </figure>
      {/if}

      {#if phone}
        <div class="plist">
          {#each shown as f (f.holder_key)}
            <PhoneRow
              title={f.holder_name ?? f.ticker ?? '이름 없는 시리즈'}
              aside={f.ticker}
              line={`${statusWord(f.status)} · 발행주식 대비 ${ratioPctText(f.pct_of_outstanding)} · 펀드 안 ${ratioPctText(f.weight_in_fund)}`}
              value={f.shares_change ? signedSharesText(f.shares_change) : '—'}
              valueTone={(exactValue(f.shares_change) ?? 0) > 0 ? 'up' : (exactValue(f.shares_change) ?? 0) < 0 ? 'down' : null}
              note={f.current ? `보유 ${sharesText(f.current.shares)}` : null}
              label="{f.holder_name ?? f.ticker ?? '펀드'} 자세히"
              onopen={() => {
                picked = f;
                sheetOpen = true;
              }}
            />
          {/each}
        </div>
      {:else}
      <div class="tbl-wrap">
        <table class="tbl">
          <thead>
            <tr><th>펀드 · ETF</th><th>직전 대비</th><th class="num">보유 주식</th><th class="num">변화</th><th class="num">발행주식 대비</th><th class="num">펀드 안 비중</th><th>보고일</th></tr>
          </thead>
          <tbody>
            {#each shown as f (f.holder_key)}
              {@const tone = statusTone(f.status)}
              {@const pos = f.current ?? f.previous}
              {@const pctWhy = measuredWhy(f.pct_of_outstanding)}
              {@const wWhy = measuredWhy(f.weight_in_fund)}
              <tr>
                <td class="who">
                  {#if f.ticker}
                    <a href={router.href(analysisPath(market, f.ticker))}>{f.holder_name ?? f.ticker}</a> <span class="mono dim">{f.ticker}</span>
                  {:else}
                    <span use:tip={tipOf(f.holder_key, f.ticker_blank_reason, f.holder_name_blank_reason)}>{f.holder_name ?? '이름 없는 시리즈'}</span>
                  {/if}
                </td>
                <!-- 새로(직전 보고에 없던 보유)와 처음 보임(직전 보고 없음)은 서버가 다른 문장으로 준다. -->
                <td class:up={tone === 'up'} class:down={tone === 'down'} use:tip={f.previous_blank_reason}>{statusWord(f.status)}</td>
                <td class="num tnum" use:tip={f.current_blank_reason}>{f.current ? sharesText(f.current.shares) : '—'}</td>
                <td class="num tnum" class:up={(exactValue(f.shares_change) ?? 0) > 0} class:down={(exactValue(f.shares_change) ?? 0) < 0} use:tip={f.shares_change_blank_reason}>{f.shares_change ? signedSharesText(f.shares_change) : '—'}</td>
                <td class="num tnum" use:tip={pctWhy?.tip ?? null}>{ratioPctText(f.pct_of_outstanding)}</td>
                <td class="num tnum" use:tip={wWhy ? `${wWhy.text} · ${wWhy.tip}` : null}>{ratioPctText(f.weight_in_fund)}</td>
                <td class="tnum dim" use:tip={pos ? `제출 ${pos.filing_date ?? pos.filing_date_blank_reason ?? '날짜 없음'} · 공개 ${nsStamp(pos.available_at_ns)} · 접수번호 ${pos.accession}${f.previous && f.current ? ` · 직전 보고 ${f.previous.report_date}` : ''}` : null}>{pos?.report_date ?? '—'}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {/if}
      {#if d.funds.length > FIRST}
        <button type="button" class="more" onclick={() => (all = !all)}>{all ? '접기' : `모두 보기 ${d.funds.length.toLocaleString('ko-KR')}곳`}</button>
      {/if}
      {#if d.funds_total > d.funds.length}
        <p class="dim">서버가 보유 주식 수 순으로 앞 {d.funds.length.toLocaleString('ko-KR')}곳만 보냄 — 전체 {d.funds_total.toLocaleString('ko-KR')}곳(요약은 전체를 셈)</p>
      {/if}
    {/if}
  {/if}
</section>
{/if}

{#if picked}
  {@const f = picked}
  <Sheet open={sheetOpen} onclose={() => (sheetOpen = false)} label="{f.holder_name ?? f.ticker ?? '펀드'} 보유">
    {#snippet head()}<h3 class="shh">{f.holder_name ?? f.ticker ?? '이름 없는 시리즈'}{#if f.ticker}<span class="dim"> {f.ticker}</span>{/if}</h3>{/snippet}
    <div class="sb">
      <FactList facts={fundFacts(f)} label="펀드 보유 칸" />
      {#if f.ticker}
        {@const tk = f.ticker}
        <button
          type="button"
          class="go press"
          onclick={() => {
            sheetOpen = false;
            router.navigate(analysisPath(market, tk));
          }}>종목 화면 열기</button
        >
      {/if}
    </div>
  </Sheet>
{/if}

<style>
  .np {
    display: grid;
    gap: 8px;
    min-width: 0;
  }

  .sub {
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
    margin: 8px 0 0;
  }

  p {
    margin: 0;
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sum {
    display: grid;
    min-width: 0;
    margin: 0;
  }

  .row {
    display: grid;
    grid-template-columns: 148px minmax(0, 1fr);
    column-gap: 12px;
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
    align-items: baseline;
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .d {
    font-size: var(--fs-12);
  }

  dd {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 14px;
    margin: 0;
    min-width: 0;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  b {
    font-weight: 600;
    color: var(--ink);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  figure {
    display: grid;
    gap: 6px;
    margin: 0;
    min-width: 0;
  }

  figcaption {
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink2);
  }

  .tbl-wrap {
    overflow-x: auto;
    min-width: 0;
  }

  .tbl {
    border-collapse: collapse;
    font-size: var(--fs-13);
    width: 100%;
  }

  .tbl th,
  .tbl td {
    padding: 4px 12px 4px 0;
    border-bottom: 1px solid var(--line);
    text-align: left;
    vertical-align: baseline;
  }

  .tbl th {
    font-weight: 400;
    font-size: var(--fs-12);
    color: var(--ink3);
    white-space: nowrap;
  }

  .num {
    text-align: right;
  }

  .tnum {
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .who {
    min-width: 12ch;
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--f-mono);
  }

  .more {
    justify-self: start;
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 2px 10px;
    cursor: pointer;
  }

  @media (max-width: 640px) {
    .row {
      grid-template-columns: minmax(0, 1fr);
      row-gap: 2px;
    }
  }

  .plist {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    border-top: 1px solid var(--line);
  }

  .shh {
    margin: 0;
    padding: 0 4px 4px;
    font-size: 17px;
    font-weight: 700;
    color: var(--ink);
  }

  .sb {
    display: grid;
    padding: 0 16px 24px;
  }

  .go {
    min-height: 48px;
    margin-top: 16px;
    border: 0;
    border-radius: var(--r-ctl);
    background: var(--s2);
    font: inherit;
    font-size: 15px;
    font-weight: 600;
    color: var(--ink);
    cursor: pointer;
  }

  @media (max-width: 760px) {
    .sub {
      font-size: 16px;
    }

    .dim,
    figcaption {
      font-size: 13px;
    }

    .more {
      min-height: 44px;
      font-size: 14px;
    }
  }
</style>
