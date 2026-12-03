use crate::store::CorpusMemo;
use crate::text::nfc;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}]+").unwrap());
static CJK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{Hangul}\p{Han}\p{Hiragana}\p{Katakana}]").unwrap());

/// 넣은 순서를 지키는 집합(점수 합산 순서가 실행마다 같도록).
#[derive(Debug, Default, Clone)]
pub struct Grams {
    pub list: Vec<String>,
    set: HashSet<String>,
}

impl Grams {
    fn insert(&mut self, g: String) {
        if self.set.insert(g.clone()) {
            self.list.push(g);
        }
    }
    pub fn contains(&self, g: &str) -> bool {
        self.set.contains(g)
    }
    pub fn len(&self) -> usize {
        self.list.len()
    }
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

/// 글자 겹침 비교용 조각: 한글·한자는 두 글자씩, 영문·숫자는 낱말 단위.
pub fn grams(text: &str) -> Grams {
    let mut out = Grams::default();
    let s = nfc(text).to_lowercase();
    for m in TOKEN.find_iter(&s) {
        let tok = m.as_str();
        let cps: Vec<char> = tok.chars().collect();
        if CJK.is_match(tok) {
            for w in cps.windows(2) {
                out.insert(w.iter().collect());
            }
        } else if cps.len() >= 2 {
            out.insert(tok.to_string());
        }
    }
    out
}

pub const LEX_MIN: f64 = 0.06;

/// 임베딩이 없어도 쓸 수 있는 후보: 드문 글자 조각을 많이 공유할수록 높은 점수(TF-IDF 코사인).
pub fn lexical_scores(target: &str, corpus: &[CorpusMemo], min_score: f64) -> Vec<(i64, f64)> {
    let tg = grams(target);
    if tg.is_empty() || corpus.is_empty() {
        return vec![];
    }
    let docs: Vec<(i64, Grams)> = corpus.iter().map(|m| (m.id, grams(&m.body))).collect();
    let mut df: HashMap<&str, f64> = HashMap::new();
    for g in &tg.list {
        df.insert(g, 1.0);
    }
    for (_, d) in &docs {
        for g in &d.list {
            *df.entry(g).or_insert(0.0) += 1.0;
        }
    }
    let n = (docs.len() + 1) as f64;
    let w = |g: &str| {
        let idf = (1.0 + n / df.get(g).copied().unwrap_or(1.0)).ln();
        idf * idf
    };
    let t_norm = tg.list.iter().map(|g| w(g)).sum::<f64>().sqrt();
    let mut scored: Vec<(i64, f64)> = Vec::new();
    for (id, d) in &docs {
        let mut dot = 0.0;
        let mut d_norm = 0.0;
        for g in &d.list {
            let x = w(g);
            d_norm += x;
            if tg.contains(g) {
                dot += x;
            }
        }
        if dot == 0.0 {
            continue;
        }
        let score = dot / (t_norm * d_norm.sqrt());
        if score >= min_score {
            scored.push((*id, score));
        }
    }
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored
}

pub fn normalize_vec(v: &[f32]) -> Vec<f32> {
    let norm = v.iter().map(|&x| (x as f64) * (x as f64)).sum::<f64>().sqrt();
    let norm = if norm == 0.0 { 1.0 } else { norm };
    v.iter().map(|&x| (x as f64 / norm) as f32).collect()
}

/// 정규화된 벡터끼리의 코사인 유사도(높은 순).
pub fn cosine_all(vec: &[f32], rows: &[(i64, Vec<f32>)]) -> Vec<(i64, f64)> {
    let mut scored: Vec<(i64, f64)> = rows
        .iter()
        .filter(|(_, v)| v.len() == vec.len())
        .map(|(id, v)| (*id, vec.iter().zip(v).map(|(a, b)| (*a as f64) * (*b as f64)).sum()))
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RetrievalSignal {
    pub lex: Option<f64>,
    pub emb_rank: Option<usize>,
    pub emb_z: Option<f64>,
    /// 유사도 - 전체 유사도의 중앙값
    pub emb_gap: Option<f64>,
}

/// 모델이 "관련"이라고 해도 검색 근거가 약하면 추천하지 않는다.
/// 작은 모델은 후보를 억지로 잇는 경향이 있어, 글자 겹침이 있거나
/// 임베딩 유사도가 다른 메모들보다 뚜렷이 높은 후보만 받아들인다.
pub fn passes_gate(sig: Option<&RetrievalSignal>, embedded_count: usize) -> bool {
    let Some(sig) = sig else { return false };
    if sig.lex.is_some_and(|l| l >= LEX_MIN) {
        return true;
    }
    if let Some(rank) = sig.emb_rank {
        // 비교할 메모가 적으면 분포를 믿기 어렵다: 가장 가깝고 나머지보다 확실히 가까울 때만.
        if embedded_count < 5 {
            return rank == 1 && sig.emb_gap.unwrap_or(0.0) >= 0.12;
        }
        return rank <= 3 && sig.emb_z.unwrap_or(0.0) >= 1.0;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grams_split_cjk_into_pairs() {
        let g = grams("빈자리부터 Move it 2개");
        assert_eq!(g.list, vec!["빈자", "자리", "리부", "부터", "move", "it", "2개"]);
    }

    #[test]
    fn lexical_scores_prefer_shared_rare_pairs() {
        let corpus = vec![
            CorpusMemo { id: 1, body: "빈자리부터 이동 시작".into(), title: None, created_at: 0 },
            CorpusMemo { id: 2, body: "반도체열화상카메라 견적".into(), title: None, created_at: 0 },
        ];
        let s = lexical_scores("좌석 맞교환에 임시 빈자리를 사용", &corpus, LEX_MIN);
        assert_eq!(s.iter().map(|x| x.0).collect::<Vec<_>>(), vec![1]);
    }
}
