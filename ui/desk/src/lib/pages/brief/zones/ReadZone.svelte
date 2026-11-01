<script lang="ts">
  /**
   * S AI 시장 판독(2026-11-01 시안 A '판독 먼저' — DESK-1101 §5-2 ①, 옛 세션 요약 자리 §5-10): AI 최종 선정이 장전에 쓴 시장 판독
   * (`ui.ai_selection.v1` 머리 `market_read` — 선정 저장소의 같은 저장본을 서버가 읽기만 함):
   *   국면 한 마디(위험 선호 · 중립 · 위험 회피) → 요지 두 문장 → 다섯 항목(방향 · 심리 · 위험 인식 · 수급 · 변동성 기대) → 오늘 유리한 ·
   *   불리한 셋업(서버 이름). 문장마다 [근거 n] 을 누르면 그 문장이 인용한 사실(이름 · 값 · 출처 · 시점)이 펼쳐진다(AiSentences).
   * 판독이 아직 없으면(설치 전 · 실행 전 · 실패) 서버 사유 한 줄 + 그 자리에 시장 방향 판정(DirectionVerdict — ui.market_direction.v1).
   * 문장 · 국면 · 셋업 이름은 서버 것 그대로 — 화면은 문장을 짓지 않는다(AGENTS §3). 답은 TodayBoard 가 1분마다 받아 오늘 후보와 같이 쓴다.
   * 모션 = 국면 한 마디가 처음 그릴 때 한 번 올라온다(움직임 줄이기면 없음, 기본 상태 = 보임).
   * 폰 = 국면 + 요지 첫 문장, 전부는 [전체 보기] 시트.
   */
  import { AI_READINGS, type AiReading, type AiSelectionData, type AiSetupView } from '../../../data/aiSelection';
  import type { FetchError } from '../../../data/protocol';
  import { kstHm, tradeDay } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import AiSentences from '../../auto/AiSentences.svelte';
  import { V2_ZONES } from '../board';
  import DirectionVerdict from '../DirectionVerdict.svelte';
  import type { BriefPhase } from '../phase';
  import Zone from '../Zone.svelte';

  let { market, phase, ai, error }: { market: BriefMarket; phase: BriefPhase; ai: AiSelectionData | null; error: FetchError | null } = $props();

  const mine = $derived(ai !== null && ai.market === market ? ai : null);
  const read = $derived(mine?.market_read ?? null);
  /** 판독이 없는 까닭 — 서버 사유, 받기 전이면 조회 오류 · 대기. */
  const why = $derived.by((): string => {
    if (mine) return mine.market_read_blank_reason ?? mine.session_blank_reason ?? mine.blank_reason ?? '시장 판독 없음';
    if (error) return `AI 선정 조회 실패 — ${error.message}`;
    return '받는 중';
  });

  const READING_NAME: Record<AiReading, string> = {
    direction: '방향',
    sentiment: '심리',
    risk_perception: '위험 인식',
    flows: '수급',
    volatility_expectation: '변동성 기대',
  };

  const meta = $derived.by(() => {
    if (read && mine) {
      const at = read.decided_at ? `${kstHm(read.decided_at, now.minute)} 판독` : '판독 시각 없음';
      const session = mine.session ? `${tradeDay(mine.session)} 세션` : null;
      return { tone: 'ok' as const, text: [session, at].filter(Boolean).join(' · '), tip: 'AI 최종 선정의 장전 시장 판독 — 문장마다 근거 n 을 누르면 인용한 사실' };
    }
    return { tone: 'muted' as const, text: '판독 없음 — 시장 방향 판정', tip: why };
  });

  const setupName = (s: AiSetupView) => s.setup_name ?? '이름 표에 없는 셋업';
  const chipTip = (s: AiSetupView) => [s.sentence?.text ?? null, s.setup_name === null ? s.setup_name_blank_reason : null].filter(Boolean).join(' · ') || null;
</script>

<Zone id="S" title={V2_ZONES.S.title} {meta}>
  {#snippet body(brief)}
    {#if read}
      <div class="regime">
        <span class="w">{read.regime ? say('aiRegime', read.regime) : '국면 없음'}</span>
      </div>
      <div class="summary">
        <AiSentences title="" sentences={brief ? read.summary.slice(0, 1) : read.summary} />
      </div>
      {#if !brief}
        <dl class="rows">
          {#each AI_READINGS as k (k)}
            {#if read.readings[k].length}
              <div class="rr">
                <dt>{READING_NAME[k]}</dt>
                <dd><AiSentences title="" sentences={read.readings[k]} /></dd>
              </div>
            {/if}
          {/each}
        </dl>
        {#if read.favored_setups.length || read.disfavored_setups.length}
          <div class="chips" role="list" aria-label="오늘 유리한 · 불리한 셋업">
            {#each read.favored_setups as s (s.setup)}
              <span class="chip fav" role="listitem" use:tip={chipTip(s)}><span class="pre">유리</span>{setupName(s)}</span>
            {/each}
            {#each read.disfavored_setups as s (s.setup)}
              <span class="chip dis" role="listitem" use:tip={chipTip(s)}><span class="pre">불리</span>{setupName(s)}</span>
            {/each}
          </div>
        {/if}
        {#if read.key_risks.length}
          <div class="risks"><AiSentences title="오늘 위험" sentences={read.key_risks} tone="bear" /></div>
        {/if}
      {/if}
    {:else}
      <!-- 판독 없음 — 서버 사유 한 줄, 그 자리에 시장 방향 판정. -->
      <p class="none">{why}</p>
      <DirectionVerdict {market} {phase} />
    {/if}
  {/snippet}
</Zone>

<style>
  .regime {
    display: flex;
    align-items: baseline;
    gap: 14px;
    margin: 0 0 8px;
  }

  /* 국면 한 마디 — 화면에서 가장 큰 글자(굵기 700 둘 중 하나). 처음 그릴 때 한 번 올라온다. */
  .w {
    font-size: 26px;
    font-weight: 700;
    line-height: 1.25;
    color: var(--ink);
    white-space: nowrap;
    animation: rise var(--dur-rise) var(--ease) both;
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(6px);
    }
  }

  .summary :global(p) {
    font-size: var(--fs-16);
    line-height: 1.65;
    max-width: 72ch;
    word-break: keep-all;
  }

  .rows {
    display: grid;
    gap: 10px;
    margin: 14px 0 0;
    padding: 12px 0 0;
    border-top: 1px solid var(--line);
  }

  .rr {
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr);
    column-gap: 16px;
    align-items: baseline;
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  dd {
    margin: 0;
    min-width: 0;
  }

  .rr :global(.k:empty),
  .summary :global(.k:empty) {
    display: none;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 14px 0 0;
  }

  .chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    padding: 0 10px;
    border-radius: 999px;
    background: var(--s2);
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .chip.fav {
    color: var(--ink);
  }

  .pre {
    color: var(--ink3);
  }

  .fav .pre {
    color: var(--pt);
  }

  .risks {
    margin-top: 14px;
  }

  .none {
    margin: 0 0 8px;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  @media (prefers-reduced-motion: reduce) {
    .w {
      animation: none;
    }
  }

  @media (max-width: 760px) {
    .w {
      font-size: 22px;
    }

    .summary :global(p) {
      font-size: var(--fs-15);
    }

    .rr {
      grid-template-columns: minmax(0, 1fr);
      row-gap: 2px;
    }
  }
</style>
