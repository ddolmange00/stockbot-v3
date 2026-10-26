<script lang="ts">
  /**
   * I 세션 요약(보드 맨 위) — ui.briefing.v1 `session_briefs`(§15 계약 메모 2026-09-27): 지금 탭(국장·미장)의 브리핑을
   * 장전·장중·장마감 중 하나로 보인다(`phase` = 브리핑 · 오늘 단계, 없으면 서버 `default_phase`).
   * 2026-10-26 정민님(폰 390px): 지금 세션의 해설만 선다 — 해설의 세션일이 백엔드 세션(ui.market_session.v1 그 시장 `session_date`)과
   * 다르거나, 지금 세션을 모르거나, 해설 문단이 없으면(LLM 꺼짐 · 사실 없음) 구획째 그리지 않는다(지난 요약을 오늘 것처럼 올리지 않고,
   * 왜 없는지 문장으로 칸을 채우지 않는다 — `currentBrief`). 같은 세션의 지난 단계 해설은 머리 "· 지난 단계" + 흐리게.
   * 폰 = 논지 · 다음 확인(요약) + [전체 보기] 시트에 문단 전문 · 인용 사실. 숫자는 데스크 자릿수(소수 둘째 자리 — `factLine` ·
   * `proseNumbers`). 빠진 입력 목록 · 모델 이름 같은 개발 정보는 화면 글자가 아니다(툴팁).
   * 배치(2026-09-27 대표님): 이름 옆에 브리핑 기준 한 줄(BriefBasis), 넓은 칸(640px 이상)에서는 논지 아래 나머지 문단을 두 단으로 흘린다.
   */
  import { desk } from '../../../data/client.svelte';
  import { sessionRow } from '../../../data/marketSession';
  import type { BriefPhase } from '../../../data/sessionBriefs';
  import { kstHm, kstStamp, tradeDay } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { ZONES, type ZoneId } from '../board';
  import { caveatShown, citation, currentBrief, proseNumbers, summaryView } from '../sessionBrief';
  import BriefBasis from '../BriefBasis.svelte';
  import type { ZoneLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market, folded, ontoggle, phase }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void; phase?: BriefPhase } = $props();

  const ID: ZoneId = 'I';
  const topic = $derived(desk.briefing);
  const view = $derived(topic.env ? summaryView(topic.env.data.session_briefs, market, phase ?? null, (iso) => kstStamp(iso, now.ms)) : null);
  /** 지금 세션 = 백엔드 세션의 그 시장 날짜(시장 현지). 모르면 null → 요약을 올리지 않는다. */
  const sessionDate = $derived.by(() => {
    const ms = desk.marketSession.env?.data;
    return ms ? (sessionRow(ms, market)?.session_date ?? null) : null;
  });
  const brief = $derived(view ? currentBrief(view, sessionDate) : null);

  /** 제목 옆 한 줄 = 단계 이름(서버 단계) — 세션일 · 입력 기준 · 원천 수 · 지연 사유는 툴팁. */
  const meta = $derived.by((): ZoneLine | string => {
    if (!view || !brief) return '';
    const older = brief.header.stale_inputs.length ? `이전 원천: ${brief.header.stale_inputs.join(', ')}` : null;
    const absent = brief.header.absent_inputs.length ? `없는 원천: ${brief.header.absent_inputs.join(', ')}` : null;
    return { tone: view.tone, text: view.metaText, tip: [view.metaTip, brief.stale_reason, older, absent].filter((x): x is string => !!x).join(' · ') };
  });

  function asOf(at: string | null, day: string | null): string | null {
    return at ? kstStamp(at, now.ms) : day ? tradeDay(day) : null;
  }
  /** AI 표지 툴팁 — 모델 이름 · 프롬프트 판(개발 정보는 화면 글자가 아니다). */
  const aiTip = $derived(brief?.ai ? [brief.ai.model, brief.ai.prompt_revision].filter(Boolean).join(' · ') || null : null);
</script>

