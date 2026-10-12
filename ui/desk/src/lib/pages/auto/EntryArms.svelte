<script lang="ts">
  /**
   * 자동매매 · 복기·검증 — U5 진입 반사실 갈래(STRATEGY §15 U5 "스타터 1/3 vs 전량 대기 — 놓친 기회 vs 스타터 손실").
   * 원천 = §18 `ui.runtime_review.v1.entry_arms`(서버 `entry_arms_summary.v1`). 같은 후보를 즉시 진입 · 현행 규칙 · 스타터만으로
   * 같은 손절·관리·비용으로 일봉 위에서 따라간 관측 기록이다 — 매매 판단에 쓰이지 않는다.
   * 비교 문장·판정 문장은 서버 그대로(비율은 짝 N · 유효 N · 95% CI 와 함께 서버 문장 안에만). 화면은 배치와 R 표기만.
   */
  import { ARM_LABEL, type ArmBlock, type ArmCell, type ArmGroup, type EntryArmsBlock } from '../../data/entryArms';
  import { rText } from '../../data/valuation';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';

  let { block }: { block: EntryArmsBlock } = $props();

  const total = $derived(block.totals[0] ?? null);

  function groupName(g: ArmGroup): string {
    if (g.strategy_id === null) return `${g.market_word} 전체`;
    return `${say('strategy', g.strategy_id, g.strategy_id)} · ${say('discoveryAxis', g.discovery_axis, g.discovery_axis ?? '—')}`;
  }

  function dist(a: ArmBlock): string {
    const r = a.r_net;
    if (r === null) return '표본 0';
    return `중앙 ${rText(r.median_bp) ?? '—'} · 사분위 ${rText(r.p25_bp) ?? '—'} ~ ${rText(r.p75_bp) ?? '—'} · 합 ${rText(r.sum_bp) ?? '—'} (n ${r.n})`;
  }

  function cell(c: ArmCell | null): string {
    if (c === null) return '진행 중';
    if (c.status === 'CLOSED') return `${rText(c.r_net_bp) ?? '—'} · ${say('entryArmReason', c.reason, c.reason)}`;
    if (c.status === 'NOT_ENTERED') return `0R · ${say('entryArmReason', c.reason, c.reason)}`;
    return `중단 · ${say('entryArmReason', c.reason, c.reason)}`;
  }

  function cellTip(c: ArmCell | null): string | null {
    if (c === null) return '아직 결론 나지 않은 갈래는 기록하지 않음';
    const parts = [say('entryBasis', c.entry_basis, c.entry_basis), `패키지 ${c.package_version}`];
    if (c.entry_date) parts.push(`${c.entry_date} ~ ${c.last_date ?? '—'} · ${c.sessions ?? '—'} 세션`);
    if (c.mfe_r_bp !== null || c.mae_r_bp !== null) parts.push(`MFE ${rText(c.mfe_r_bp) ?? '—'} · MAE ${rText(c.mae_r_bp) ?? '—'}(첫 체결가 기준)`);
    if (c.r_gross_bp !== null && c.status === 'CLOSED') parts.push(`비용 전 ${rText(c.r_gross_bp)}`);
    return parts.join(' · ');
  }

  function dir(c: ArmCell | null): string {
    const r = c?.r_net_bp ?? null;
    return r === null || r === 0 ? '' : r > 0 ? 'dir-up' : 'dir-down';
  }

  /** 묶음이 하나면 그 묶음(전략 이름이 있는 쪽)만, 여럿이면 시장 전체 다음에 묶음들. */
  const groups = $derived(block.groups.length === 1 ? block.groups : [...block.totals, ...block.groups]);
</script>

