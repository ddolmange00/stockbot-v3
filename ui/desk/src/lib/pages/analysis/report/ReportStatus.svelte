<script lang="ts">
  /**
   * 투자 요약 맨 위 리포트 상태 한 줄(plan/impl/COMPANY-REPORT.md §6 "진행 중이면 단계·대기 순번, 실패면 failure.code 문장, 오늘
   * 예산 줄") — 'LLM 의견 · 매매 판단 아님'을 한 번 말하고, 서버 값만 문장으로 옮긴다:
   * - 리포트 있음: "작성 MM.DD HH:mm · 모델 · 검사 n/m 통과"(툴팁 = 자료 기준 시각·비용·토큰), 갱신 가능이면 "작성 뒤 새 공시 n건 —
   *   갱신 가능"(툴팁 = 공시 목록) + [갱신].
   * - 대기·진행 중: 단계와 대기 순번(경과 시간), 작성기가 응답 없으면 그 원인.
   * - 실패·만료(지금 리포트보다 나중 요청): 원인 문장 + [다시]. 이 화면의 요청이 거절되면 서버 문장 그대로 + [다시].
   * - 리포트 없음: 막는 까닭(요청 불가 · 작성기 꺼짐 · 엔진 키 · 예산)이 있으면 단추 대신 그 원인(작성기는 [다시 확인], 엔진은 키를 넣은
   *   뒤 [다시 시도] — 워커가 요청 때에만 키를 다시 확인한다), 없으면 [리포트 받기] + 오늘 남은 예산.
   * - 어휘 밖 값·형식 결함이 있으면 개수를 흐리게(툴팁 = 경로·원문).
   */
  import { NO_REASON } from '../../../blank';
  import { desk } from '../../../data/client.svelte';
  import { activeRequest, failedRequest, reportBlocker } from '../../../data/companyReport';
  import { kstHm } from '../../../format';
  import { causeView, reportSay, reportText } from '../../../glossary-report';
  import { tip } from '../../../shell/tooltip.svelte';
  import LoadingNote from '../../../widgets/state/LoadingNote.svelte';
  import type { ReportTracker } from './report.svelte';

  let { tracker }: { tracker: ReportTracker } = $props();

  const d = $derived(tracker.data);
  const rep = $derived(d?.report ?? null);
  const active = $derived(activeRequest(d));
  const failed = $derived(failedRequest(d));
  const blocker = $derived(d ? reportBlocker(d) : null);
  const blockerView = $derived(blocker ? causeView(blocker.reason) : null);
  /** 리포트가 없을 때의 서버 사유 — `REPORT_NONE` 은 단추가 말하고, 요청 불가 사유는 막는 까닭 줄이 말하므로 따로 적지 않는다. */
  const noneReason = $derived(
    d && d.requestable && !rep && d.blank_reason && !d.blank_reason.startsWith('REPORT_NONE') ? causeView(d.blank_reason) : null,
  );
  const canAsk = $derived(d !== null && blocker === null && active === null && !tracker.busy);
  /** 막는 까닭 줄을 보일 때 — 리포트가 없거나, 갱신이 필요하거나, 실패를 다시 하려 할 때(최신 리포트가 있으면 소음이다). */
  const showBlocker = $derived(
    blocker !== null && active === null && (!rep || rep.refresh.status === 'REFRESHABLE' || failed !== null || tracker.postError !== null),
  );
  /** 실패 줄이 이미 같은 원인을 말하면 막는 까닭은 단추만 남긴다. */
  const blockerSaid = $derived(
    blocker !== null && typeof blocker.reason !== 'string' && failed?.failure?.code === blocker.reason.code,
  );

  const ms = (iso: string | null): number | null => {
    if (iso === null) return null;
    const v = Date.parse(iso);
    return Number.isFinite(v) ? v : null;
  };

  const usd = (v: number) => `$${v.toFixed(2)}`;

  /** "작성 MM.DD HH:mm · 모델 · 검사 n/m 통과". `kstHm(…, 0)` = 늘 날짜까지. */
  const written = $derived.by(() => {
    if (!rep) return null;
    const model = reportSay('model', rep.model);
    const c = rep.check;
    return `작성 ${kstHm(rep.created_at, 0)} · ${model.text} · 검사 ${c.passed}/${c.sentences} 통과${c.failed > 0 ? ` · 검증 실패 ${c.failed}` : ''}`;
  });

  const writtenTip = $derived.by(() => {
    if (!rep || !d) return null;
    const u = rep.usage;
    const parts = [
      `자료 기준 ${kstHm(rep.as_of, 0)}`,
      `비용 ${usd(u.cost_usd)} · 호출 ${u.calls}회${u.fallback_calls > 0 ? `(대체 모델 ${u.fallback_calls}회)` : ''}`,
      `입력 ${u.input_tokens.toLocaleString('ko-KR')} · 출력 ${u.output_tokens.toLocaleString('ko-KR')} · 캐시 읽기 ${u.cache_read_input_tokens.toLocaleString('ko-KR')} 토큰`,
      rep.check.rewritten > 0 ? `고쳐 쓴 문장 ${rep.check.rewritten}` : null,
      ...u.cost_notes,
      d.request?.state === 'DONE' && d.request.reused ? '마지막 요청은 같은 자료라 이 리포트를 다시 씀(엔진 호출 없음)' : null,
      d.revisions.length > 1 ? `지난 판 ${d.revisions.length - 1}개` : null,
    ];
    return parts.filter((p): p is string => typeof p === 'string' && p.length > 0).join(' · ');
  });

  /** 갱신 사유 툴팁 — "10.13 실적 공시 〈제목〉" 줄들(날짜만 온 공시는 날짜만). */
  const refreshTip = $derived.by(() => {
    if (!rep || rep.refresh.reasons.length === 0) return null;
    return rep.refresh.reasons
      .map((r) => {
        const at = /T\d{2}:\d{2}/.test(r.available_at) && ms(r.available_at) !== null ? kstHm(r.available_at, 0) : `${r.available_at.slice(5, 7)}.${r.available_at.slice(8, 10)}`;
        return `${at} ${reportText('refreshKind', r.kind)} ${r.title}`;
      })
      .join(' · ');
  });

  const progress = $derived.by(() => {
    if (!active || !d) return null;
    const stage = reportSay('state', active.state);
    const verb =
      active.state === 'QUEUED'
        ? active.queue_position !== null
          ? `리포트 대기 ${active.queue_position}번째`
          : '리포트 대기 중 — 서버가 순번을 보내지 않음'
        : `리포트 ${stage.text}`;
    return {
      verb,
      since: ms(active.stage_started_at ?? active.started_at ?? active.requested_at),
      note: d.worker.silent && d.worker.blank_reason ? causeView(d.worker.blank_reason) : null,
    };
  });

  const failure = $derived.by(() => {
    if (tracker.postError) {
      const e = tracker.postError;
      const t = reportSay('cause', e.code);
      return { text: `리포트 요청 거절 — ${e.message}`, tip: t.known ? `${t.text} · 원 코드 ${e.code}` : `원 코드 ${e.code}` };
    }
    if (!failed) return null;
    const why = failed.failure
      ? causeView(failed.failure)
      : { text: NO_REASON, tip: `요청 상태 ${reportSay('state', failed.state).text} — 서버가 실패 원인을 보내지 않음` };
    const at = failed.completed_at ?? failed.requested_at;
    return { text: `리포트 작성 실패 — ${why.text}`, tip: `${kstHm(at, 0)} · ${why.tip}` };
  });

  /** 돈이 드는 단추([리포트 받기] · [갱신] · [다시])가 보이나 — 그때만 오늘 예산 줄을 붙인다. */
  const spendButton = $derived(
    canAsk && (!rep ? true : rep.refresh.status === 'REFRESHABLE' || failure !== null),
  );

  const budget = $derived.by(() => {
    if (!d) return null;
    const b = d.budget;
    const tipText = [b.cap_usd !== null ? `상한 ${usd(b.cap_usd)}` : null, `사용 ${usd(b.spent_usd)}`, `${b.day_kst} KST`, b.price_revision ? `단가표 ${b.price_revision}` : null]
      .filter((p): p is string => p !== null)
      .join(' · ');
    if (b.remaining_usd === null) return { text: `오늘 예산 상한이 아직 오지 않음 — 작성기가 설정을 알리기 전 · ${b.calls_today}회 사용`, tip: tipText };
    return { text: `오늘 남은 예산 ${usd(b.remaining_usd)} · ${b.calls_today}회 사용`, tip: tipText };
  });

  const flags = $derived.by(() => {
    if (!d || (d.unknown_codes.length === 0 && d.defects.length === 0)) return null;
    const lines = [
      ...d.unknown_codes.slice(0, 6).map((u) => `${u.path} = ${u.code}`),
      ...d.defects.slice(0, 6).map((x) => `${x.id ?? `${x.list}[${x.index}]`} — ${x.reason}`),
    ];
    const text = [d.defects.length > 0 ? `형식 결함 ${d.defects.length}건` : null, d.unknown_codes.length > 0 ? `어휘 밖 값 ${d.unknown_codes.length}건` : null]
      .filter((p): p is string => p !== null)
      .join(' · ');
    return { text, tip: lines.join(' · ') };
  });
