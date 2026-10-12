<script lang="ts">
  /**
   * B 갭 예보(장전만 A 옆) — ui.briefing.v1 `gap_forecast`. 예보값·구간·상승 확률은 받은 수 그대로(단위 환산 없음).
   * 승인된 모델이 없으면(현재 UNAVAILABLE_NO_APPROVED_MODEL) 값 자리에 생산자 사유 원문. 권한 = OBSERVE_ONLY 표기.
   */
  import { NO_REASON, reasonText } from '../../../blank';
  import { desk } from '../../../data/client.svelte';
  import { now } from '../../../now.svelte';
  import SkKeyValues from '../../../widgets/skeleton/SkKeyValues.svelte';
  import ObserveMark from '../../../widgets/state/ObserveMark.svelte';
  import { say } from '../../../glossary';
  import { tip } from '../../../shell/tooltip.svelte';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import { stateLine } from '../view';
  import Zone from '../Zone.svelte';

  let { folded, ontoggle }: { folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'B';
  const topic = $derived(desk.briefing);
  const gap = $derived(topic.env?.data.gap_forecast ?? null);
  /** 값이 하나도 없어 몸통이 구획 사유 원문을 보이는 경우. */
  const blankBody = $derived(
    gap !== null && gap.forecast_pct === null && gap.interval_low === null && gap.interval_high === null && gap.prob_gap_up === null,
  );
  /** 머리 줄 = 상태 · as-of — 몸통이 사유 원문을 보이면 머리 줄에 되풀이하지 않는다(툴팁엔 남는다). */
  const meta = $derived(gap ? stateLine(gap.state, now.ms, !blankBody) : zoneMeta(ZONES[ID]));
  const LABELS = ['예보값', '구간', '상승 확률'];

  const num = (v: number | null) => (v === null ? '—' : String(v));
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle}>
  <div class="body">
    <TopicBody state={topic} topic="briefing">
      {#snippet skeleton()}<SkKeyValues labels={LABELS} />{/snippet}
      {#snippet children(env)}
        {@const g = env.data.gap_forecast}
        {#if blankBody}
          <p class="none">예보 없음</p>
          <p class="why">{reasonText(g.state.blank_reason, g.state.health)}</p>
          <p class="st" use:tip={g.state.status ?? null}>
            {say('status', g.state.status, g.state.status ?? `상태 — ${NO_REASON}`)} <ObserveMark code={g.authority} />
          </p>
        {:else}
          <dl class="kv">
            <div><dt>예보값</dt><dd class="tnum">{num(g.forecast_pct)}</dd></div>
            <div><dt>구간</dt><dd class="tnum">{num(g.interval_low)} ~ {num(g.interval_high)}</dd></div>
            <div><dt>상승 확률</dt><dd class="tnum">{num(g.prob_gap_up)}</dd></div>
          </dl>
          <p class="st">
            모델 <span class="mono">{g.model_version ?? '—'}</span> · 학습 {g.n_train ?? '—'}세션 · MAE {num(g.walk_forward_mae)} · 방향 적중
            {num(g.direction_hit_rate)} <ObserveMark code={g.authority} />
          </p>
        {/if}
      {/snippet}
    </TopicBody>
  </div>
</Zone>

<style>
  /* 골격(이름·값 3줄)과 같은 높이 — 값·사유 어느 쪽이 와도 칸이 움직이지 않는다. */
  .body {
    min-height: calc(var(--kv-row-h) * 3);
  }

  .kv {
    display: grid;
    margin: 0;
  }

  .kv div {
    display: grid;
    grid-template-columns: 72px minmax(0, 1fr);
    align-items: center;
    height: var(--kv-row-h);
    font-size: var(--fs-13);
  }

  dt {
    color: var(--ink3);
  }

  dd {
    margin: 0;
    font-family: var(--f-mono);
  }

  .none {
    font-size: var(--fs-16);
    font-weight: 500;
    color: var(--ink2);
  }

  .why {
    margin-top: 4px;
    font-size: var(--fs-13);
    line-height: 1.6;
    color: var(--ink3);
  }

  .st {
    margin-top: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