<div class="ea">
  <p class="summary">
    <span class="tnum">후보 {block.candidates} · 기록 {block.rows}행</span>
    {#if block.from_date} · <span class="tnum">{block.from_date} ~ {block.to_date ?? '—'}</span>{/if}
    <span class="sub" use:tip={`${block.generator} · ${block.fill_rule} · ${block.pm_rule}`}>같은 손절·보유 관리 규칙·수수료·세금·슬리피지로 완료 일봉 위에서 따라간 관측(정밀도 일봉만) · 최근 {block.window_days}일 · 매매 판단에 쓰이지 않음</span>
  </p>
  {#if block.blank_reason}<p class="blank">{block.blank_reason}</p>{/if}

  {#each groups as g (g.key)}
    <div class="grp">
      <h4>{groupName(g)} <span class="dim">— 후보 {g.candidates}{#if g.package_versions.length} · 패키지 {g.package_versions.join(', ')}{/if}</span></h4>
      <ul class="cmp">
        {#each g.comparisons as c (c.pair)}
          <li class="sev-{c.verdict.status === 'FIRED' ? c.verdict.severity : 'NONE'}">
            <span class="badge" class:sev-WARN={c.verdict.status === 'FIRED' && c.verdict.severity === 'WARN'}><Term domain="verdict" code={c.verdict.code === 'INSUFFICIENT_SAMPLE' ? null : c.verdict.code} empty="판정 보류" /></span>
            <span class="ct">{c.text}</span>
            <span class="sub">{c.verdict.text}{#if c.censored_excluded} · 중단 갈래가 있어 뺀 짝 {c.censored_excluded}{/if}</span>
          </li>
        {/each}
      </ul>
      <div class="arms">
        {#each g.arms as a (a.arm)}
          <div class="arm">
            <span class="an">{ARM_LABEL[a.arm]}</span>
            <span class="tnum" data-k="결론">청산 {a.closed} · 미진입 {a.not_entered} · 중단 {a.censored}</span>
            <span class="tnum" data-k="비용 후 R">{dist(a)}</span>
            <span class="tnum" data-k="이익·손실 R" use:tip={a.arm === 'STARTER_ONLY' ? '손실 R 합 = 스타터 손실' : null}>이익 {a.wins}건 {rText(a.win_r_sum_bp) ?? '—'} · 손실 {a.losses}건 {rText(a.loss_r_sum_bp) ?? '—'}</span>
          </div>
        {/each}
      </div>
    </div>
  {/each}

  {#if block.recent.length}
    <h4>최근 후보 <span class="dim">— 즉시 진입 · 현행 규칙 · 스타터만(비용 후 R)</span></h4>
    <ul class="rows">
      {#each block.recent as r (r.candidate_id)}
        <li>
          <span class="nm" use:tip={r.blank_reason}>{r.name ?? r.symbol ?? r.instrument_id}</span>
          <span class="dim">{r.decided_at ? kstStamp(r.decided_at, now.minute) : '—'} · {say('strategy', r.strategy_id, r.strategy_id ?? '—')}</span>
          <span class="sub">
            {ARM_LABEL.IMMEDIATE} <span class={dir(r.immediate)} use:tip={cellTip(r.immediate)}>{cell(r.immediate)}</span> ·
            {ARM_LABEL.ACTIVE_RULE} <span class={dir(r.active_rule)} use:tip={cellTip(r.active_rule)}>{cell(r.active_rule)}</span> ·
            {ARM_LABEL.STARTER_ONLY} <span class={dir(r.starter_only)} use:tip={cellTip(r.starter_only)}>{cell(r.starter_only)}</span>
          </span>
        </li>
      {/each}
    </ul>
  {/if}
  {#if total === null && !block.blank_reason}<p class="blank">이 시장의 기록 없음</p>{/if}
</div>

<style>
  .ea {
    display: grid;
    gap: 14px;
    min-width: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .summary {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .sub {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .blank,
  .dim {
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  h4 {
    margin: 0 0 6px;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
  }

  h4 .dim {
    font-weight: 400;
  }

  .grp {
    padding-top: 10px;
    border-top: 1px solid var(--line);
  }

  .cmp,
  .rows {
    display: grid;
    gap: 6px;
    margin: 0 0 8px;
    padding: 0;
    list-style: none;
    overflow-wrap: anywhere;
  }

  .cmp li {
    display: grid;
    grid-template-columns: minmax(7em, 11em) minmax(0, 1fr);
    gap: 2px 12px;
  }

  .cmp li .sub {
    grid-column: 2;
  }

  .cmp li.sev-WARN .ct {
    color: var(--ink);
  }

  .badge {
    justify-self: start;
    font-size: var(--fs-12);
    padding: 1px 6px;
    border: 1px solid var(--line2);
    border-radius: 999px;
    color: var(--ink3);
  }

  .badge.sev-WARN {
    color: var(--ink);
    font-weight: 600;
    border-color: var(--warn);
  }

  .arms {
    display: grid;
    gap: 2px;
  }

  .arm {
    display: grid;
    grid-template-columns: 7em minmax(12em, 0.8fr) minmax(0, 1.6fr) minmax(0, 1.2fr);
    gap: 2px 12px;
    align-items: baseline;
  }

  .an,
  .nm {
    font-weight: 500;
    color: var(--ink);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  @media (max-width: 1100px) {
    .arm {
      grid-template-columns: minmax(0, 1fr);
    }

    .arm > span[data-k]::before {
      content: attr(data-k) ' ';
      color: var(--ink3);
    }

    .cmp li {
      grid-template-columns: minmax(0, 1fr);
    }

    .cmp li .sub {
      grid-column: 1;
    }
  }
</style>
