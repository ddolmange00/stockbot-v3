<script lang="ts">
  /**
   * 계좌 성장 곡선(AC3) — 2026-09-27 대표님 "선만 있고 정보가 없다 — 국장·미장 똑같은 차트가 나올 리가 없다".
   * 국장 = 원화 계좌 NAV(원) · 미장 = USD 계좌 NAV(달러) — 각자 그 통화로, 환산 없음(서버 `curve.markets`).
   * 합산 = 원화 환산 NAV(표시용 — 환율이 쓸 수 있는 날만 값, 없는 날은 선이 끊긴다).
   * 위 한 줄 = 시작 · 현재 · 최고 · 최저 · 기간 변화(서버 `stats` — 값 있는 날만). 곡선에 올리면 그 날 값 · 전일 대비(서버 `change`).
   * 입금·출금·환전을 뺀 곡선은 생산자가 없어 기간 변화는 수익률이 아니다 — 작은 표지의 툴팁으로만 적는다.
   * 합산의 v1 날(서버 `schema_version` = capital_snapshot.v1, 2026-09-28 전 — 미장 보유 미포함)은 흐린 별도 선으로 그리고
   * 꼬리에 날 수 · 기간을, 그 날이 걸린 요약 값에 표지를 단다(리드 97 2026-10-11 — 행은 그대로, 화면이 표시).
   */
  import LineChart from '../../components/LineChart.svelte';
  import type { LineSeries } from '../../components/lineChart';
  import type { Curve, CurveStats } from '../../data/stage6';
  import { say } from '../../glossary';
  import { tradeDay } from '../../format';
  import Sheet from '../../shell/Sheet.svelte';
  import FactList from '../../widgets/FactList.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import Term from '../../widgets/Term.svelte';
  import { phone } from '../auto/phone.svelte';
  import { fact } from '../auto/phoneFact';
  import {
    CAPITAL_V1,
    VIEW_WORD,
    amountText,
    basisSummary,
    capitalV1Summary,
    chartPoints,
    convertedDays,
    isCapitalV1,
    splitCapitalV1,
    decimalDirection,
    fracPct,
    gapSummary,
    marketDays,
    signedAmount,
    type AccountView,
    type CurveDay,
  } from './view';

  let { curve, view, gapReason }: { curve: Curve; view: AccountView; gapReason: string | null } = $props();

  const basisWord = (code: string) => say('curveBasis', code, code);
  /** 폰 요약 시트. */
  let statsOpen = $state(false);

  /** 보기에 맞는 곡선 — 시장 = 그 시장 통화, 합산 = 원화 환산. 옛 서버(시장별 없음)면 null. */
  const picked = $derived.by((): { days: CurveDay[]; stats: CurveStats | null; currency: string; blank: string | null } | null => {
    if (view === 'ALL') return { days: convertedDays(curve.points), stats: curve.stats, currency: 'KRW', blank: curve.blank_reason };
    const m = curve.markets?.[view] ?? null;
    if (m === null) return null;
    return { days: marketDays(m.points), stats: m.stats, currency: m.currency, blank: m.blank_reason };
  });

  const unit = (currency: string) => (currency === 'KRW' ? '원' : currency);
  const fmt = (currency: string) => (v: number) => amountText(String(currency === 'KRW' ? Math.round(v) : Number(v.toFixed(2))), currency);
  const tickFmt = (currency: string) => (v: number) =>
    currency === 'KRW'
      ? Math.abs(v) >= 100_000_000
        ? `${(v / 100_000_000).toLocaleString('ko-KR', { maximumFractionDigits: 2 })}억`
        : v.toLocaleString('ko-KR', { maximumFractionDigits: 0 })
      : v.toLocaleString('en-US', { maximumFractionDigits: 2 });
  const deltaFmt = (currency: string) => (v: number) => signedAmount(String(currency === 'KRW' ? Math.round(v) : Number(v.toFixed(2))), currency).replace(/^-/, '−');

  /** 선 — 합산에 v1 날이 있으면 그 날들은 흐린 별도 선(판본이 다른 값을 한 선으로 잇지 않는다). */
  function seriesFor(v: AccountView, days: CurveDay[], currency: string): LineSeries[] {
    const points = chartPoints(days, basisWord);
    const base = { format: fmt(currency), deltaFormat: deltaFmt(currency) };
    const split = v === 'ALL' ? splitCapitalV1(days, points) : null;
    if (!split) return [{ id: v, label: `${VIEW_WORD[v]} NAV`, points, tone: 'ink', ...base }];
    return [
      { id: `${v}-v1`, label: `${VIEW_WORD[v]} NAV · ${say('capitalSchema', CAPITAL_V1)}`, points: split.v1, tone: 'muted', ...base },
      { id: v, label: `${VIEW_WORD[v]} NAV`, points: split.rest, tone: 'ink', ...base },
    ];
  }

  const V1_REASON = 'capital_snapshot.v1 — 토스 원화 개요의 보유평가(국장 보유만)로 계산해 미장 보유가 빠져 있다';

  const flowNote = $derived(
    `입금·출금·환전을 빼지 않은 변화 — 수익률이 아님${curve.flow_adjusted_blank_reason ? ` · ${curve.flow_adjusted_blank_reason}` : ''}`,
  );
