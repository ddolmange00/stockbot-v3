<script lang="ts">
  /**
   * 컨센서스 탭(§5.4 · 2026-09-27 재구성) — 추천 분포 막대(미장 월별 추천 수 원값) · 목표가(평균·중앙·최고·최저, 있을 때) ·
   * 증권사 의견 목록(국장) · 실적 발표 일정 · 미국 리서치 구성(원천별 상태). 막대 폭은 그 달 추천 수 합 대비 배치일 뿐이다.
   * 값이 없는 구획은 탭 끝 한 줄로 모은다.
   */
  import type { Block, ConsensusBody } from '../../data/instrument';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import Section from '../auto/Section.svelte';
  import SourceNote from './SourceNote.svelte';
  import XbrlDimensionFacts from './XbrlDimensionFacts.svelte';
  import CompanyMacroReview from './CompanyMacroReview.svelte';
  import { field, kstShort, numberText } from './view';

  let { body, market, price = null }: { body: ConsensusBody; market: 'KR' | 'US'; /** 현재가(수집기 값, 없으면 마지막 일봉 종가 — 서버 10진 문자열). */ price?: string | null } = $props();

  /**
   * 목표가 범위 막대(2026-10-11 승인) — 최저–최고 위에 평균·중앙·현재가를 같은 눈금으로 찍는다. 값은 서버 값 그대로, 눈금 끝은
   * 최저·최고(현재가가 밖이면 현재가까지 넓힌다). 새 판정 없음.
   */
  const range = $derived.by(() => {
    if (!c) return null;
    const num = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : null);
    const lo = num(c.target_price_low);
    const hi = num(c.target_price_high);
    if (lo === null || hi === null || hi <= lo) return null;
    const now = price !== null && Number.isFinite(Number(price)) ? Number(price) : null;
    const min = Math.min(lo, now ?? lo);
    const max = Math.max(hi, now ?? hi);
    const at = (v: number) => ((v - min) / (max - min)) * 100;
    const avg = num(c.target_price_avg);
    const med = num(c.target_price_median);
    return { lo, hi, now, avg, med, x: { lo: at(lo), hi: at(hi), now: now === null ? null : at(now), avg: avg === null ? null : at(avg), med: med === null ? null : at(med) } };
  });

  type Row = Record<string, unknown>;
  const asObj = (v: unknown): Row | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Row) : null);
  const rowsOf = (v: unknown): Row[] => (Array.isArray(v) ? v.filter((r): r is Row => typeof r === 'object' && r !== null) : []);
  const isEmpty = (b: Block) => b.value === null || (Array.isArray(b.value) && b.value.length === 0) || (typeof b.value === 'object' && b.value !== null && Object.keys(b.value).length === 0);

  const c = $derived(asObj(body.consensus.value));
  const recs = $derived(rowsOf(c?.recommendations).slice(0, 6));
  const opinions = $derived(rowsOf(c?.opinions));
  const KEYS = ['strong_buy', 'buy', 'hold', 'sell', 'strong_sell'] as const;
  const total = (r: Row) => KEYS.reduce((s, k) => s + (typeof r[k] === 'number' ? (r[k] as number) : 0), 0);
  const hasTargets = $derived(c !== null && typeof c.target_price_avg === 'number');
  const earnings = $derived(asObj(body.upcoming_earnings.value));
  const research = $derived(rowsOf(asObj(body.us_research.value)?.components));
  const HOUR: Record<string, string> = { bmo: '장 시작 전', amc: '장 마감 뒤', dmh: '장중' };

  const absent = $derived(
    [
      { title: '컨센서스', block: body.consensus },
      { title: '실적 발표 일정', block: body.upcoming_earnings },
      { title: '미국 리서치', block: body.us_research },
    ].filter((x) => isEmpty(x.block)),
  );
</script>

