<script lang="ts">
  /**
   * H 후보 요약 — ui.candidate_row.v1(view=top5) 시장별: 깔때기 "유니버스 n → 후보 m" · 스캔 판정 칩(서버 필드 그대로:
   * before_session = 세션 전 스캔 · expired · freshness · health) · 상위 5(서버 순서 = display_rank). 행 → P-01, "전체 →" = 칸 머리 링크.
   * 등급은 하위 필드가 계약에 없어(형식 미정) 생산자 블록의 `grade` 문자열만 칸에, 블록 전문은 툴팁(원문 키·값).
   */
  import { desk } from '../../../data/client.svelte';
  import type { CandidateMarket, CandidateRow, Market } from '../../../data/briefing';
  import type { JsonObject } from '../../../data/guard';
  import { ago, kstStamp } from '../../../format';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkTable from '../../../widgets/skeleton/SkTable.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import Skeleton from '../../../widgets/state/Skeleton.svelte';
  import { say } from '../../../glossary';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import RowDefects from '../RowDefects.svelte';
  import TopicBody from '../TopicBody.svelte';
  import { entriesText, jsonText, textField, type ZoneLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market, folded, ontoggle }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'H';
  const MARKET_LABEL: Record<Market, string> = { KR: '국장', US: '미장' };
  /**
   * 칸 폭 3/12(≈260px 본문)에서도 말줄임 없이 — 행 = 두 줄(종목명 위 · 유력 진입 전략 아래, 둘 다 종목 칸 전폭). 순위·등급은 좁게.
   * 스캔 전략은 툴팁(진입 · 스캔). 골격 행 높이도 같은 두 줄 높이(ROW_H)라 값이 와도 칸이 움직이지 않는다.
   */
  const ROW_H = '46px';
  const COLUMNS = [
    { label: '순위', width: '36px', align: 'end' as const },
    { label: '종목 · 유력 진입 전략' },
    { label: '등급', width: '40px' },
  ];
  const topic = $derived(desk.candidates);
  const markets = $derived<Market[]>(market === 'all' ? ['KR', 'US'] : [market]);

  const meta = $derived.by((): ZoneLine | string => {
    const env = topic.env;
    if (!env) return zoneMeta(ZONES[ID]);
    const scans = markets.map((m) => env.data.markets[m]?.scan ?? null);
    const created = scans.map((s) => s?.created_at).filter((s): s is string => typeof s === 'string').sort().at(-1) ?? null;
    const warn = scans.some((s) => s && (s.before_session === true || s.expired === true || s.freshness === 'stale' || s.health === 'STALE'));
    const text = created ? `스캔 ${kstStamp(created, now.ms)} (${ago(created, now.ms)})` : '스캔 시각 없음';
    return { tone: warn ? 'warn' : created ? 'ok' : 'muted', text, tip: text };
  });

  /** 등급 칸 — 생산자 등급 블록의 `grade` 문자열이 있으면 그 값, 없으면 원문 키·값 앞 두 개(형식 미정). 전문은 툴팁. */
  function grade(g: JsonObject | null): string {
    if (g === null) return '—';
    return (
      textField(g, 'grade') ??
      Object.entries(g)
        .slice(0, 2)
        .map(([k, v]) => `${k}=${jsonText(v, 40)}`)
        .join(' ')
    );
  }

  function gradeTip(g: JsonObject | null): string | null {
    return g === null ? null : entriesText(g, 200);
  }

  /**
   * 순위 출처 — 국장은 표시 순위(`display_rank`), 미장은 표시 순위가 없어 원천 순위(`rank`)(§15). 한 표 안에서 섞지 않고,
   * 시장의 행에 표시 순위가 하나라도 있으면 그것을 쓴다. 어느 필드인지 표 아래에 적는다.
   */
  function rankField(rows: readonly CandidateRow[]): 'display_rank' | 'rank' {
    return rows.some((r) => r.display_rank !== null) ? 'display_rank' : 'rank';
  }

  /** 등급 근거(`candidate_grade.basis` 원문) — 행들에 있는 값(처음 나온 순서). */
  function bases(rows: readonly CandidateRow[]): string[] {
    return [...new Set(rows.map((r) => (r.candidate_grade ? textField(r.candidate_grade, 'basis') : null)).filter((b): b is string => b !== null))];
  }

  function chips(m: CandidateMarket): string[] {
    const s = m.scan;
    if (s === null) return [];
    const out: string[] = [];
    if (s.before_session) out.push('세션 전 스캔');
    if (s.expired) out.push('만료');
    if (s.freshness && s.freshness !== 'fresh') out.push(say('freshness', s.freshness, s.freshness));
    if (s.health && s.health !== 'LIVE') out.push(say('status', s.health));
    return out;
  }

  function openSymbol(m: Market, code: string) {
    overlays.open('drawer', { type: 'symbol', market: m, code });
  }
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle} action={{ href: '/discover/candidates', label: '전체 →' }}>
  <div class="stack">
    {#each markets as m (m)}
      <div class="group">
        {#if market === 'all'}<p class="sub">{MARKET_LABEL[m]}</p>{/if}
        <TopicBody state={topic} topic="candidates">
          {#snippet skeleton()}
            <p class="line"><span>유니버스</span><Skeleton width="44px" height="12px" /><span aria-hidden="true">→</span><span>후보</span><Skeleton width="36px" height="12px" /></p>
            <SkTable caption="{MARKET_LABEL[m]} 후보 상위 5" columns={COLUMNS} rows={5} rowHeight={ROW_H} />
            <p class="foot" aria-hidden="true"><Skeleton width="min(180px, 70%)" height="10px" /></p>
          {/snippet}
          {#snippet children(env)}
            {@const c = env.data.markets[m]}
            {#if c === null}
              <!-- 골격(깔때기 줄 + 표 + 표 아래 두 줄)과 같은 높이 — 시장 구획이 없어도 칸이 줄지 않는다. -->
              <div class="mshape">
                {#if env.data.blank_reason}
                  <Blank reason={env.data.blank_reason} compact />
                {:else}
                  <p class="none">{MARKET_LABEL[m]} 후보 구획 없음(markets.{m} 없음)</p>
                {/if}
              </div>
            {:else}
              <p class="line">
                {#if c.funnel}
                  <span use:tip={c.funnel.blank_reason}>유니버스</span>
                  <b class="tnum">{c.funnel.universe_count ?? '—'}</b>
                  <span aria-hidden="true">→</span>
                  <span>후보</span>
                  <b class="tnum">{c.funnel.candidate_count ?? '—'}</b>
                {:else}
                  <span use:tip={c.blank_reason}>깔때기 구획 없음</span>
                {/if}
                {#each chips(c) as chip (chip)}<span class="chip" use:tip={c.scan?.trading_date ? `스캔 거래일 ${c.scan.trading_date}` : null}>{chip}</span>{/each}
              </p>
              {@const rf = rankField(c.rows)}
              {@const gb = bases(c.rows)}
              <div class="rows">
                {#if c.rows.length === 0}
                  <Blank reason={c.blank_reason} compact />
                {:else}
                  <table>
                    <caption class="visually-hidden">{MARKET_LABEL[m]} 후보 상위 5 — {rf === 'display_rank' ? '표시 순위' : '원천 순위'}</caption>
                    <thead>
                      <tr>{#each COLUMNS as col (col.label)}<th scope="col" class:end={col.align === 'end'} style:width={col.width}>{col.label}</th>{/each}</tr>
                    </thead>
                    <tbody>
                      {#each c.rows as r, i (i)}
                        <tr>
                          <td class="end tnum" style:height={ROW_H}>{r[rf] ?? '—'}</td>
                          <td class="name">
                            {#if r.symbol}
                              {@const code = r.symbol}
                              <button type="button" class="link" onclick={() => openSymbol(m, code)} use:tip={`${r.name ?? code} · ${code}${r.blank_reason ? ` — ${r.blank_reason}` : ''}`}
                                >{r.name ?? code}</button
                              >
                            {:else}
                              <span class="nm dim" use:tip={r.blank_reason}>{r.name ?? '종목 코드 없음'}</span>
                            {/if}
                            <span class="strat" use:tip={[r.entry_strategy ? `진입 전략 ${say('strategy', r.entry_strategy)} (${r.entry_strategy})` : null, r.scan_strategy ? `스캔 전략 ${say('strategy', r.scan_strategy)} (${r.scan_strategy})` : null].filter(Boolean).join(' · ') || null}
                              >{r.entry_strategy ? say('strategy', r.entry_strategy) : '—'}</span
                            >
                          </td>
                          <td class="grade" use:tip={gradeTip(r.candidate_grade)}>{grade(r.candidate_grade)}</td>
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                {/if}
              </div>
              <!-- 순위 출처 · 등급 근거(생산자 표기) — 두 줄까지(골격도 같은 두 줄 자리). -->
              <p class="foot" use:tip={`순위 필드 ${rf}${gb.length ? ` · 등급 근거 코드 ${gb.join(', ')}` : ''}`}>
                순위 = {rf === 'display_rank' ? '표시 순위' : '원천 순위'}{gb.length ? ` · 등급 근거 = ${gb.map((b) => say('basis', b, b)).join(', ')}` : ''}
              </p>
              <RowDefects defects={c.row_defects} cuts={c.list_cuts} />
            {/if}
          {/snippet}
        </TopicBody>
      </div>
    {/each}
  </div>
</Zone>

<style>
  .stack,
  .group {
    display: grid;
    gap: 10px;
    min-width: 0;
  }

  .sub {
    height: 18px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* 깔때기 줄 = 한 줄 고정(판정 칩이 여럿이어도 줄바꿈 없이 말줄임 — 골격과 같은 높이, CLS 0). */
  .line {
    display: flex;
    flex-wrap: nowrap;
    align-items: center;
    gap: 8px;
    height: var(--kv-row-h);
    min-width: 0;
    overflow: hidden;
    font-size: var(--fs-13);
    color: var(--ink3);
    white-space: nowrap;
  }

  .line > * {
    flex: none;
  }

  /* 순위 출처 · 등급 근거 줄 — 말줄임 없이 두 줄까지 접힌다(골격도 두 줄 자리). */
  .foot {
    min-height: 36px;
    font-size: var(--fs-12);
    line-height: 18px;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .line b {
    font-weight: 600;
    color: var(--ink);
  }

  .none {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .chip {
    font-size: var(--fs-12);
    color: var(--warn);
    background: var(--warn-soft);
    border-radius: var(--r-chip);
    padding: 1px 6px;
  }

  /* 칩은 남는 폭 안에서만(넘치면 잘림 — 전문은 툴팁). */
  .line > .chip {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* 골격(깔때기 줄 + 표 머리·두 줄 행 5 + 표 아래 두 줄)과 같은 높이. */
  .mshape {
    min-height: calc(var(--kv-row-h) + 10px + var(--row-h) + 46px * 5 + 10px + 36px);
  }

  /* 골격(머리 + 두 줄 행 5)과 같은 높이. */
  .rows {
    min-height: calc(var(--row-h) + 46px * 5);
    min-width: 0;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    table-layout: fixed;
  }

  th,
  td {
    padding: 4px 6px;
    text-align: left;
    vertical-align: middle;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    overflow-wrap: anywhere;
  }

  th {
    height: var(--row-h);
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  tbody tr:last-child td {
    border-bottom: 0;
  }

  .end {
    text-align: right;
  }

  /* 종목명(위) · 유력 진입 전략(아래) — 둘 다 종목 칸 전폭, 말줄임 없이 접힌다. */
  .link,
  .nm {
    display: block;
    max-width: 100%;
    color: var(--ink);
    text-align: left;
    line-height: 18px;
  }

  .link:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .grade {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .strat {
    display: block;
    font-size: var(--fs-12);
    line-height: 16px;
    color: var(--ink2);
  }

  .dim {
    color: var(--ink3);
  }
</style>
