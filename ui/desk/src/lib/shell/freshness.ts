/**
 * 데이터 신선도(§4.4) — 최신 · 기준 초과 · 연결 끊김/연결 중. 색만으로 구별하지 않도록 상태마다 모양(shape)과 짧은 글자(mark)를 준다.
 * "기준 초과"는 백엔드 판정(surface_snapshot.status ≠ LIVE, §14 어휘)만 쓴다. UI 가 나이 임계값을 정하지 않는다.
 * 변경 스트림(/ws/v1)이 붙어 있지 않으면(연결 전·끊김·재연결 중) "최신"으로 치지 않는다 — 변경 알림 없이는 화면이 조용히 낡는다.
 */
import { reasonText } from '../blank';
import { say } from '../glossary';
import { snapshotLive, type SafetyEnvelope } from '../data/contracts';
import { describeError, type TopicState, type WsState } from '../data/protocol';

export type Freshness = 'unknown' | 'live' | 'stale' | 'offline';

export interface FreshnessView {
  status: Freshness;
  label: string;
  /** 접은 레일에서 점 대신 보이는 한 글자(색 없이도 구별). */
  mark: string;
  asOf: string | null;
  detail: string;
}

const MARK: Record<Freshness, string> = { unknown: '?', live: '●', stale: '▲', offline: '×' };

function view(status: Freshness, label: string, asOf: string | null, detail: string): FreshnessView {
  return { status, label, mark: MARK[status], asOf, detail };
}

export function freshness(safety: TopicState<SafetyEnvelope>, ws: WsState): FreshnessView {
  const snap = safety.env?.data.surface_snapshot ?? null;
  const asOf = snap?.as_of ?? null;
  const wsText =
    ws.status === 'open' && ws.helloAt !== null
      ? '스트림 연결됨'
      : ws.status === 'disabled'
        ? (ws.reason ?? '스트림 비활성')
        : ws.status === 'closed'
          ? `스트림 끊김 — ${ws.reason ?? '사유 없음'}`
          : '스트림 연결 중';
  if (safety.kind === 'error') {
    return view('offline', '연결 끊김', asOf, `안전 조회 실패 — ${describeError(safety.error)} · ${wsText}`);
  }
  if (!safety.env) return view('unknown', '확인 중', null, wsText);
  if (ws.status === 'closed') return view('offline', '연결 끊김', asOf, wsText);
  if (ws.status !== 'disabled' && ws.downSince !== null) return view('offline', '스트림 연결 중', asOf, wsText);
  if (snap === null) {
    return view('stale', '스냅샷 정보 없음', null, `${reasonText(safety.env.data.blank_reason)} · ${wsText}`);
  }
  if (!snapshotLive(snap)) {
    return view('stale', `기준 초과 · ${say('status', snap.status, '상태 값 없음')}`, asOf, `${snap.blank_reason ?? '표면 스냅샷 상태가 LIVE 가 아님'} · ${wsText}`);
  }
  return view('live', '최신', asOf, `표면 스냅샷 LIVE · ${wsText}`);
}