<div class="stack">
  <CompanyMacroReview value={body.macro_review} />
  {#if c}
    <Section id="cons" title="의견 · 목표가" observe={body.consensus.authority}>
      {#if recs.length}
        <h3>추천 분포 <span class="dim">— 월별 애널리스트 수</span></h3>
        <ul class="recs">
          {#each recs as r, i (String(r.period ?? i))}
            {@const n = total(r)}
            <li>
              <span class="p tnum">{String(r.period ?? '—').slice(0, 7)}</span>
              <span class="stack-bar" role="img" aria-label="{String(r.period ?? '')} 추천 분포">
                {#each KEYS as k (k)}
                  {@const v = typeof r[k] === 'number' ? (r[k] as number) : 0}
                  {#if v > 0}<span class="seg {k}" style:width="{n ? (v / n) * 100 : 0}%" use:tip={`${say('recommendation', k)} ${v}`}>{i === 0 ? v : ''}</span>{/if}
                {/each}
              </span>
              <span class="n tnum dim">{n}명</span>
            </li>
          {/each}
        </ul>
        <p class="legend">{#each KEYS as k (k)}<span class="lg"><i class="seg {k}"></i>{say('recommendation', k)}</span>{/each}</p>
      {/if}
      {#if hasTargets && c}
        <h3>목표가 <span class="dim">— {c.target_price_sample === 1 ? '유효 목표가 1건' : typeof c.target_price_sample === 'number' ? `평균 채택 표본 ${c.target_price_sample}건` : '평균 채택 표본 수 미확인'}{typeof c.adopted_target_firm_count === 'number' ? ` · 채택 증권사 ${c.adopted_target_firm_count}곳` : ' · 채택 증권사 수 미확인'}{c.target_latest_date ? ` · 최근 ${c.target_latest_date}` : ''}</span></h3>
        {#if range}
          {@const r = range}
          <div class="range" role="img" aria-label="목표가 최저 {numberText(r.lo)} 최고 {numberText(r.hi)}{r.avg !== null ? ` 평균 ${numberText(r.avg)}` : ''}{r.now !== null ? ` 현재가 ${numberText(r.now)}` : ''}">
            <div class="trk">
              <span class="band" style:left="{r.x.lo}%" style:width="{r.x.hi - r.x.lo}%"></span>
              {#if r.x.med !== null}<span class="pin med" style:left="{r.x.med}%" use:tip={`중앙 ${numberText(r.med)}`}></span>{/if}
              {#if r.x.avg !== null}<span class="pin avg" style:left="{r.x.avg}%" use:tip={`평균 ${numberText(r.avg)}`}></span>{/if}
              {#if r.x.now !== null}<span class="now" style:left="{r.x.now}%" use:tip={`현재가 ${numberText(r.now)}`}></span>{/if}
            </div>
            <div class="lbl tnum">
              <span style:left="{r.x.lo}%">최저 {numberText(r.lo)}</span>
              {#if r.x.avg !== null}<span class="mid" style:left="{r.x.avg}%">평균 {numberText(r.avg)}</span>{/if}
              <span class="end" style:left="{r.x.hi}%">최고 {numberText(r.hi)}</span>
            </div>
            <!-- 현재가와 평균 목표가의 차이(%)는 싣지 않는다 — 화면이 만든 값이 되고(2026-10-11 데스크↔러너 대조 감사 C), 서버의 컨센서스는
                 분석 시점 가격을 따로 갖지 않아 머리의 실시간 가격과 기준이 갈린다. 막대의 현재가 핀이 그 자리를 보인다. -->
            {#if r.now !== null}<p class="dim">● 현재가 {numberText(r.now)}</p>{/if}
          </div>
        {/if}
        <dl class="read">
          <div><dt>평균</dt><dd class="tnum">{numberText(c.target_price_avg)}</dd></div>
          <div><dt>중앙</dt><dd class="tnum">{numberText(c.target_price_median)}</dd></div>
          <div><dt>최고 · 최저</dt><dd class="tnum">{numberText(c.target_price_high)} · {numberText(c.target_price_low)}</dd></div>
        </dl>
        <p class="dim">전체 의견 증권사 {c.firm_count ?? '미확인'}곳 · 목표가 이력 증권사 {c.history_target_firm_count ?? '미확인'}곳{c.target_oldest_date ? ` · 채택 시작 ${c.target_oldest_date}` : ''}{typeof c.recency_window_days === 'number' ? ` · 유효기간 ${c.recency_window_days}일` : ''}{c.targets_stale === null || c.targets_stale === undefined ? ' · 최신성 미판정' : ''}</p>
      {:else if c.targets_stale === true}
        <p class="dim">유효기간 내 채택 목표가 없음{c.target_latest_date ? ` · 마지막 이력 ${c.target_latest_date}` : ''}</p>
      {:else if market === 'US' && recs.length}
        <p class="dim">목표가 — 원천이 이 종목 목표가를 주지 않음</p>
      {/if}
      {#if opinions.length}
        <h3>증권사 의견 <span class="dim">— 최근 {Math.min(opinions.length, 12)}건</span></h3>
        <ul class="ops">
          {#each opinions.slice(0, 12) as o, i (i)}
            <li>
              <span class="d tnum">{field(o, 'date') ?? '—'}</span>
              <span class="who">{field(o, 'firm') ?? '—'}</span>
              <span>{say('recommendation', String(field(o, 'opinion') ?? ''), String(field(o, 'opinion') ?? '—'))}{#if field(o, 'change') && field(o, 'change') !== 'MAINTAINED'} <span class="dim">({say('recommendation', String(field(o, 'change')), String(field(o, 'change')))})</span>{/if}</span>
              <b class="tnum">{typeof field(o, 'target_price') === 'number' ? numberText(field(o, 'target_price')) : '—'}</b>
            </li>
          {/each}
        </ul>
      {/if}
      <p class="dim">
        <SourceNote lines={[body.consensus.as_of ? `기준 ${kstShort(body.consensus.as_of)}` : null, Array.isArray(c.sources) ? `원천 ${(c.sources as string[]).join(', ')}` : null, typeof c.window_start === 'string' ? `조회 ${c.window_start} ~ ${c.window_end ?? '—'}` : null]} />
      </p>
    </Section>
  {/if}

  {#if earnings}
    <Section id="earn" title="실적 발표 일정">
      <dl class="read">
        <div><dt>발표일</dt><dd class="tnum">{field(earnings, 'event_date') ?? '—'}{typeof field(earnings, 'hour') === 'string' ? ` · ${HOUR[field(earnings, 'hour') as string] ?? field(earnings, 'hour')}` : ''}</dd></div>
        {#if field(earnings, 'eps_estimate') !== null}<div><dt>EPS 예상</dt><dd class="tnum">{numberText(field(earnings, 'eps_estimate'))}</dd></div>{/if}
        {#if field(earnings, 'revenue_estimate') !== null}<div><dt>매출 예상</dt><dd class="tnum">{numberText(field(earnings, 'revenue_estimate'))}</dd></div>{/if}
      </dl>
    </Section>
  {/if}

  {#if research.length}
    <Section id="research" title="미국 리서치 구성" observe={body.us_research.authority}>
      <ul class="ops">
        {#each research as r, i (String(r.key ?? i))}
          <li>
            <span class="who">{r.label ?? r.key}</span>
            <span class="dim">{say('researchHealth', String(r.health ?? ''), String(r.health ?? '—'))}</span>
            {#if Array.isArray(r.records) && r.records.length}<span class="tnum">{r.records.length}건</span>{/if}
            {#if typeof r.blank_reason === 'string'}<span class="dim why">{r.blank_reason}</span>{/if}
          </li>
        {/each}
      </ul>
      {#each research.filter((row) => row.key === 'segment_facts') as component, i (i)}
        {#if Array.isArray(component.records)}<XbrlDimensionFacts value={component.records} />{/if}
      {/each}
    </Section>
  {/if}

  {#if absent.length}
    <p class="absent">
      {market === 'US' ? '이 시장에 없는 항목' : '값 없는 항목'}:
      {#each absent as a, i (a.title)}{i ? ' · ' : ' '}<span class="nm" use:tip={a.block.blank_reason}>{a.title}</span>{/each}
    </p>
  {/if}
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }

  h3 {
    margin-top: 12px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink2);
  }

  .recs {
    display: grid;
    gap: 6px;
    margin-top: 6px;
  }

  .recs li {
    display: grid;
    grid-template-columns: 64px minmax(0, 1fr) 44px;
    align-items: center;
    gap: 10px;
  }

  .p {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .stack-bar {
    display: flex;
    height: 16px;
    overflow: hidden;
    border-radius: 2px;
  }

  .seg {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    font-size: 12px;
    color: var(--bg);
    min-width: 0;
  }

  .seg.strong_buy {
    background: var(--up);
  }

  .seg.buy {
    background: rgb(255 84 104 / 0.55);
  }

  .seg.hold {
    background: var(--ink3);
  }

  .seg.sell {
    background: rgb(74 141 255 / 0.55);
  }

  .seg.strong_sell {
    background: var(--down);
  }

  .n {
    text-align: right;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 12px;
    margin-top: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .lg {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .lg i {
    display: inline-block;
    width: 9px;
    height: 9px;
  }

  .read {
    display: grid;
    max-width: 640px;
  }

  .read div {
    display: flex;
    justify-content: space-between;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  dd {
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .ops {
    display: grid;
  }

  .ops li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .d {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .why {
    flex-basis: 100%;
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .absent {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .nm {
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }

  /* 목표가 범위 막대 — 회색 띠 = 최저–최고, 세로 눈금 = 평균(진하게)·중앙(흐리게), 점 = 현재가. */
  .range {
    display: grid;
    gap: 4px;
    max-width: 640px;
    margin: 6px 0 10px;
  }

  .trk {
    position: relative;
    height: 18px;
  }

  .trk::before {
    content: '';
    position: absolute;
    left: 0;
    right: 0;
    top: 8px;
    height: 2px;
    background: var(--line);
  }

  .band {
    position: absolute;
    top: 6px;
    height: 6px;
    border-radius: var(--r-chip);
    background: var(--s3);
  }

  .pin {
    position: absolute;
    top: 2px;
    width: 2px;
    height: 14px;
    transform: translateX(-1px);
    background: var(--ink3);
  }

  .pin.avg {
    background: var(--ink);
  }

  .now {
    position: absolute;
    top: 4px;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    transform: translateX(-5px);
    background: var(--ink);
    box-shadow: 0 0 0 2px var(--bg);
  }

  .lbl {
    position: relative;
    height: 16px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .lbl span {
    position: absolute;
    white-space: nowrap;
  }

  .lbl .mid {
    transform: translateX(-50%);
    color: var(--ink2);
  }

  .lbl .end {
    transform: translateX(-100%);
  }
</style>
