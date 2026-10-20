<script lang="ts">
  /**
   * I 세션 요약(보드 맨 위) — ui.briefing.v1 `session_briefs`(§15 계약 메모 2026-09-27): 지금 탭(통합·국장·미장)의 브리핑을
   * 장전·장중·장마감 중 하나로 보인다(2026-09-27 대표님 "국장탭에서는 국장 전용으로, 미장탭에서는 미장 전용으로 … 장중,장전,장마감
   * 각각에서"). 기본 단계 = 서버 `default_phase`(그 세션의 가장 늦은 단계). 다음 단계가 시작됐는데 새 브리핑이 없으면 서버가
   * `stale` — 지연 칩 + 흐리게. 문단은 원문 전문(자르지 않음 — 2026-09-24 대표님) + 문단마다 인용한 사실(값·단위·기준·시각).
   * 해설이 없으면 서버 사유와 입력 공백만 — 화면이 문장을 짓지 않는다. "원문 보기" = 세션 리포트 탭.
   * 배치(2026-09-27 대표님 — U9 레이아웃 몫): 이름 옆에 브리핑 기준 한 줄(BriefBasis), 보드 첫 줄을 넓게 쓰고 높이는 낮게 —
   * 넓은 칸(880px 이상)에서는 논지 아래 나머지 문단을 두 단으로 흘린다.
   */
  import { desk } from '../../../data/client.svelte';
  import type { BriefPhase } from '../../../data/sessionBriefs';
  import { kstStamp, tradeDay } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import Skeleton from '../../../widgets/state/Skeleton.svelte';
  import StaleChip from '../../../widgets/state/StaleChip.svelte';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import { citation, marketCode, summaryView } from '../sessionBrief';
  import BriefBasis from '../BriefBasis.svelte';
  import TopicBody from '../TopicBody.svelte';
  import type { ZoneLine } from '../view';
  import Zone from '../Zone.svelte';

  /** `phase` = 브리핑 · 오늘 단계(v2) — 주면 이 구획의 단계 선택을 그리지 않고 그 단계 요약을 보인다(같은 선택이 두 번 서지 않게). */
  let { market, folded, ontoggle, phase }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void; phase?: BriefPhase } = $props();

  const ID: ZoneId = 'I';
  const topic = $derived(desk.briefing);
  /** 탭마다 고른 단계(null = 서버 기본 단계). 탭을 오가도 각자 기억한다. */
  let chosen = $state<Record<string, BriefPhase | null>>({ ALL: null, KR: null, US: null });
  const view = $derived(
    topic.env ? summaryView(topic.env.data.session_briefs, market, phase ?? chosen[marketCode(market)], (iso) => kstStamp(iso, now.ms)) : null,
  );

  /** 제목 옆 한 줄 = 세션 머리 정보(서버 값) — 툴팁은 지연·해설 없음 사유와 이전·없는 원천의 이름. */
  const meta = $derived.by((): ZoneLine | string => {
    if (!view) return zoneMeta(ZONES[ID]);
    const b = view.entry?.brief ?? null;
    const reason = b?.stale_reason ?? b?.status_reason ?? view.entry?.blank_reason ?? view.block.blank_reason;
    const older = b?.header.stale_inputs.length ? `이전 원천: ${b.header.stale_inputs.join(', ')}` : null;
    const absent = b?.header.absent_inputs.length ? `없는 원천: ${b.header.absent_inputs.join(', ')}` : null;
    return { tone: view.tone, text: view.metaText, tip: [view.metaText, reason, older, absent].filter((x): x is string => !!x).join(' · ') };
  });

  function asOf(at: string | null, day: string | null): string | null {
    return at ? kstStamp(at, now.ms) : day ? tradeDay(day) : null;
  }
</script>

