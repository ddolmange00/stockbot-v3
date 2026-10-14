/**
 * vitest 공통 준비 — 사유 사전(생성 JSON)을 바로 넣는다. 화면은 부팅 때 해시 이름 정적 자산으로 받지만(reasons.svelte.ts
 * `loadRegistry`) 시험에는 fetch 가 없고, 용어집 · 리포트 원인 시험이 사전을 읽는다.
 */
import doc from './generated/reasons.v1.json';
import { installRegistry } from './reasons.svelte';

installRegistry(doc);