{#if view && brief}
  {@const caveat = caveatShown(brief.caveats)}
  <Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle}>
    {#snippet lead()}<BriefBasis />{/snippet}
    {#snippet body(short)}
      {#if short}
        <!-- 폰 요약(2026-10-26 폰 문법) = 논지 두 줄 + 다음 확인 두 줄. 문단 전문 · 인용 사실 · 유의점 · AI 생성 시각은 [전체 보기] 시트. -->
        <div class="ph" class:dim={brief.stale}>
          {#if brief.headline}<p class="thesis">{proseNumbers(brief.headline.text)}</p>{/if}
          {#if brief.next_watch}<p class="next"><span class="nk">다음 확인</span>{proseNumbers(brief.next_watch.text)}</p>{/if}
        </div>
      {:else}
      <dl class="brief" class:dim={brief.stale}>
        {#if brief.headline}
          <div class="para lead">
            <dt>{say('briefPhase', brief.phase)}</dt>
            <dd>{proseNumbers(brief.headline.text)}</dd>
          </div>
        {/if}
        {#if !short}
          {#each brief.sections as s, i (i)}
            <div class="para">
              <dt>{s.label ?? ''}</dt>
              <dd>
                {proseNumbers(s.text)}
                {#if s.facts.length}
                  <ul class="cites">
                    {#each s.facts as f (f.fact_id)}
                      {@const c = citation(f)}
                      <li title={f.source ?? ''}>
                        {#if c.label}<span class="cl">{c.label}</span>{/if}
                        <span class="cv tnum">{c.value}</span>
                        {#if asOf(f.as_of, f.as_of_date)}<span class="ca tnum">{asOf(f.as_of, f.as_of_date)}</span>{/if}
                      </li>
                    {/each}
                  </ul>
                {/if}
              </dd>
            </div>
          {/each}
        {/if}
        {#if brief.next_watch}
          <div class="para"><dt>다음 확인</dt><dd>{proseNumbers(brief.next_watch.text)}</dd></div>
        {/if}
        {#if !short && caveat}
          <div class="para note"><dt>유의점</dt><dd>{proseNumbers(caveat)}</dd></div>
        {/if}
      </dl>
      <p class="by">
        <span class="ai" title={aiTip ?? undefined}>AI 해설</span>
        <span class="tnum">{kstHm(brief.generated_at, now.ms)} 생성</span>
      </p>
      {/if}
    {/snippet}
  </Zone>
{/if}

<style>
  /* 칸 폭을 다 쓴다(글 폭을 묶으면 오른쪽이 반쯤 빈다 — 2026-09-24 대표님). */
  /* TERDIEN 시안 세션 요약: 문단 13.5px · 줄 1.7 · 문단마다 아래 가는 줄 · 넓으면 두 단. */
  .brief {
    display: grid;
    gap: 0;
    margin: 0;
  }

  .para {
    display: grid;
    grid-template-columns: 84px minmax(0, 1fr);
    column-gap: 14px;
    align-items: baseline;
    padding: 8px 0 10px;
    border-bottom: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-aux);
    color: var(--ink3);
  }

  dd {
    margin: 0;
    font-size: 15px;
    line-height: 1.7;
    color: var(--ink2);
    text-wrap: pretty;
  }

  .lead dd {
    font-size: 16px;
    line-height: 1.6;
    font-weight: 400;
    color: var(--ink);
  }

  .note dd {
    font-size: var(--fs-14);
    color: var(--ink3);
  }

  /* 넓은 칸 = 논지는 전폭, 나머지 문단은 두 단(높이를 낮게 — 2026-09-27 대표님 "넓고 짧게"). */
  @container (min-width: 640px) {
    .brief {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      column-gap: 32px;
    }

    .para.lead {
      grid-column: 1 / -1;
    }

    /* 두 단에서는 라벨이 문단 위로 — 문단 폭을 라벨 칸에 뺏기지 않게. */
    .para:not(.lead) {
      grid-template-columns: minmax(0, 1fr);
      row-gap: 2px;
    }
  }

  .brief.dim dd {
    color: var(--ink3);
  }

  .cites {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 14px;
    margin: 4px 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .cites li {
    display: inline-flex;
    flex-wrap: wrap;
    gap: 0 6px;
  }

  .cv {
    color: var(--ink2);
  }

  .by {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    margin-top: 12px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .ai {
    display: inline-flex;
    align-items: center;
    height: 18px;
    padding: 0 5px;
    border-radius: var(--r-tag);
    background: var(--s2);
    font-size: 12px;
    font-weight: 400;
    color: var(--ink2);
  }

  @media (max-width: 760px) {
    .para {
      grid-template-columns: minmax(0, 1fr);
      row-gap: 4px;
    }

    .lead dd {
      font-size: var(--fs-14);
    }

    /* 폰 요약 — 논지(본문 크기) · 다음 확인(회색) 각 두 줄. 넘친 문장은 [전체 보기] 시트에 전문. */
    .ph {
      display: grid;
      gap: 10px;
    }

    .thesis,
    .next {
      display: -webkit-box;
      -webkit-box-orient: vertical;
      -webkit-line-clamp: 2;
      line-clamp: 2;
      overflow: hidden;
      margin: 0;
      line-height: 1.5;
      word-break: keep-all;
      overflow-wrap: anywhere;
    }

    .thesis {
      font-size: 16px;
      color: var(--ink);
    }

    .next {
      font-size: var(--fs-14);
      color: var(--ink2);
    }

    .nk {
      margin-right: 8px;
      font-size: var(--fs-aux);
      color: var(--ink3);
    }

    .ph.dim .thesis {
      color: var(--ink3);
    }
  }
</style>