</script>

<div class="rs" role="status">
  <span class="llm">LLM 의견 · 매매 판단 아님</span>

  {#if !d}
    {#if desk.fixture}
      <span class="dim">예제 화면 — 리포트를 묻지 않음</span>
    {:else if tracker.error}
      <span class="line" use:tip={`원 코드 ${tracker.error.code}`}>리포트 상태를 받지 못함 — {tracker.error.message}</span>
      <button type="button" class="act" onclick={() => tracker.refresh()} disabled={tracker.pending}>다시 시도</button>
    {:else}
      <LoadingNote verb="리포트 상태 묻는 중" since={tracker.since} />
    {/if}
  {:else}
    {#if rep && written}
      <span class="line tnum" use:tip={writtenTip}>{written}</span>
      {#if rep.refresh.status === 'REFRESHABLE'}
        <span class="line" use:tip={refreshTip}>작성 뒤 새 공시 {rep.refresh.reasons.length}건 — 갱신 가능</span>
        {#if canAsk}<button type="button" class="act" onclick={() => tracker.ask()} use:tip={'같은 자료면 다시 쓰지 않고 지난 리포트를 다시 씀'}>갱신</button>{/if}
      {:else if rep.refresh.status !== 'CURRENT'}
        <span class="line unknown" use:tip={`용어집에 아직 없는 갱신 상태 — 생산자 원문 ${rep.refresh.status}`}>{rep.refresh.status}</span>
      {/if}
    {/if}

    {#if progress}
      <LoadingNote verb={progress.verb} since={progress.since} always />
      {#if progress.note}<span class="line warn" use:tip={progress.note.tip}>{progress.note.text}</span>{/if}
    {/if}

    {#if failure}
      <span class="line warn" use:tip={failure.tip}>{failure.text}</span>
      {#if blocker === null && active === null}
        <button type="button" class="act" onclick={() => tracker.ask()} disabled={tracker.busy}>다시</button>
      {/if}
    {/if}

    {#if !rep && !progress && noneReason}
      <span class="line" class:unknown={!noneReason.known} use:tip={noneReason.tip}>{noneReason.text}</span>
    {/if}

    {#if showBlocker && blocker && blockerView}
      {#if !blockerSaid}<span class="line warn" class:unknown={!blockerView.known} use:tip={blockerView.tip}>{blockerView.text}</span>{/if}
      {#if blocker.action === 'recheck'}
        <button type="button" class="act" onclick={() => tracker.refresh()} disabled={tracker.pending}>다시 확인</button>
      {:else if blocker.action === 'ask'}
        <button type="button" class="act" onclick={() => tracker.ask()} disabled={tracker.busy} use:tip={'키를 넣었으면 — 작성기가 요청을 받을 때 키를 다시 확인함'}>다시 시도</button>
      {/if}
    {:else if !rep && !progress && !failure}
      <button type="button" class="act primary" onclick={() => tracker.ask()} disabled={!canAsk}>리포트 받기</button>
    {/if}

    {#if budget && spendButton}
      <span class="dim tnum" use:tip={budget.tip}>{budget.text}</span>
    {/if}

    {#if tracker.error}
      <!-- 직전 값은 그대로 두고, 다시 묻기가 실패한 것을 말한다(진행 중이면 트래커가 백오프로 계속 묻는다). -->
      <span class="dim" use:tip={`원 코드 ${tracker.error.code}`}>상태를 다시 받지 못함 — {tracker.error.message}</span>
    {/if}

    {#if flags}<span class="dim" use:tip={flags.tip}>{flags.text}</span>{/if}
  {/if}
</div>

<style>
  .rs {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    min-width: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .llm {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .line {
    overflow-wrap: anywhere;
  }

  .warn {
    color: var(--ink);
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .unknown {
    font-family: var(--f-mono);
    font-size: 0.92em;
  }

  .act {
    padding: 0 6px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .act:hover:not(:disabled) {
    border-color: var(--ink3);
  }

  .act:disabled {
    color: var(--ink3);
  }

  .primary {
    font-weight: 600;
  }
</style>
