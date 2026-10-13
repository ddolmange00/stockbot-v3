<script lang="ts">
  /**
   * 실적 발표 일정(이벤트 달력 절 · 2026-10-14 개편 — 옛 컨센서스 탭의 실적 발표 일정) — 서버 `consensus.upcoming_earnings` 그대로:
   * 발표일 · 시간대 · EPS·매출 예상. 국장은 원천이 아직 없어 사유 한 줄(백엔드 공백 G7 — 국장 실적일·배당 기준일·주총·보호예수).
   */
  import type { ConsensusBody } from '../../../data/instrument';
  import { field, numberText } from '../view';

  let { body }: { body: ConsensusBody } = $props();

  type Row = Record<string, unknown>;
  const earnings = $derived(
    body.upcoming_earnings.value && typeof body.upcoming_earnings.value === 'object' && !Array.isArray(body.upcoming_earnings.value) ? (body.upcoming_earnings.value as Row) : null,
  );
  const HOUR: Record<string, string> = { bmo: '장 시작 전', amc: '장 마감 뒤', dmh: '장중' };
</script>

{#if earnings}
  <dl class="read">
        <div><dt>발표일</dt><dd class="tnum">{field(earnings, 'event_date') ?? '—'}{typeof field(earnings, 'hour') === 'string' ? ` · ${HOUR[field(earnings, 'hour') as string] ?? field(earnings, 'hour')}` : ''}</dd></div>
        {#if field(earnings, 'eps_estimate') !== null}<div><dt>EPS 예상</dt><dd class="tnum">{numberText(field(earnings, 'eps_estimate'))}</dd></div>{/if}
        {#if field(earnings, 'revenue_estimate') !== null}<div><dt>매출 예상</dt><dd class="tnum">{numberText(field(earnings, 'revenue_estimate'))}</dd></div>{/if}
      </dl>
{:else}
  <p class="dim">예정된 실적 발표 정보 없음{body.upcoming_earnings.blank_reason ? ` — ${body.upcoming_earnings.blank_reason}` : ''}</p>
{/if}

<style>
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

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
