<script lang="ts">
  /**
   * 시스템 › 상태 — TERDIEN 시안 SysStatus(10-19): 요약 한 줄 → 회로(수집기 → lake → 러너 → 집행 → 브로커 · 데스크, 선 위 흐름 점 + 램프)
   * → 서비스 표 → 맥박·임대·세대 | 감독기 | 운영 명령 → 전략 패키지.
   * 램프는 `status.ts` — 서버 값의 참·거짓·상태 코드에만 색(판정은 러너·감독기 문서). 시안에 있고 계약에 없는 램프·칸은 계약 공백으로 등록.
   * 흐름 점은 양 끝 서비스가 살아 있을 때만 흐르고, 끊기면 멈춘다(plan/UI.md §5.6 ML-073). 모션 줄이기 = 점이 멈춘 채 보인다.
   */
  import { NO_REASON, reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { RuntimeHealthData, ServiceRow } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import CommandBar from '../../shell/CommandBar.svelte';
  import { adoptedDown, adoptedDownText } from '../../shell/serviceState';
  import { tip } from '../../shell/tooltip.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';
  import { sourceLine } from '../auto/view';
  import { age, circuitLamps, circuitNodes, flowing, lampScore, uptime, type Lamp, type NodeId } from './status';

  let { d }: { d: RuntimeHealthData } = $props();

  $effect(() => demandTopics('system-status-data', ['systemData']));
  const data = $derived(desk.systemData.env?.data ?? null);

  const GAP_LABEL: Record<string, string> = {
    runtime_heartbeat: '러너 heartbeat 표',
    collector: '수집기 상태',
    execution_mode: '러너 실행 모드',
  };

  const nodes = $derived(circuitNodes(d));
  const lamps = $derived(circuitLamps(d, data, now.ms));
  const score = $derived(lampScore(lamps));
  const sup = $derived(d.supervisors[0] ?? null);
  const hb = $derived(d.heartbeats?.[0] ?? null);
  const src = $derived(sourceLine(d.runtime_source));
  const gensOk = $derived(d.generations.filter((g) => g.status === 'OK').length);

  // ── 회로 배치(시안 1140×300 무대) — 마디 왼쪽 위 · 램프 왼쪽 위.
  const POS: Record<NodeId, [number, number]> = {
    SOURCE: [26, 112],
    STOCK_STREAM: [262, 26],
    LAKE: [262, 190],
    STOCK_RUNTIME: [520, 112],
    STOCK_EXECD: [770, 112],
    STOCK_BROKER_VIEW: [1000, 112],
    STOCK_SURFACE: [770, 222],
    STOCKCTL: [26, 222],
  };
  const LAMP_POS: Record<string, [number, number]> = {
    'STOCKCTL:doc': [26, 266],
    'STOCK_STREAM:run': [262, 70],
    'STOCK_STREAM:wire': [262, 90],
    'LAKE:KR': [262, 234],
    'LAKE:US': [262, 254],
    'STOCK_RUNTIME:run': [520, 156],
    'STOCK_RUNTIME:hb': [520, 176],
    'STOCK_RUNTIME:gen': [520, 196],
    'STOCK_RUNTIME:lease': [520, 216],
    'STOCK_RUNTIME:clock': [520, 236],
    'STOCK_EXECD:run': [770, 20],
    'STOCK_EXECD:conn': [770, 40],
    'STOCK_EXECD:host': [770, 60],
    'STOCK_EXECD:risk': [770, 80],
    'STOCK_BROKER_VIEW:run': [1000, 156],
    'STOCK_BROKER_VIEW:truth': [1000, 176],
    'STOCK_SURFACE:run': [770, 266],
  };
  const WIRES: { a: NodeId; b: NodeId; d: string }[] = [
    { a: 'SOURCE', b: 'STOCK_STREAM', d: 'M176 126 C218 126 218 40 254 40' },
    { a: 'STOCK_STREAM', b: 'STOCK_RUNTIME', d: 'M412 40 C470 40 470 126 512 126' },
    { a: 'LAKE', b: 'STOCK_RUNTIME', d: 'M412 204 C470 204 470 126 512 126' },
    { a: 'STOCK_RUNTIME', b: 'STOCK_EXECD', d: 'M676 126 H762' },
    { a: 'STOCK_EXECD', b: 'STOCK_BROKER_VIEW', d: 'M918 126 H992' },
    { a: 'STOCK_RUNTIME', b: 'STOCK_SURFACE', d: 'M676 142 C718 142 718 236 762 236' },
  ];
  const wires = $derived(WIRES.map((w) => ({ ...w, on: flowing(nodes, w.a, w.b) })));
  const nodeName = $derived(new Map(nodes.map((n) => [n.id, n.name])));

  function lampAria(l: Lamp): string {
    const t = l.tone === 'ok' ? '정상' : l.tone === 'warn' ? '주의' : l.tone === 'info' ? '값' : '모름';
    return `${nodeName.get(l.node) ?? ''} ${l.label} ${t}${l.value ? ` ${l.value}` : ''}`;
  }

  // ── 서비스 표 칸(서버 참·거짓 — good = 참일 때 정상인가).
  type Flag = { label: string; value: boolean | null; good: boolean };
  function flags(s: ServiceRow): Flag[] {
    return [
      { label: 'execd 연결', value: s.execution_connected, good: true },
      { label: '브로커 진실', value: s.broker_truth_healthy, good: true },
      { label: '호스트 안전', value: s.host_safety_verified, good: true },
      { label: '시계', value: s.clock?.healthy ?? null, good: true },
      { label: '신규 위험 차단', value: s.new_risk_blocked, good: false },
      { label: '격리', value: s.fenced, good: false },
    ];
  }
  const flagTone = (f: Flag) => (f.value === null ? '' : f.value === f.good ? 'ok' : 'warn');
  const FLAG_HEADS = ['execd 연결', '브로커 진실', '호스트 안전', '시계', '신규 위험 차단', '격리'];
  const svcReasons = $derived([...new Set(d.services.map((x) => x.blank_reason))]);
  const sharedReason = $derived(d.services.length > 1 && svcReasons.length === 1 ? svcReasons[0] : null);

  function runText(s: ServiceRow): { tone: string; text: string; tip: string | null } {
    if (adoptedDown(s)) {
      const t = adoptedDownText(s);
      return { tone: '', text: t.text, tip: t.tip };
    }
    const r = s.supervisor?.running;
    if (r === null || r === undefined) return { tone: '', text: '실행 값 없음', tip: s.blank_reason };
    if (!r) return { tone: 'warn', text: '멈춤', tip: s.supervisor?.exit_code !== null && s.supervisor?.exit_code !== undefined ? `종료 코드 ${s.supervisor.exit_code}` : (s.supervisor?.fault ?? null) };
    if (s.supervisor?.health_stale) return { tone: 'warn', text: '스냅샷 낡음', tip: null };
    return { tone: 'ok', text: '가동', tip: null };
  }
</script>

<!-- 시안에 있고 계약에 없는 회로 램프·칸 — 메인 화면에 그리지 않고 계약 공백 목록에만. -->
<ContractGap field="시스템 › 회로 › KIS 시세 WS 구독 수 · REST 사용량" reason="ui.runtime_health.v1 · ui.data_health.v1 에 원천 연결 칸 없음(수집기 wire 재연결·거부 수만)" />
<ContractGap field="시스템 › 회로 › DART · SEC 수집 시각" reason="공시 수집기 상태를 싣는 시스템 계약 없음" />
<ContractGap field="시스템 › 회로 › 판단 루프 지연 · 체결통보 구독" reason="러너 스냅샷에 판단 주기 지연·체결통보 구독 상태 칸 없음" />
<ContractGap field="시스템 › 회로 › 화면 서버 응답 시간" reason="stock-surface 자기 응답 지연을 싣는 계약 없음" />
<ContractGap field="시스템 › 서비스 › 메모리 · CPU" reason="감독기 자식 스냅샷에 프로세스 자원 칸 없음" />
<ContractGap field="시스템 › 감독기 › stack-watchdog · 예약 작업 · 로그온 자동시작" reason="감독기 문서에 바깥 감시·예약 작업 상태 없음" />
<ContractGap field="시스템 › 운영 명령 기록" reason="플랫폼 명령 이력 목록 조회 계약 없음(ui.human_command.v1 = 지금 허용 여부만)" />
<ContractGap field="시스템 › 전략 패키지 › 셋업 대기 · 진입 · 오늘 발화 · 최근 사유" reason="ui.runtime_health.v1 packages.members = id·버전·배포 상태만" />
{#each d.gaps as g (g.field)}<ContractGap field={GAP_LABEL[g.field] ?? g.field} reason={g.reason} />{/each}

<p class="sum">
  <span class="dot {score.warn.length ? 'warn' : score.judged ? 'ok' : ''}" aria-hidden="true"></span>
  <span>램프 <b class="m">{score.ok}/{score.judged}</b> 정상</span>
  {#if score.warn.length}<span class="part">주의 {score.warn.map((l) => `${nodeName.get(l.node)} ${l.label}${l.value ? ` ${l.value}` : ''}`).join(' · ')}</span>{/if}
  {#if hb}<span class="part">러너 {hb.execution_mode ? say('execMode', hb.execution_mode, hb.execution_mode) : '모드 값 없음'}{#if sup?.started_at} · 가동 <b class="m">{uptime(sup.started_at, now.ms)}</b>{/if}</span>{/if}
  <span class="part">세대 <b class="m">{gensOk}/{d.generations.length}</b> · 패키지 <b class="m">{d.packages.members.length}</b></span>
  <span class="part" use:tip={src.tip}>원천 {src.text}</span>
</p>

<section class="sec" aria-label="회로">
  <h2 class="sh">회로 <span class="mu">수집기 → 러너 → 집행 → 브로커 · 데스크</span></h2>
  <div class="stage-wrap">
    <div class="stage">
      <svg width="1140" height="300" viewBox="0 0 1140 300" aria-hidden="true">
        {#each wires as w (w.d)}<path class="wire" d={w.d}></path>{/each}
        {#each wires as w (w.d)}{#if w.on}<path class="flow" d={w.d}></path>{/if}{/each}
      </svg>
      {#each nodes as n (n.id)}
        <div class="node" class:dead={n.alive === false} class:unk={n.alive === null && n.id !== 'SOURCE' && n.id !== 'LAKE'} style:left="{POS[n.id][0]}px" style:top="{POS[n.id][1]}px">
          <b>{n.name}</b><span>{n.sub}</span>
        </div>
      {/each}
      {#each lamps as l (l.id)}
        {@const p = LAMP_POS[l.id]}
        {#if p}
          <div class="lmp" style:left="{p[0]}px" style:top="{p[1]}px" role="img" aria-label={lampAria(l)} use:tip={l.tip}>
            <span class="dot {l.tone}" class:blink={l.tone === 'warn'}></span>{l.label}{#if l.value}<span class="m">{l.value}</span>{/if}
          </div>
        {/if}
      {/each}
    </div>
  </div>
  <!-- 폰: 회로 대신 마디별 램프 목록 -->
  <ul class="lamp-list">
    {#each lamps as l (l.id)}
      <li use:tip={l.tip}><span class="dot {l.tone}" aria-hidden="true"></span><span class="mu">{nodeName.get(l.node)}</span> {l.label}{#if l.value}<span class="m mu">{l.value}</span>{/if}</li>
    {/each}
  </ul>
</section>

<section class="sec" aria-label="서비스">
  <h2 class="sh">서비스 <span class="mu">감독 stockctl{#if sup?.started_at} · 기동 {kstStamp(sup.started_at, now.ms)}{/if}</span></h2>
  {#if d.services.length === 0}<p class="blank">게시된 서비스 문서 없음</p>{/if}
  {#if sharedReason}<p class="blank">모든 서비스 — {sharedReason}</p>{/if}
  <div class="tw">
    <table class="t">
      <thead>
        <tr><th>서비스</th><th>상태</th><th>실행</th><th class="r">PID</th><th class="r">가동</th><th class="r">스냅샷</th><th class="r">재기동</th>{#each FLAG_HEADS as h (h)}<th>{h}</th>{/each}</tr>
      </thead>
      <tbody>
        {#each d.services as s (s.state_dir + s.file)}
          {@const run = runText(s)}
          <tr>
            <td><Term domain="service" code={s.service ?? s.file} />{#if s.blank_reason && !sharedReason}<span class="why">{s.blank_reason}</span>{/if}</td>
            <td><Term domain="lifecycle" code={s.lifecycle_state} empty="값 없음" /></td>
            <td class={run.tone} use:tip={run.tip}>{run.text}</td>
            <td class="r m">{s.supervisor?.pid ?? ''}</td>
            <td class="r m">{uptime(s.supervisor?.started_at ?? null, now.ms) ?? ''}</td>
            <td class="r m">{age(s.supervisor?.last_snapshot_at ?? null, now.ms) ?? ''}</td>
            <td class="r m">{s.supervisor?.restarts ?? ''}</td>
            {#each flags(s) as f (f.label)}
              <td><span class="dot {flagTone(f)}" aria-hidden="true"></span> <span class:mu={f.value === null}>{f.value === null ? '?' : f.value ? '예' : '아니오'}</span></td>
            {/each}
          </tr>
          {#if s.driver_stall}
            <tr class="sub" class:crit={s.driver_stall.stalled}><td colspan={7 + FLAG_HEADS.length} class="wrap"><span class="dot {s.driver_stall.stalled ? 'crit' : 'warn'}" aria-hidden="true"></span> {s.driver_stall.stalled ? '주행 멈춤' : '주행 실패'} 연속 {s.driver_stall.failed_ticks}틱 · {kstStamp(new Date(s.driver_stall.since_unix_ns / 1e6).toISOString(), now.ms)}부터 · <span class="m">{s.driver_stall.code}</span> <span class="mu">{s.driver_stall.detail}</span></td></tr>
          {/if}
          {#if s.missing && s.missing.length}
            <tr class="sub"><td colspan={7 + FLAG_HEADS.length} class="wrap">준비 안 된 조건 — {#each s.missing as m, i (m.condition)}{i > 0 ? ' · ' : ''}<Term domain="readiness" code={m.condition} /> <span class="mu">(<Term domain="readiness" code={m.reason} />{m.evidence ? ` · ${m.evidence}` : ''})</span>{/each}</td></tr>
          {/if}
        {/each}
      </tbody>
    </table>
  </div>
</section>

<div class="cols">
  <section class="sec" aria-label="맥박·임대·세대">
    <h2 class="sh">맥박 · 쓰기 임대 · 세대</h2>
    <dl class="kv">
      {#each d.heartbeats ?? [] as h (h.state_dir)}
        <dt>러너 맥박</dt>
        <dd class="tn">{h.status === 'LIVE' ? '살아 있음' : h.status === 'STALE' ? '멈춤 의심' : say('status', h.status, h.status)}{#if h.age_sec !== null} · {h.age_sec}초 전{/if}{#if h.sequence !== null} · 순번 {h.sequence}{/if}{#if h.pid !== null} · PID {h.pid}{/if}{#if h.blank_reason}<span class="why">{h.blank_reason}</span>{/if}</dd>
      {/each}
      {#if d.execution_mode}
        <dt>실행 모드</dt>
        <dd use:tip={d.execution_mode.mode ? d.execution_mode.blank_reason : reasonText(d.execution_mode.blank_reason)}>{d.execution_mode.mode ? say('execMode', d.execution_mode.mode, d.execution_mode.mode) : '값 없음'}</dd>
      {/if}
      {#each d.leases as l (l.state_dir + l.db)}
        <dt>쓰기 임대</dt>
        <dd class="tn">{l.db} · <Term domain="service" code={l.writer} /> {l.pid}{#if l.heartbeat_at} · 갱신 {age(l.heartbeat_at, now.ms)} 전{/if}{#if l.acquired_at} · 획득 {kstStamp(l.acquired_at, now.ms)}{/if}</dd>
      {/each}
      {#each d.generations as g (g.state_dir + g.db)}
        <dt>스키마 세대</dt>
        <dd class="tn"><span class:wn={g.status !== 'OK'}>{g.db} {g.generation ?? '?'}/{g.expected_generation}</span> · <Term domain="status" code={g.status} />{#if g.blank_reason}<span class="why">{g.blank_reason}</span>{/if}</dd>
      {/each}
      {#each d.services.filter((s) => s.clock !== null) as s (s.state_dir + s.file)}
        <dt>시계</dt>
        <dd class="tn"><Term domain="service" code={s.service ?? s.file} /> <span class:wn={s.clock?.healthy === false}>{s.clock?.status ?? '값 없음'}</span>{#if s.clock?.offset_ns !== null && s.clock?.offset_ns !== undefined} · 차 {(s.clock.offset_ns / 1e6).toFixed(3)}ms{/if}{#if s.clock?.sync_fault} · {s.clock.sync_fault}{/if}</dd>
      {/each}
    </dl>
  </section>

  <section class="sec" aria-label="감독기">
    <h2 class="sh">감독기</h2>
    {#if d.supervisors.length === 0}<p class="blank">러너 상태 폴더가 지정되지 않음</p>{/if}
    <table class="t">
      <tbody>
        {#each d.supervisors as s (s.state_dir)}
          <tr>
            <td>stockctl</td>
            <td class={s.status === 'OK' && !s.fault ? 'ok' : 'wn'}>{#if s.phase}<Term domain="supervisorPhase" code={s.phase} />{:else}단계 값 없음{s.blank_reason || s.status !== 'OK' ? '' : ` — ${NO_REASON}`}{/if}</td>
            <td class="m i2 wrap">{#if s.pid !== null}PID {s.pid}{/if}{#if s.started_at} · 가동 {uptime(s.started_at, now.ms)}{/if}{#if s.observed_at} · 관측 {age(s.observed_at, now.ms)} 전{/if}</td>
          </tr>
          {#if s.legacy_daemon_detected || s.legacy_autostart_detected || s.legacy_scan_incomplete || s.fault || s.blank_reason}
            <tr class="sub">
              <td colspan="3" class="wrap">{[s.legacy_daemon_detected ? 'legacy 데몬 감지' : null, s.legacy_autostart_detected ? 'legacy 자동 시작 감지' : null, s.legacy_scan_incomplete ? 'legacy 검사 불완전' : null, s.fault ? `결함 ${s.fault}` : null, s.blank_reason].filter(Boolean).join(' · ')}</td>
            </tr>
          {/if}
        {/each}
      </tbody>
    </table>
  </section>

  <section class="sec" aria-label="운영 명령">
    <h2 class="sh">운영 명령 <span class="mu">플랫폼</span></h2>
    <CommandBar scope="PLATFORM" owner="system-platform" />
  </section>
</div>

<section class="sec" aria-label="전략 패키지">
  <h2 class="sh">전략 패키지 <span class="mu">활성 {d.packages.members.filter((m) => m.runtime_state === 'ACTIVE').length}{#if d.packages.active_revision !== null} · 배포 세트 개정 {d.packages.active_revision}{/if}</span></h2>
  {#if d.packages.blank_reason}<p class="blank">{d.packages.blank_reason}</p>{/if}
  <div class="tw">
    <table class="t">
      <thead><tr><th>패키지</th><th>버전</th><th>핀</th><th>상태</th></tr></thead>
      <tbody>
        {#each d.packages.members as m (m.state_dir + m.strategy_id)}
          <tr>
            <td use:tip={m.strategy_id}>{say('strategy', m.strategy_id, m.strategy_id)}</td>
            <td class="m">{m.version ?? (d.packages.blank_reason ? '값 없음' : `값 없음 — ${NO_REASON}`)}</td>
            <td class="m mu" use:tip={`패키지 ${m.package_id}`}>{m.package_id.slice(0, 9)}</td>
            <td class={m.runtime_state === 'ACTIVE' ? 'ok' : ''}><Term domain="deploymentState" code={m.runtime_state} /></td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
</section>

<style>
  .tn {
    font-variant-numeric: tabular-nums;
  }
  .why {
    display: block;
    font-family: var(--f-sans);
    font-size: 12px;
    color: var(--ink3);
    white-space: normal;
  }
  .t tr.sub td {
    border-top: 0;
    padding-top: 0;
    font-size: 12px;
    color: var(--ink2);
  }
  .t tr.sub.crit td {
    color: var(--crit, var(--up));
  }
  .t td.ok {
    color: var(--ok);
  }
  .t td.warn {
    color: var(--warn);
  }
  .stage-wrap {
    overflow-x: auto;
  }
  .stage {
    position: relative;
    width: 1140px;
    height: 300px;
    margin: 4px 0 0;
  }
  .stage svg {
    position: absolute;
    inset: 0;
  }
  .wire {
    fill: none;
    stroke: var(--line2);
    stroke-width: 1.5;
  }
  .flow {
    fill: none;
    stroke: var(--live);
    stroke-width: 2.5;
    stroke-linecap: round;
    stroke-dasharray: 0.1 14;
    animation: sys-dash 1.1s linear infinite;
  }
  @keyframes sys-dash {
    to {
      stroke-dashoffset: -14.1;
    }
  }
  .node {
    position: absolute;
    width: 150px;
  }
  .node b {
    display: block;
    font-size: 14px;
    font-weight: 600;
  }
  .node span {
    display: block;
    font: 11px var(--f-mono);
    color: var(--ink3);
    white-space: nowrap;
  }
  .node::before {
    content: '';
    position: absolute;
    left: -12px;
    top: 7px;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ink);
  }
  .node.dead b,
  .node.unk b {
    color: var(--ink3);
  }
  .node.dead::before {
    background: var(--warn);
  }
  .node.unk::before {
    background: var(--line2);
  }
  .lmp {
    position: absolute;
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    white-space: nowrap;
  }
  .lmp .m {
    font-size: 11px;
    color: var(--ink3);
  }
  .lamp-list {
    display: none;
    margin: 0;
    padding: 0;
    list-style: none;
    grid-template-columns: 1fr 1fr;
    gap: 6px 12px;
    font-size: 12px;
  }
  .lamp-list li {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  @media (max-width: 760px) {
    .stage-wrap {
      display: none;
    }
    .lamp-list {
      display: grid;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .flow {
      animation: none;
    }
  }
</style>
