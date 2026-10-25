<script lang="ts">
  /**
   * B 갭 예보(장전만 A 옆) — ui.briefing.v1 `gap_forecast`. 생산자 = 장전 walk-forward 작업
   * `scripts/ops/data_jobs/open_gap_forecast.py`(lake 과거 세션으로 검증한 뒤에만 예보, OBSERVE_ONLY).
   * 예보값·구간·상승 확률·입력·검증 한 줄은 받은 값 그대로(단위 환산·재계산 없음 — 소수 자리만 맞춘다).
   * 예보가 없으면(검증 불합격 · 입력 결손 · 생산자 없음) 값 자리에 생산자 사유 원문과, 있으면 잰 검증 한 줄. 권한 = OBSERVE_ONLY 표기.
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

  /** 받은 % 값의 소수 둘째 자리 표기(값은 바꾸지 않는다). */
  const pct = (v: number | null) => (v === null ? '—' : `${v >= 0 ? '+' : ''}${v.toFixed(2)}%`);
  const plain = (v: number | null) => (v === null ? '—' : String(v));
  const coef = (v: number | null) => (v === null ? '—' : v.toFixed(3));
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle}>
  <div class="body">
    <TopicBody state={topic} topic="briefing">
      {#snippet skeleton()}<SkKeyValues labels={LABELS} />{/snippet}
      {#snippet children(env)}
        {@const g = env.data.gap_forecast}
        {#if g.target_session}
          <p class="target">대상 세션 <span class="mono">{g.target_session}</span> 코스피 시가 갭</p>
        {/if}
        {#if blankBody}
          <p class="none">예보 없음</p>
          <p class="why">{reasonText(g.state.blank_reason, g.state.health)}</p>
          {#if g.validation_summary}<p class="sum">{g.validation_summary}</p>{/if}
          <p class="st" use:tip={g.state.status ?? null}>
            {say('status', g.state.status, g.state.status ?? `상태 — ${NO_REASON}`)} <ObserveMark code={g.authority} />
          </p>
        {:else}
          <dl class="kv">
            <div><dt>예보값</dt><dd class="tnum">{pct(g.forecast_pct)}</dd></div>
            <div>
              <dt>구간{#if g.interval_level !== null}<span class="lvl" use:tip={g.model?.band ?? null}> 수준 {g.interval_level}</span>{/if}</dt>
              <dd class="tnum">{pct(g.interval_low)} ~ {pct(g.interval_high)}</dd>
            </div>
            <div><dt>상승 확률</dt><dd class="tnum">{plain(g.prob_gap_up)}</dd></div>
          </dl>
          {#if g.inputs && g.inputs.length > 0}
            <ul class="inputs">
              {#each g.inputs as row (row.name)}
                <li use:tip={`미장 세션 ${row.sessions.join(', ') || '없음(휴장)'} · lake 기록 ${row.as_of ?? '—'}`}>
                  <span class="src">{row.source ?? '원천 표기 없음'}</span>
                  <span class="tnum">{pct(row.feature_value)}</span>
                  <span class="tnum w">× {coef(row.weight)}</span>
                </li>
              {/each}
            </ul>
          {/if}
          {#if g.validation_summary}<p class="sum">{g.validation_summary}</p>{/if}
          <p class="st">
            <span use:tip={g.model?.estimator ?? null}>학습 {g.n_train ?? '—'}세션 · 학습 끝 {g.training_end_session ?? '—'}</span>
            <ObserveMark code={g.authority} />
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

  .target {
    margin-bottom: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .kv {
    display: grid;
    margin: 0;
  }

  .kv div {
    display: grid;
    grid-template-columns: 112px minmax(0, 1fr);
    align-items: center;
    height: var(--kv-row-h);
    font-size: var(--fs-13);
  }

  dt {
    color: var(--ink3);
  }

  .lvl {
    font-size: var(--fs-12);
  }

  dd {
    margin: 0;
    font-family: var(--f-mono);
  }

  .inputs {
    margin: 6px 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .inputs li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 64px 64px;
    gap: 6px;
    line-height: 1.6;
  }

  .inputs .tnum {
    font-family: var(--f-mono);
    text-align: right;
  }

  .inputs .w {
    color: var(--ink3);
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

  .sum {
    margin-top: 6px;
    font-size: var(--fs-12);
    line-height: 1.6;
    color: var(--ink2);
  }

  .st {
    margin-top: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
