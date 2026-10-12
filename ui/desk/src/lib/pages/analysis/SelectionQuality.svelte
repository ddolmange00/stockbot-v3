<script lang="ts">
  /**
   * 재무 탭의 §3-2a 선정 품질 축 — 서버 `selection_quality`(생산자 screen-inputs `scrin_select` 최신 실행) 그대로. 규칙 판정·
   * 백분위·모집단 탈락 조건·MISSING 사유·재무 범위는 전부 서버 값이고, 화면은 표기만 한다(점수·순위·판정을 만들지 않음).
   * 가중 0 관측 태그 — 러너 후보 태그로 기록돼 tag edge 가 재는 중이며 선정·진입·사이징에 쓰이지 않는다.
   */
  import { NO_REASON } from '../../blank';
  import type { SelectionQuality } from '../../data/selectionQuality';
  import { say } from '../../glossary';
  import Blank from '../../widgets/state/Blank.svelte';
  import Section from '../auto/Section.svelte';
  import SourceNote from './SourceNote.svelte';
  import { kstShort, moneyText, numberText } from './view';

  let { block }: { block: SelectionQuality | null } = $props();

  const RULE_LABEL = {
    rule_a_trend_cash: 'ⓐ 고가 근접 + 추세 템플릿 + 현금 품질',
    rule_b_high_value: 'ⓑ 고가 근접 + 이익수익률',
  } as const;

  const pct = (v: number | null, digits = 1) => (v === null ? '—' : `${(v * 100).toFixed(digits)}%`);
  const flag = (v: number | null) => (v === 1 ? '충족' : v === 0 ? '미충족' : numberText(v));
  const verdictText = (v: boolean | null, reason: string | null, code: number | null) =>
    v === true
      ? '상위 10% 안'
      : v === false
        ? '상위 10% 밖'
        : `판정 불가 · ${say('selectMissing', reason, '사유 없음')}${reason === 'unlisted_reason_code' && code !== null ? ` ${code}` : ''}`;
</script>

<Section id="fin-select" title="선정 품질 축" observe={block?.kind === 'facts' ? block.authority : null}>
  {#if block === null}
    <Blank reason="현재 서버 판본이 선정 품질 축을 제공하지 않습니다" compact />
  {:else if block.kind === 'blank'}
    <Blank reason={block.blankReason} compact />
  {:else}
    <p class="dim">판정 세션 {block.session ?? '—'}</p>
    {#if block.stale === true}
      <p class="stale">지난 판정 — 판정 세션 {block.session ?? '—'} ≠ 지금 기준 세션 {block.asOfSession ?? '—'} · 러너는 이 판정을 판정 없음으로 읽음</p>
    {:else if block.asOfSessionBlankReason}
      <p class="dim">기준 세션 미확인 — {block.asOfSessionBlankReason}</p>
    {/if}
    <dl class="read">
      {#each block.rules as r (r.id)}
        <div>
          <dt>{RULE_LABEL[r.id]}</dt>
          <dd class:hit={r.verdict === true} class:unseen={r.verdict === null}>
            {verdictText(r.verdict, r.missingReason, r.missingReasonCode)}{#if r.pctile !== null}<span class="tnum dim"> · 백분위 {pct(r.pctile)}</span>{/if}
          </dd>
        </div>
      {/each}
      <div>
        <dt>모집단</dt>
        <dd class:unseen={block.eligible !== true}>
          {block.eligible === true ? '포함' : block.eligible === false ? '제외' : '—'}{#if block.ineligible?.length}<span class="dim">
              · {block.ineligible.map((c) => say('selectIneligible', c, c)).join(' · ')}</span
            >{/if}
        </dd>
      </div>
    </dl>
    <dl class="read factors">
      <div><dt>52주 고가 대비 종가</dt><dd class="tnum">{pct(block.factors.near_high)}</dd></div>
      <div><dt>추세 템플릿</dt><dd>{flag(block.factors.trend_tpl)}</dd></div>
      <div><dt>현금 품질(영업현금흐름·영업이익 양수)</dt><dd>{flag(block.factors.cash_quality)}</dd></div>
      <div><dt>이익수익률(EPS/종가)</dt><dd class="tnum">{pct(block.factors.earn_yield, 2)}</dd></div>
      <div><dt>20일 평균 거래대금(연구 정의)</dt><dd class="tnum">{moneyText(block.factors.adv20_research, 'KRW')}</dd></div>
      <div>
        <dt>재무 기준</dt>
        <dd>{block.fundFiscalYear === null ? '공개된 연간 재무 없음' : `${block.fundFiscalYear} 사업연도 · ${say('selectScope', block.fundScope, block.fundScope ?? `범위 — ${NO_REASON}`)}`}</dd>
      </div>
    </dl>
    <p class="legend">
      <SourceNote
        lines={[
          'screen-inputs scrin_select',
          `판본 ${block.featureVersion}`,
          block.cutoffAt ? `기준 ${kstShort(block.cutoffAt)}` : null,
          block.producedAt ? `생산 ${kstShort(block.producedAt)}` : null,
          block.knowableAt ? `러너 판독 ${kstShort(block.knowableAt)}부터` : null,
          '백분위 = 규칙 점수 내림차순(낮을수록 좋음)',
        ]}
      />
    </p>
  {/if}
</Section>

<style>
  .read {
    display: grid;
  }

  .read div {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
  }

  .factors {
    margin-top: 10px;
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  dd {
    font-size: var(--fs-14);
    color: var(--ink2);
    text-align: right;
  }

  dd.hit {
    color: var(--ink);
  }

  .unseen {
    color: var(--ink3);
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .stale {
    margin: 2px 0 4px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .legend {
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
