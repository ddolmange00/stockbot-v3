<script lang="ts">
  /**
   * 운용 상태 드로어(P-10) — ui.safety.v1(셸) + §16 ui.runtime_health.v1(Rust 러너 · execd · 감독기 · 시계 · 임대).
   * 드로어가 열려 있는 동안 러너 원천 시스템 주제를 요구한다. 운영 명령 버튼(진입 정지/재개 · KILL)은 자리만 둔다(P-11 계약 전
   * 비활성 — 쓰기 0).
   */
  import { demandTopics, desk, retryTopic } from '../../data/client.svelte';
  import Term from '../../widgets/Term.svelte';
  import { ago, kstStamp, seconds } from '../../format';
  import { now } from '../../now.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import Drawer from '../Drawer.svelte';
  import type { OverlayEntry } from '../overlay.svelte';
  import { tip } from '../tooltip.svelte';

  let { entry }: { entry: OverlayEntry } = $props();

  $effect(() => demandTopics('p10-safety', ['runtimeSystem']));
  const rt = $derived(desk.runtimeSystem.env?.data ?? null);

  const ROWS = ['모드', 'env', '주문 능력', '러너', '진입', 'KILL', '대기 제어 요청', '표면 스냅샷', '시장 세션'];
  const safety = $derived(desk.safety);
  const d = $derived(safety.env?.data ?? null);

  function yesNo(v: boolean | null, yes: string, no: string): string {
    return v === null ? '미상' : v ? yes : no;
  }
</script>

