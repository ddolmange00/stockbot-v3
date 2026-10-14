<script lang="ts">
  /**
   * G13 봇 판단 표(판단 층 설계 §14-2, `judge_view` 세대 26) — 이 종목의 대상(보유 로트 · 후보 · 진입 요청)마다 판단 층의 기계별 지금 상태.
   * 상태는 러너 표의 철자를 사전 말로 옮길 뿐(판정 없음, AGENTS §3). `gate.freeze` 가 동결이면 대상 머리에 '동결'(그 공시는 툴팁).
   * 마지막 결정 · 기다리는 원자는 판단 층 효과기가 남기기 전까지 비어 있다 — 빈 칸이 아니라 그 이름의 공백으로 보인다(리드 10-15).
   * 기계의 인자 · 기억은 러너 기록 원문(접힘).
   */
  import type { PositionRow } from '../../../data/runtime';
  import { freezeOf, freezeSourceWord, groupJudge, rungCounts, type JudgeRow } from '../../../data/judge';
  import { kstStamp } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import { conditionView } from '../../../reasons.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import ContractGap from '../../../widgets/state/ContractGap.svelte';
  import ValueView from '../../brief/ValueView.svelte';

  let {
    rows,
    why,
    positions = [],
  }: {
    rows: readonly JudgeRow[] | null;
    why: string | null;
    /** 로트 대상의 이름표(수량 · 평단) — 러너 포지션 행. */
    positions?: readonly PositionRow[];
  } = $props();

  const groups = $derived(rows ? groupJudge(rows) : []);

  function entityLabel(kind: string, id: string): string {
    if (kind === 'LOT') {
      const p = positions.find((x) => x.position_id === id);
      if (p) return `${p.qty}주 · 평단 ${p.avg_price}`;
    }
    return say('judgeEntity', kind, '대상');
  }

  /** 로트 id 의 끝 조각 — 같은 수량 · 평단의 로트 둘도 갈라 보이게. */
  function idTail(id: string): string {
    return id.split(':').pop() ?? id;
  }

  function stateWord(r: JudgeRow): string {
    return say('judgeState', `${r.machine}.${r.state}`, '사전에 없는 상태');
  }

  function freezeTip(f: NonNullable<ReturnType<typeof freezeOf>>): string {
    const category = f.category ? say('disclosureCategory', f.category, '분류 사전에 없음') : '분류 없음';
    return [
      '불타기 동결 — 이 공시 뒤로 새 다리 · 추가 매수를 내지 않는다',
      f.title ? `공시 ${f.title}` : null,
      `분류 ${category}${f.severity !== null ? ` · 심각도 ${f.severity}` : ''}`,
      f.receipt_date ? `${f.receipt_date} 접수부터` : null,
      `읽은 곳 ${freezeSourceWord(f.source)}`,
    ]
      .filter((x) => x !== null)
      .join(' · ');
  }

  function lastWord(r: JudgeRow): { text: string; tip: string } | null {
    if (!r.last) return null;
    const view = conditionView(r.last.code, [r.last.owner]);
    return { text: view.text, tip: [`행 ${r.last.row}`, view.tip, r.last.at ? kstStamp(r.last.at, now.ms) : null].filter((x) => x).join(' · ') };
  }
</script>

<section class="judge" aria-label="봇 판단 표">
  <h4>봇 판단 — 기계마다 지금 상태</h4>
  {#if rows === null || groups.length === 0}
    <p class="dim">{why ?? '판단 층 행 없음'}</p>
  {:else}
    {#each groups as g (g.key)}
      {@const fz = freezeOf(g.rows)}
      <div class="ent">
        <p class="head">
          <b>{entityLabel(g.entity_kind, g.entity_id)}</b>
          <span class="mono dim" use:tip={g.entity_id}>{idTail(g.entity_id)}</span>
          <span class="dim">· {say('judgeEntity', g.entity_kind, '대상')} · {g.account_id}</span>
          {#if fz}<span class="frozen" use:tip={freezeTip(fz)}>동결</span>{/if}
        </p>
        <div class="tbl-wrap">
          <table class="tbl">
            <thead><tr><th>기계</th><th>지금 상태</th><th>마지막 결정</th><th>판단 시각</th></tr></thead>
            <tbody>
              {#each g.rows as r (r.machine)}
                {@const last = lastWord(r)}
                {@const counts = r.machine === 'ladder' ? rungCounts(r) : []}
                <tr>
                  <td>{say('judgeMachine', r.machine, '사전에 없는 기계')}</td>
                  <td>
                    <span class:warn={r.machine === 'gate.freeze' && r.state === 'Frozen'}>{stateWord(r)}</span>
                    {#if counts.length}<span class="dim"> · {counts.map((c) => `${say('judgeState', `ladder.${c.state}`, '사전에 없는 상태')} ${c.count}`).join(' · ')}</span>{/if}
                    {#if r.machine === 'gate.freeze' && fz?.title}<span class="dim"> · {fz.title}</span>{/if}
                    {#if r.waiting.length}<span class="dim"> · 기다리는 행 {r.waiting.length}</span>{/if}
                  </td>
                  <td>
                    {#if last}<span use:tip={last.tip}>{last.text}</span>{:else}<span class="dim">—</span>{/if}
                  </td>
                  <td class="tnum dim">{r.decided_at ? kstStamp(r.decided_at, now.ms) : '—'}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
        {#if g.rows.some((r) => r.last === null)}
          <!-- 리드 10-15: 마지막 결정 · 기다리는 원자는 판단 층 효과기가 남기기 전까지 이름 붙은 공백(백엔드 계약 공백). 빈 waiting 은 '없음'이 아니라 '아직 말하지 않음'. -->
          <ContractGap field="마지막 결정 · 기다리는 원자" reason={g.rows.find((r) => r.last === null)?.last_blank_reason ?? '판단 층이 아직 기록하지 않음'} compact />
        {/if}
        <details>
          <summary>러너 기록 원문(기계마다 인자 · 기억)</summary>
          {#each g.rows as r (r.machine)}
            <div class="raw">
              <p class="dim">{say('judgeMachine', r.machine, '사전에 없는 기계')}</p>
              <ValueView value={{ 인자: r.state_args, 기억: r.memory, 기다림: r.waiting }} />
            </div>
          {/each}
        </details>
      </div>
    {/each}
  {/if}
</section>

<style>
  .judge {
    display: grid;
    gap: 8px;
  }

  h4 {
    margin: 0;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  .ent {
    display: grid;
    gap: 4px;
  }

  .head {
    margin: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: baseline;
  }

  .frozen {
    font-weight: 600;
    color: var(--warn);
    border-bottom: 1px dotted var(--warn);
    cursor: help;
  }

  .warn {
    color: var(--warn);
  }

  .dim {
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
  }

  .tbl-wrap {
    overflow-x: auto;
    min-width: 0;
  }

  .tbl {
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  .tbl th,
  .tbl td {
    padding: 3px 12px 3px 0;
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

  .tnum {
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  details summary {
    cursor: pointer;
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .raw {
    display: grid;
    gap: 2px;
    padding-top: 4px;
  }

  .raw p {
    margin: 0;
  }
</style>
