<script lang="ts">
  /**
   * 밸류에이션 값(밸류에이션 절 · 2026-10-14 개편) — 분석 정본 `valuation`. 기준 하나(G4 — Rust `valuation::basis`, 8f 63dba594c): 기준가 =
   * 마지막 완료 일봉 종가, PER = 그 가격 ÷ 지배주주 TTM EPS(없으면 최근 회계연도 EPS), PBR = 그 가격 ÷ BPS(지배주주 자본, 없으면 최근
   * 재무상태표 자본 ÷ 주식 수 — 국장 상장주식 수 − 자기주식, 미장 SEC 유통주식 수).
   * - 배수 넷(PER · PBR · EPS · BPS)은 비어도 줄을 두고 기준이 낸 원인(`<칸>_blank_reason` — 1단 영수증 문장 · 심층 basis_gaps)을 그대로 적는다
   *   (적자의 PER 은 '해당 없음' 문장). 화면이 원인을 만들지 않는다.
   * - 1단 분석이 밝힌 산출 기준(`per_basis` · `pbr_basis`)은 출처 툴팁에(정민님 10-19 — 보이는 줄 아님). KIS 통상 PBR 은 참고 행(국장)이고 괴리 · 차이 표지는 생산자 값.
   * - 순부채(음수면 "순현금") · 이자보상은 값이 있을 때만(심층 분석이 채움). 지표별 입력·기간은 펼침.
   */
  import type { FinancialsBody } from '../../../data/instrument';
  import { cellReason } from '../../../data/reason';
  import { tip } from '../../../shell/tooltip.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import SourceNote from '../SourceNote.svelte';
  import { plainWords } from '../plainWords';
  import { viewport } from '../../../shell/viewport.svelte';
  import ValuationInputs from '../ValuationInputs.svelte';
  import { kstShort, krwText, numberText, signedPct, usdText } from '../view';

  let { body, market }: { body: FinancialsBody; market: 'KR' | 'US' } = $props();

  type Row = Record<string, unknown>;
  const val = $derived(body.valuation.value && typeof body.valuation.value === 'object' ? (body.valuation.value as Row) : null);
  const money = (v: number) => (market === 'KR' ? krwText(v) : usdText(v));
  const num = (row: Row, key: string): number | null => {
    const v = row[key];
    return typeof v === 'number' && Number.isFinite(v) ? v : null;
  };
  /** 늘 보이는 줄(배수 넷) · 값이 있을 때만 보이는 줄(기준가 · 레버리지). */
  const VAL_ROWS: { key: string; always: boolean; label: (v: number | null) => string; fmt: (v: number) => string }[] = [
    { key: 'price', always: false, label: () => '기준가(완료 종가)', fmt: numberText },
    { key: 'per', always: true, label: () => 'PER', fmt: (v) => `${v.toFixed(1)}배` },
    { key: 'pbr', always: true, label: () => 'PBR', fmt: (v) => `${v.toFixed(2)}배` },
    { key: 'eps', always: true, label: () => 'EPS', fmt: numberText },
    { key: 'bps', always: true, label: () => 'BPS', fmt: numberText },
    // 순부채 < 0 = 현금이 차입보다 많음(정의의 다른 이름일 뿐, 판정 아님).
    { key: 'net_debt', always: false, label: (v) => (v !== null && v < 0 ? '순현금(순부채 음수)' : '순부채'), fmt: (v) => money(v) },
    { key: 'interest_coverage', always: false, label: () => '이자보상 · 현금지급 기준', fmt: (v) => `${v.toFixed(1)}배` },
  ];
  const rows = $derived(val ? VAL_ROWS.filter((r) => r.always || num(val, r.key) !== null) : []);
  /** PBR 출처 표기(생산자 `pbr_source`) → 화면 말. 'kis' · 'sec' 는 G4 전 저장본의 표기. */
  const PBR_SOURCE: Readonly<Record<string, string>> = {
    self: '재무 기준 산출',
    finnhub: 'Finnhub 연간 비율(SEC 재무 없는 종목)',
    kis: 'KIS 통상 PBR(기준 하나 이전 저장본)',
    sec: 'SEC 재무 산출(기준 하나 이전 저장본)',
  };
  const sourceLine = (v: unknown): string | null =>
    typeof v === 'string' ? `PBR 출처 ${PBR_SOURCE[v] ?? '등록 안 된 표기'}` : null;
  const reference = $derived(val ? num(val, 'kis_reference_pbr') : null);
  const deviation = $derived(val ? num(val, 'pbr_reference_deviation_pct') : null);
</script>

{#if val}
  <dl class="read">
    {#each rows as r (r.key)}
      {@const v = num(val, r.key)}
      <div>
        <dt>{r.label(v)}</dt>
        {#if v !== null}<dd class="tnum">{r.fmt(v)}</dd>{:else}{@const why = plainWords(cellReason(val, r.key) ?? '원인 칸 없음', viewport.narrow)}<dd class="why" use:tip={why.raw}>{why.text}</dd>{/if}
      </div>
    {/each}
    {#if reference !== null}
      <div>
        <dt>KIS 참고 PBR</dt>
        <dd class="tnum">
          {reference.toFixed(2)}배{#if deviation !== null}<span class="sub"> · 괴리 {signedPct(deviation)}</span>{/if}{#if val.pbr_reference_mismatch === true}<span class="sub" use:tip={'생산자 판정 — 기준 PBR 과 KIS 참고 PBR 의 차이가 허용 범위 밖'}> · 차이 큼</span>{/if}
        </dd>
      </div>
    {/if}
  </dl>
  <!-- 산출식(PER = … · PBR = …)은 줄로 두지 않고 출처 툴팁에(정민님 10-19). -->
  <p class="legend">
    <SourceNote
      lines={[
        typeof val.as_of === 'string' ? `기준 ${kstShort(val.as_of)}` : null,
        typeof val.per_basis === 'string' ? `PER = ${val.per_basis}` : null,
        typeof val.pbr_basis === 'string' ? `PBR = ${val.pbr_basis}` : null,
        sourceLine(val.pbr_source),
      ]}
    />
  </p>
{:else}
  {@const why = plainWords(body.valuation.blank_reason, viewport.narrow)}
  {#if why.raw}<div use:tip={why.raw}><Blank reason={why.text || null} compact /></div>{:else}<Blank reason={body.valuation.blank_reason} compact />{/if}
{/if}
{#if val}<ValuationInputs valuation={val} />{/if}

<style>
  .read {
    display: grid;
    max-width: 560px;
  }

  .read div {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
  }

  dt {
    flex: none;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  dd {
    min-width: 0;
    font-size: var(--fs-14);
    color: var(--ink);
    text-align: right;
  }

  dd.why {
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .sub {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .legend {
    margin-top: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