<Drawer {entry} title="운용 상태">
  {#snippet subtitle()}
    P-10 · ui.safety.v1 + 러너 원천
    {#if safety.env}· 생성 {kstStamp(safety.env.generated_at, now.ms)}{/if}
  {/snippet}

  {#if safety.kind === 'error'}
    <div class="err"><ErrorState error={safety.error} retryAt={safety.retryAt} onretry={() => retryTopic('safety')} /></div>
  {/if}

  {#if !d}
    {#if safety.kind !== 'error'}
      <!-- 로딩 골격 = 값이 들어갈 표와 같은 행·같은 라벨(§4.6) -->
      <dl class="kv" aria-busy="true">
        {#each ROWS as label (label)}
          <div><dt>{label}</dt><dd><Skeleton width="60%" height="14px" /></dd></div>
        {/each}
      </dl>
    {/if}
  {:else}
    <dl class="kv">
      <div><dt>모드</dt><dd class="mono">{d.mode ?? '—'}</dd></div>
      <div><dt>env</dt><dd class="mono">{d.env ?? '—'}</dd></div>
      <div><dt>주문 능력</dt><dd><span class="mono">{d.order_capability ?? '—'}</span>{#if d.order_capability_reason}<span class="r">{' — '}{d.order_capability_reason}</span>{/if}</dd></div>
      <div>
        <dt>러너</dt>
        <dd>
          {#if d.runner}
            {yesNo(d.runner.alive, '가동', '정지')}{#if d.runner.pid !== null}{' · '}PID <span class="mono">{d.runner.pid}</span>{/if}
            · heartbeat {d.runner.heartbeat_age_sec !== null ? seconds(d.runner.heartbeat_age_sec) : '—'} · watchdog <span class="mono">{d.runner.watchdog_verdict ?? '—'}</span>
            · 점검 {#if d.runner.last_check_at}{kstStamp(d.runner.last_check_at, now.ms)} ({ago(d.runner.last_check_at, now.ms)}){:else}—{/if}
            {#if d.runner.blank_reason}<span class="r">{' — '}{d.runner.blank_reason}</span>{/if}
          {:else}—{/if}
        </dd>
      </div>
      <div>
        <dt>진입</dt>
        <dd>
          {#if d.entry}
            {yesNo(d.entry.paused, '정지', '개방')}
            {#if d.entry.reason}<span class="r">{' — '}{d.entry.reason}</span>{/if}
            {#if d.entry.since}<span class="r">{' · '}{kstStamp(d.entry.since, now.ms)}부터</span>{/if}
            {#if d.entry.blank_reason}<span class="r">{' — '}{d.entry.blank_reason}</span>{/if}
          {:else}—{/if}
        </dd>
      </div>
      <div>
        <dt>KILL</dt>
        <dd>
          {#if d.kill}
            {yesNo(d.kill.active, '활성', '비활성')}
            {#if d.kill.reason}<span class="r">{' — '}{d.kill.reason}</span>{/if}
            {#if d.kill.blank_reason}<span class="r">{' — '}{d.kill.blank_reason}</span>{/if}
          {:else}—{/if}
        </dd>
      </div>
      <div><dt>대기 제어 요청</dt><dd class="tnum">{d.pending_control_requests ?? '—'}</dd></div>
      <div>
        <dt>표면 스냅샷</dt>
        <dd>
          {#if d.surface_snapshot}
            <span class="mono">{d.surface_snapshot.status ?? '—'}</span>
            {#if d.surface_snapshot.as_of}· as-of {kstStamp(d.surface_snapshot.as_of, now.ms)} ({ago(d.surface_snapshot.as_of, now.ms)}){/if}
          {:else}—{/if}
        </dd>
      </div>
      <div>
        <dt>시장 세션</dt>
        <dd>
          {#if d.market_session}
            국장 <span class="mono">{d.market_session.kr_phase ?? '—'}</span> · 미장 <span class="mono">{d.market_session.us_phase ?? '—'}</span>
            {#if d.market_session.status}· <span class="mono">{d.market_session.status}</span>{/if}
            {#if d.market_session.as_of}· {kstStamp(d.market_session.as_of, now.ms)} ({ago(d.market_session.as_of, now.ms)}){/if}
            {#if d.market_session.blank_reason}<span class="r">{' — '}{d.market_session.blank_reason}</span>{/if}
          {:else}—{/if}
        </dd>
      </div>
    </dl>
    {#if d.blank_reason}<p class="blank">빈 값 사유 — {d.blank_reason}</p>{/if}
  {/if}

  {#if rt}
    <h3 class="rt-h">Rust 러너 · 감독기</h3>
    {#if rt.runtime_source.status !== 'READY'}<p class="blank"><Term domain="runtimeSource" code={rt.runtime_source.status} /> — {rt.runtime_source.blank_reason ?? '사유 미제공'}</p>{/if}
    <dl class="kv">
      {#each rt.supervisors as s (s.state_dir)}
        <div>
          <dt>감독기</dt>
          <dd>
            {#if s.phase}<Term domain="supervisorPhase" code={s.phase} />{:else}—{/if} · 문서 <span class="mono">{s.status}</span>
            {#if s.observed_at}· {kstStamp(s.observed_at, now.ms)} ({ago(s.observed_at, now.ms)}){/if}
            {#if s.legacy_daemon_detected}· legacy 데몬 감지{/if}
            {#if s.blank_reason}<span class="r">{' — '}{s.blank_reason}</span>{/if}
          </dd>
        </div>
      {/each}
      {#each rt.services as sv (sv.state_dir + sv.file)}
        <div>
          <dt><Term domain="service" code={sv.service ?? sv.file} /></dt>
          <dd>
            <Term domain="lifecycle" code={sv.lifecycle_state} empty="수명 상태 없음" />
            · {sv.supervisor?.running === true ? '실행 중' : sv.supervisor?.running === false ? `멈춤${sv.supervisor.exit_code !== null ? `(코드 ${sv.supervisor.exit_code})` : ''}` : '실행 여부 모름'}
            {#if sv.clock}· 시계 <Term domain="clock" code={sv.clock.status} />{/if}
            {#if sv.new_risk_blocked === true}· 신규 위험 차단{/if}
            {#if sv.broker_write_capable === false}· 브로커 쓰기 없음{/if}
            {#if sv.fault}<span class="r">{' — 결함 '}{sv.fault}</span>{/if}
            {#if sv.blank_reason}<span class="r">{' — '}{sv.blank_reason}</span>{/if}
          </dd>
        </div>
      {/each}
      {#each rt.leases as l (l.state_dir + l.db)}
        <div><dt>쓰기 임대</dt><dd><span class="mono">{l.db}</span> · <Term domain="service" code={l.writer} /> · heartbeat {l.heartbeat_at ? `${kstStamp(l.heartbeat_at, now.ms)} (${ago(l.heartbeat_at, now.ms)})` : '—'}</dd></div>
      {/each}
    </dl>
  {/if}

  {#snippet footer()}
    <div class="cmds">
      <button type="button" class="cmd" aria-disabled="true" use:tip={'운영 명령 계약 대기 — P-11(단계 8) 전에는 쓰기 없음'}>진입 정지/재개</button>
      <button type="button" class="cmd" aria-disabled="true" use:tip={'운영 명령 계약 대기 — P-11(단계 8) 전에는 쓰기 없음'}>KILL</button>
      <span class="why">운영 명령 계약 대기</span>
    </div>
  {/snippet}
</Drawer>

<style>
  .err {
    margin-bottom: 16px;
  }

  .kv {
    display: grid;
    margin: 0;
    border-top: 1px solid var(--line);
  }

  .kv div {
    display: grid;
    grid-template-columns: 104px minmax(0, 1fr);
    align-items: center;
    gap: 12px;
    min-height: 40px;
    padding: 9px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  dt {
    color: var(--ink3);
  }

  dd {
    margin: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .r {
    color: var(--ink2);
  }

  .blank {
    margin-top: 12px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .cmds {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .cmd {
    height: 32px;
    padding: 0 12px;
    border: 1px dashed var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink3);
    font-size: var(--fs-14);
  }

  .why {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .rt-h {
    margin: 20px 0 8px;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }
</style>
