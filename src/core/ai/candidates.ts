import type { CorpusMemo } from '../store.ts';

const CJK = /[\p{Script=Hangul}\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/u;

/** 글자 겹침 비교용 조각: 한글·한자는 두 글자씩, 영문·숫자는 낱말 단위. */
export function grams(text: string): Set<string> {
  const out = new Set<string>();
  const s = text.normalize('NFC').toLowerCase();
  for (const m of s.matchAll(/[\p{L}\p{N}]+/gu)) {
    const tok = m[0];
    const cps = [...tok];
    if (CJK.test(tok)) {
      for (let i = 0; i + 1 < cps.length; i++) out.add(cps[i] + cps[i + 1]);
    } else if (cps.length >= 2) {
      out.add(tok);
    }
  }
  return out;
}

/**
 * 임베딩이 없어도 쓸 수 있는 후보: 드문 글자 조각을 많이 공유할수록 높은 점수(TF-IDF 코사인).
 */
export function lexicalScores(target: string, corpus: CorpusMemo[], minScore = 0.06): { id: number; score: number }[] {
  const tg = grams(target);
  if (!tg.size || !corpus.length) return [];
  const docs = corpus.map((m) => ({ id: m.id, g: grams(m.body) }));
  const df = new Map<string, number>();
  for (const g of tg) df.set(g, 1);
  for (const d of docs) for (const g of d.g) df.set(g, (df.get(g) ?? 0) + 1);
  const n = docs.length + 1;
  const w = (g: string) => {
    const idf = Math.log(1 + n / (df.get(g) ?? 1));
    return idf * idf;
  };
  let tNorm = 0;
  for (const g of tg) tNorm += w(g);
  tNorm = Math.sqrt(tNorm);
  const scored: { id: number; score: number }[] = [];
  for (const d of docs) {
    let dot = 0;
    let dNorm = 0;
    for (const g of d.g) {
      const x = w(g);
      dNorm += x;
      if (tg.has(g)) dot += x;
    }
    if (!dot) continue;
    const score = dot / (tNorm * Math.sqrt(dNorm));
    if (score >= minScore) scored.push({ id: d.id, score });
  }
  return scored.sort((a, b) => b.score - a.score);
}

export function lexicalCandidates(target: string, corpus: CorpusMemo[], k = 4, minScore = 0.06) {
  return lexicalScores(target, corpus, minScore).slice(0, k);
}

export function normalizeVec(v: number[] | Float32Array): Float32Array {
  const out = Float32Array.from(v);
  let norm = 0;
  for (const x of out) norm += x * x;
  norm = Math.sqrt(norm) || 1;
  for (let i = 0; i < out.length; i++) out[i] /= norm;
  return out;
}

/** 정규화된 벡터끼리의 코사인 유사도(높은 순). */
export function cosineAll(vec: Float32Array, rows: { memoId: number; vec: Float32Array }[]): { id: number; score: number }[] {
  const scored: { id: number; score: number }[] = [];
  for (const r of rows) {
    if (r.vec.length !== vec.length) continue;
    let dot = 0;
    for (let i = 0; i < vec.length; i++) dot += vec[i] * r.vec[i];
    scored.push({ id: r.memoId, score: dot });
  }
  return scored.sort((a, b) => b.score - a.score);
}

export interface RetrievalSignal {
  lex?: number;
  embRank?: number;
  embZ?: number;
  /** 유사도 - 전체 유사도의 중앙값 */
  embGap?: number;
}

/**
 * 모델이 "관련"이라고 해도 검색 근거가 약하면 추천하지 않는다.
 * 작은 모델은 후보를 억지로 잇는 경향이 있어, 글자 겹침이 있거나
 * 임베딩 유사도가 다른 메모들보다 뚜렷이 높은 후보만 받아들인다.
 */
export function passesGate(sig: RetrievalSignal | undefined, embeddedCount: number): boolean {
  if (!sig) return false;
  if (sig.lex != null && sig.lex >= 0.06) return true;
  if (sig.embRank != null) {
    // 비교할 메모가 적으면 분포를 믿기 어렵다: 가장 가깝고 나머지보다 확실히 가까울 때만.
    if (embeddedCount < 5) return sig.embRank === 1 && (sig.embGap ?? 0) >= 0.12;
    return sig.embRank <= 3 && (sig.embZ ?? 0) >= 1.0;
  }
  return false;
}