</script>

{#if picked === null}
  <p class="none">
    <Mark tone="muted" text="시장별 곡선 없음" label="시장별 성장 곡선" reason={gapReason ?? '이 서버 판본은 시장별 곡선(curve.markets)을 보내지 않음'} />
  </p>
{:else}
  {@const p = picked}
  {@const s = p.stats}
  {@const gaps = gapSummary(p.days)}
  {@const bases = basisSummary(p.days, basisWord)}
  {@const v1 = view === 'ALL' ? capitalV1Summary(p.days) : null}
  {@const v1Days = new Set(p.days.filter((d) => isCapitalV1(d.schema)).map((d) => d.date))}
  <div class="curve">
    {#if s && phone.current}
      {@const dir = decimalDirection(s.change)}
      <!-- 폰(정민님 10-26 폰 문법): 요약 다섯 칸 = 한 행(기간 변화 | 현재 값), 누르면 시작 · 현재 · 최고 · 최저 · 기간 변화 시트. -->
      <PhoneRow
        title="기간 변화"
        line="현재 {amountText(s.last.value, p.currency)} · {tradeDay(s.last.date)}"
        value={signedAmount(s.change, p.currency)}
        valueTone={dir === 'up' || dir === 'down' ? dir : null}
        note={s.change_pct !== null ? fracPct(s.change_pct) : null}
        label="성장 곡선 요약 자세히"
        onopen={() => (statsOpen = true)}
      />
      <Sheet open={statsOpen} onclose={() => (statsOpen = false)} label="성장 곡선 요약">
        {#snippet head()}<div class="sh-head"><span class="sh-t">성장 곡선 요약</span><span class="sh-a">{VIEW_WORD[view]}</span></div>{/snippet}
        <div class="psheet">
          <FactList
            label="성장 곡선 요약"
            facts={[
              fact(`시작 ${tradeDay(s.start.date)}`, amountText(s.start.value, p.currency), null, v1Days.has(s.start.date) ? V1_REASON : null),
              fact(`현재 ${tradeDay(s.last.date)}`, amountText(s.last.value, p.currency), null, v1Days.has(s.last.date) ? V1_REASON : null),
              fact(`최고 ${tradeDay(s.high.date)}`, amountText(s.high.value, p.currency), null, v1Days.has(s.high.date) ? V1_REASON : null),
              fact(`최저 ${tradeDay(s.low.date)}`, amountText(s.low.value, p.currency), null, v1Days.has(s.low.date) ? V1_REASON : null),
              fact('기간 변화', `${signedAmount(s.change, p.currency)}${s.change_pct !== null ? ` · ${fracPct(s.change_pct)}` : ''}`, null, s.change_pct_blank_reason, dir === 'up' || dir === 'down' ? dir : null),
            ]}
          />
          <p class="ps-note">입금·출금·환전을 빼지 않은 변화 — 수익률이 아님{v1Days.has(s.start.date) !== v1Days.has(s.last.date) ? ' · 시작과 현재의 판본이 달라 미장 보유분 차이가 섞임' : ''}</p>
        </div>
      </Sheet>
    {:else if s}
      <dl class="stats">
        <div><dt>시작 <span class="d">{tradeDay(s.start.date)}</span>{#if v1Days.has(s.start.date)} <Mark tone="muted" label="시작 값 · {say('capitalSchema', CAPITAL_V1)}" reason={V1_REASON} />{/if}</dt><dd class="tnum">{amountText(s.start.value, p.currency)}</dd></div>
        <div><dt>현재 <span class="d">{tradeDay(s.last.date)}</span>{#if v1Days.has(s.last.date)} <Mark tone="muted" label="현재 값 · {say('capitalSchema', CAPITAL_V1)}" reason={V1_REASON} />{/if}</dt><dd class="tnum strong">{amountText(s.last.value, p.currency)}</dd></div>
        <div><dt>최고 <span class="d">{tradeDay(s.high.date)}</span>{#if v1Days.has(s.high.date)} <Mark tone="muted" label="최고 값 · {say('capitalSchema', CAPITAL_V1)}" reason={V1_REASON} />{/if}</dt><dd class="tnum">{amountText(s.high.value, p.currency)}</dd></div>
        <div><dt>최저 <span class="d">{tradeDay(s.low.date)}</span>{#if v1Days.has(s.low.date)} <Mark tone="muted" label="최저 값 · {say('capitalSchema', CAPITAL_V1)}" reason={V1_REASON} />{/if}</dt><dd class="tnum">{amountText(s.low.value, p.currency)}</dd></div>
        <div>
          <dt>기간 변화 <Mark tone="muted" label="기간 변화" reason={v1Days.has(s.start.date) !== v1Days.has(s.last.date) ? `${flowNote} · 시작과 현재의 판본이 달라 미장 보유분 차이가 섞임(${say('capitalSchema', CAPITAL_V1)} → 지금 판본)` : flowNote} /></dt>
          <dd class="tnum dir-{decimalDirection(s.change)}">
            {signedAmount(s.change, p.currency)}{#if s.change_pct !== null}{' · '}{fracPct(s.change_pct)}{:else if s.change_pct_blank_reason} <Mark tone="muted" label="변화율" reason={s.change_pct_blank_reason} />{/if}
          </dd>
        </div>
      </dl>
    {/if}
    <LineChart
      series={seriesFor(view, p.days, p.currency)}
      height={200}
      yFormat={fmt(p.currency)}
      yTickFormat={tickFmt(p.currency)}
      xFormat={tradeDay}
      baseline={s ? Number(s.start.value) : null}
      label={view === 'ALL' ? '원화 환산 계좌 NAV 일별(표시용)' : `${VIEW_WORD[view]} 계좌 NAV 일별(${unit(p.currency)})`}
      empty={p.blank ?? '값 있는 날 없음'}
    />
    <p class="foot">
      <span>{p.days.length}일 · {view === 'ALL' ? '원화 환산' : `${unit(p.currency)} — 환산 없음`}</span>
      {#if bases.length}<Mark tone="muted" text="출처" label="곡선 값의 출처" reason={bases.join(' · ')} />{/if}
      {#if gaps.count}<Mark tone="warn" text="값 없는 날 {gaps.count}" label="값 없는 날" reason={gaps.reasons.join(' · ')} />{/if}
      {#if v1}<Mark tone="muted" text="{say('capitalSchema', CAPITAL_V1)} {v1.count}일" label="자본 표본 판본" reason="{tradeDay(v1.first)}–{tradeDay(v1.last)} 표본은 {V1_REASON} — 흐린 선으로 따로 그린다{v1.restated ? ` · v1 에서 다시 계산된 날 ${v1.restated}일` : ''}" />{/if}
      {#if view === 'ALL'}<Mark tone="muted" text="표시용" label="원화 환산" reason="두 계좌는 따로 굴러간다 — 환율이 있는 날만 원화로 더한 표시용 값이고 판단에 쓰지 않는다" />{/if}
    </p>
    {#if curve.flows.length}
      <ul class="flows">
        {#each curve.flows as f, i (f.flow_id ?? i)}
          <li><Term domain="flowKind" code={f.kind} /> <span class="tnum">{amountText(f.amount_krw, 'KRW')}</span> <span class="d">{f.from_date ? tradeDay(f.from_date) : '—'} → {f.to_date ? tradeDay(f.to_date) : '—'}</span></li>
        {/each}
      </ul>
    {/if}
  </div>
{/if}

<style>
  .curve {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 10px;
    min-width: 0;
  }

  .stats {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 28px;
    margin: 0;
  }

  .stats div {
    display: grid;
    gap: 2px;
  }

  .stats dt {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .stats dd {
    margin: 0;
    font-size: var(--fs-15);
    color: var(--ink2);
  }

  .stats dd.strong {
    color: var(--ink);
    font-weight: 600;
  }

  .d {
    font-variant-numeric: tabular-nums;
    color: var(--ink3);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .foot {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .flows {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .none {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  /* 폰 — 요약 시트(PhoneRow 한 행 → 시트), 보조 글자 13px 하한. */
  @media (max-width: 760px) {
    .foot {
      font-size: var(--fs-13);
    }

    .sh-head {
      display: flex;
      align-items: baseline;
      gap: 8px;
      width: 100%;
    }

    .sh-t {
      font-size: 19px;
      font-weight: 600;
    }

    .sh-a {
      font-size: 13px;
      color: var(--ink3);
    }

    .psheet {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 4px;
      padding: 0 16px 20px;
    }

    /* 공용 FactList 의 이름 칸이 긴 사유 문장에 눌려 글자 하나씩 세로로 접히지 않게 — 이름 칸은 제 폭, 줄바꿈은 값 칸에서. */
    .psheet :global(.fact > dt) {
      flex: none;
    }

    .ps-note {
      margin: 8px 0 0;
      font-size: 13px;
      color: var(--ink3);
    }
  }
</style>