<!-- v2: 세션 리포트 원문은 같은 오늘 화면 아래에 이어 붙어 있다(옛 '원문 보기 →' 탭 이동 없음 — 배치는 v2 2단계). -->
<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle}>
  {#snippet lead()}<BriefBasis />{/snippet}
  <TopicBody state={topic} topic="briefing">
    {#snippet skeleton()}
      <SkLines lines={4} />
      <p class="by"><span class="ai">AI 보조 해설</span><Skeleton width="72px" height="12px" /><Skeleton width="64px" height="12px" /></p>
    {/snippet}
    {#snippet children()}
      {#if view}
        {@const code = marketCode(market)}
        {@const brief = view.entry?.brief ?? null}
        {#if phase === undefined}
        <div class="phase">
          <Segmented
            label="브리핑 단계"
            options={view.options}
            value={view.phase ?? 'PRE'}
            onchange={(id: BriefPhase) => (chosen = { ...chosen, [code]: id })}
          />
        </div>
        {/if}
        {#if !brief}
          <Blank reason={view.entry?.blank_reason ?? view.block.blank_reason} />
        {:else}
          {#if brief.stale}
            <!-- 지난 세션 요약을 오늘 보드 위에 올릴 때는 그 세션 날짜를 본문 위에 밝힌다(테이프·시장 칸은 오늘 값 — 기준일이 다르다). -->
            <p class="old">{brief.session_date ? `${tradeDay(brief.session_date)} 세션 요약` : '지난 세션 요약'} · {brief.stale_reason ?? '다음 단계가 시작돼 지금 기준이 아님'}</p>
          {/if}
          {#if brief.headline}
            <dl class="brief" class:dim={brief.stale}>
              <div class="para lead">
                <dt>{say('briefPhase', brief.phase)}</dt>
                <dd>{brief.headline.text}</dd>
              </div>
              {#each brief.sections as s, i (i)}
                <div class="para">
                  <dt>{s.label ?? s.input}</dt>
                  <dd>
                    {s.text}
                    {#if s.facts.length}
                      <ul class="cites">
                        {#each s.facts as f (f.fact_id)}
                          {@const c = citation(f)}
                          <li title={f.source ?? ''}>
                            <span class="cl">{c.label}</span>
                            <span class="cv tnum">{c.value}</span>
                            {#if c.basis}<span class="cb">{c.basis}</span>{/if}
                            {#if asOf(f.as_of, f.as_of_date)}<span class="ca tnum">{asOf(f.as_of, f.as_of_date)}</span>{/if}
                          </li>
                        {/each}
                      </ul>
                    {/if}
                  </dd>
                </div>
              {/each}
              {#if brief.next_watch}
                <div class="para"><dt>다음 확인</dt><dd>{brief.next_watch.text}</dd></div>
              {/if}
              {#if brief.caveats}
                <div class="para note"><dt>유의점</dt><dd>{brief.caveats}</dd></div>
              {/if}
            </dl>
          {:else}
            <Blank reason={brief.status_reason} />
          {/if}
          {#if brief.gaps.length}
            <!-- 빠진 입력은 유의점 한 줄이 요약한다 — 항목별 사유는 펼쳐서(2026-09-27 "주의 문구가 사방에 너무 많아"). -->
            <details class="gaps-d">
              <summary>빠진 입력 {brief.gaps.length}건</summary>
              <ul class="gaps" aria-label="입력 공백">
                {#each brief.gaps as g (g.input)}
                  <li><span class="gl">{g.label ?? g.input}</span> <span class="gs">{say('status', g.status)}</span> {g.reason ?? ''}</li>
                {/each}
              </ul>
            </details>
          {/if}
          <p class="by">
            <span class="ai">AI 보조 해설</span>
            <span class="mono">{brief.ai?.model ?? '모델 없음'}</span>
            <span class="tnum">{kstStamp(brief.generated_at, now.ms)} 생성</span>
            {#if brief.stale}<span title={brief.stale_reason ?? ''}><StaleChip asOf={brief.generated_at} /></span>{/if}
          </p>
        {/if}
      {/if}
    {/snippet}
  </TopicBody>
</Zone>

<style>
  .phase {
    margin-bottom: 12px;
  }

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
    font-size: var(--fs-body);
    line-height: 1.7;
    color: var(--ink2);
    text-wrap: pretty;
  }

  .lead dd {
    font-size: 15px;
    line-height: 1.6;
    font-weight: 600;
    color: var(--ink);
  }

  .note dd {
    font-size: var(--fs-13);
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

  .gaps-d {
    margin-top: 12px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .gaps-d > summary {
    cursor: pointer;
  }

  .gaps {
    margin: 8px 0 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 4px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .gl {
    color: var(--ink2);
  }

  .gs {
    font-size: var(--fs-12);
  }

  .old {
    margin: 0 0 10px;
    font-size: var(--fs-13);
    color: var(--ink);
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
    font-size: 11px;
    font-weight: 600;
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
  }
</style>
