//! 记忆检索的纯函数：余弦、关键词重叠、衰减、门槛和 MMR。
//!
//! 打分规则移植自 KiroCrew <https://github.com/kirodotdev/KiroCrew> @06b10fdac486116b50dc659533d8f291f7b12937，
//! `src/kiro_crew/vector_memory_runtime/episodic_search.py`、`text_scoring.py`、
//! `vector_memory.py` 的 `recall_score`。Copyright Amazon.com, Inc. or its affiliates.
//! Licensed under the Apache License 2.0; see `licenses/kirocrew-LICENSE.txt`.
//!
//! Changes: translated to Rust; no numpy/faiss, so the vector scan is a plain loop;
//! embedding queries are not re-embedded per row.

use std::collections::BTreeSet;

use regex::Regex;
use std::sync::OnceLock;

/// 短于或等于这个长度的情景用严格门槛；更长的放宽。
pub const EPISODIC_LONG_TEXT_CHARS: usize = 300;
/// 原始 cosine 的准入线（未使用查询指令）。
pub const EPISODIC_RELEVANCE_THRESHOLD: f64 = 0.55;
pub const EPISODIC_LONG_TEXT_THRESHOLD: f64 = 0.42;
/// 查询带指令时的准入线。
pub const EPISODIC_INSTRUCTED_RELEVANCE_THRESHOLD: f64 = 0.515;
pub const EPISODIC_INSTRUCTED_LONG_TEXT_THRESHOLD: f64 = 0.375;
/// 语义混合打分权重。
pub const SEMANTIC_VECTOR_WEIGHT: f64 = 0.6;
pub const SEMANTIC_KEYWORD_WEIGHT: f64 = 0.4;
/// 情景衰减率（每天）。
pub const DECAY_RATE: f64 = 0.03;
/// MMR 的相关性与多样性折中。
pub const MMR_LAMBDA: f64 = 0.6;
/// MMR 候选池上限。
pub const MMR_MAX_POOL: usize = 1000;

/// 两个等长向量的余弦相似度；长度不等时返回 0。
pub fn cosine(a: &[f32], b: &[f32]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0f64;
    let mut norm_a = 0.0f64;
    let mut norm_b = 0.0f64;
    for (x, y) in a.iter().zip(b.iter()) {
        let x = f64::from(*x);
        let y = f64::from(*y);
        dot += x * y;
        norm_a += x * x;
        norm_b += y * y;
    }
    if norm_a == 0.0 || norm_b == 0.0 {
        return 0.0;
    }
    dot / (norm_a.sqrt() * norm_b.sqrt())
}

/// KiroCrew 的 `recall_score`：cosine ×（0.7 + 0.3·importance）× exp(-0.03·days)。
pub fn recall_score(cosine: f64, importance: f64, days_old: f64) -> f64 {
    cosine * (0.7 + 0.3 * importance) * (-DECAY_RATE * days_old.max(0.0)).exp()
}

/// 情景记忆的原始 cosine 准入门槛。
pub fn episodic_threshold(text: &str, instructed: bool) -> f64 {
    let long = text.chars().count() > EPISODIC_LONG_TEXT_CHARS;
    if instructed {
        if long {
            EPISODIC_INSTRUCTED_LONG_TEXT_THRESHOLD
        } else {
            EPISODIC_INSTRUCTED_RELEVANCE_THRESHOLD
        }
    } else if long {
        EPISODIC_LONG_TEXT_THRESHOLD
    } else {
        EPISODIC_RELEVANCE_THRESHOLD
    }
}

/// 关键词原始命中数归一化到 [0, 1]。
pub fn keyword_score(raw_overlap: usize) -> f64 {
    if raw_overlap == 0 {
        0.0
    } else {
        (raw_overlap as f64 / 10.0).min(1.0)
    }
}

/// KiroCrew 的 `_hybrid_score`：没有查询向量时退回纯关键词。
pub fn hybrid_score(keyword: f64, vector: f64, query_has_vector: bool) -> f64 {
    if vector > 0.0 || query_has_vector {
        SEMANTIC_VECTOR_WEIGHT * vector + SEMANTIC_KEYWORD_WEIGHT * keyword
    } else {
        keyword
    }
}

fn word_regex() -> &'static Regex {
    static WORDS: OnceLock<Regex> = OnceLock::new();
    WORDS.get_or_init(|| Regex::new(r"\w+").expect("valid word regex"))
}

/// 小写化后按 `\w+` 取词（MMR 的 Jaccard 用，和 KiroCrew `_tokenize` 一致）。
pub fn tokenize(text: &str) -> BTreeSet<String> {
    let lowered = text.to_lowercase();
    word_regex()
        .find_iter(&lowered)
        .map(|m| m.as_str().to_string())
        .collect()
}

/// Jaccard 相似度。
pub fn jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let intersection = a.intersection(b).count();
    let union = a.union(b).count();
    intersection as f64 / union as f64
}

/// 语义行的关键词侧：键里的 `_` 和 `.` 当词边界，和 KiroCrew `_semantic_key_words` 一致。
pub fn semantic_key_words(key: &str) -> BTreeSet<String> {
    // The key is treated as a label; digits/letters in each segment count.
    let label = key.replace(['_', '.'], " ");
    // Reuse the same regex tokenizer; KiroCrew stems here. We only lowercase and split.
    let lowered = label.to_lowercase();
    word_regex()
        .find_iter(&lowered)
        .map(|m| m.as_str().to_string())
        .collect()
}

/// 语义行的混合得分：键命中计 3、值命中计 1，除以 10 归一化，再与向量按 0.6/0.4 混合。
pub fn semantic_row_score(
    query_words: &BTreeSet<String>,
    key_words: &BTreeSet<String>,
    value_words: &BTreeSet<String>,
    cosine: f64,
    query_has_vector: bool,
) -> f64 {
    let key_hits = query_words.intersection(key_words).count();
    let value_hits = query_words.intersection(value_words).count();
    let keyword = keyword_score(3 * key_hits + value_hits);
    hybrid_score(keyword, cosine, query_has_vector)
}

/// 最大边际相关（MMR）重排：在相关性和多样性之间折中。
///
/// `score` 是已按衰减算好的分数，`text` 是参与 Jaccard 的文本。和 KiroCrew 一样，
/// 分数先除以最大值归一化（最大值不为正时除以 1.0，保持自然顺序）。
pub fn mmr_rerank<T>(
    candidates: Vec<T>,
    limit: usize,
    lam: f64,
    score: impl Fn(&T) -> f64,
    text: impl Fn(&T) -> &str,
) -> Vec<T> {
    if limit == 0 {
        return Vec::new();
    }
    let mut candidates = candidates;
    if candidates.len() <= 1 {
        candidates.truncate(limit);
        return candidates;
    }
    if candidates.len() > MMR_MAX_POOL {
        candidates.sort_by(|a, b| {
            score(b)
                .partial_cmp(&score(a))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        candidates.truncate(MMR_MAX_POOL);
    }
    let n = candidates.len();
    let max_score = candidates
        .iter()
        .map(&score)
        .fold(f64::NEG_INFINITY, f64::max);
    let scale = if max_score <= 0.0 { 1.0 } else { max_score };
    let relevance: Vec<f64> = candidates
        .iter()
        .map(|c| lam * (score(c) / scale))
        .collect();
    let texts: Vec<String> = candidates.iter().map(|c| text(c).to_string()).collect();
    let mut slots: Vec<Option<T>> = candidates.into_iter().map(Some).collect();
    let mut tokens: Vec<Option<BTreeSet<String>>> = vec![None; n];
    let mut max_sim = vec![0.0f64; n];
    let mut covered = vec![0usize; n];
    let mut chosen = vec![false; n];
    let mut selected = Vec::with_capacity(limit.min(n));
    for _ in 0..limit.min(n) {
        let mut best: Option<usize> = None;
        let mut best_mmr = f64::NEG_INFINITY;
        for idx in 0..n {
            if chosen[idx] {
                continue;
            }
            if covered[idx] < selected.len() {
                // Lazily tokenize every candidate that is actually scanned.
                let own = mmr_tokens(&mut tokens, &texts, idx);
                let mut sim = max_sim[idx];
                for &picked in &selected[covered[idx]..] {
                    let other = mmr_tokens(&mut tokens, &texts, picked);
                    let pair = jaccard(&own, &other);
                    if pair > sim {
                        sim = pair;
                    }
                }
                max_sim[idx] = sim;
                covered[idx] = selected.len();
            }
            let mmr = relevance[idx] - (1.0 - lam) * max_sim[idx];
            if mmr > best_mmr || (mmr == best_mmr && best.is_some_and(|best| idx < best)) {
                best_mmr = mmr;
                best = Some(idx);
            }
        }
        let Some(best) = best else {
            break;
        };
        selected.push(best);
        chosen[best] = true;
    }
    // `selected` holds indices in pick order; take each chosen candidate out of its slot.
    selected
        .into_iter()
        .map(|index| {
            slots[index]
                .take()
                .expect("a candidate is picked at most once")
        })
        .collect()
}

fn mmr_tokens(
    tokens: &mut [Option<BTreeSet<String>>],
    texts: &[String],
    index: usize,
) -> BTreeSet<String> {
    tokens[index]
        .get_or_insert_with(|| tokenize(texts[index].as_str()))
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_handles_parallel_and_mismatched_vectors() {
        assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-9);
        assert!(cosine(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-9);
        assert_eq!(cosine(&[1.0], &[1.0, 2.0]), 0.0);
        assert_eq!(cosine(&[], &[]), 0.0);
    }

    #[test]
    fn recall_score_applies_importance_and_decay() {
        let fresh = recall_score(1.0, 1.0, 0.0);
        assert!((fresh - 1.0).abs() < 1e-9);
        let half = recall_score(1.0, 0.5, 0.0);
        assert!((half - 0.85).abs() < 1e-9);
        let old = recall_score(1.0, 0.5, 100.0);
        assert!(old < half);
        assert!((old - 0.85 * (-3.0f64).exp()).abs() < 1e-9);
    }

    #[test]
    fn thresholds_switch_on_length_and_instruction() {
        let short = "a short text";
        let long = "x".repeat(EPISODIC_LONG_TEXT_CHARS + 1);
        assert_eq!(episodic_threshold(short, false), 0.55);
        assert_eq!(episodic_threshold(&long, false), 0.42);
        assert_eq!(episodic_threshold(short, true), 0.515);
        assert_eq!(episodic_threshold(&long, true), 0.375);
    }

    #[test]
    fn semantic_score_weights_key_over_value() {
        let query: BTreeSet<String> = ["alpha", "beta"].into_iter().map(str::to_string).collect();
        let key: BTreeSet<String> = ["alpha"].into_iter().map(str::to_string).collect();
        let value: BTreeSet<String> = ["beta"].into_iter().map(str::to_string).collect();
        // key hit 3 + value hit 1 = 4 / 10 = 0.4; no query vector so keyword only.
        let score = semantic_row_score(&query, &key, &value, 0.0, false);
        assert!((score - 0.4).abs() < 1e-9);
    }

    #[test]
    fn hybrid_falls_back_to_keyword_without_query_vector() {
        assert!((hybrid_score(0.4, 0.0, false) - 0.4).abs() < 1e-9);
        assert!((hybrid_score(0.4, 0.5, true) - 0.46).abs() < 1e-9);
    }

    #[test]
    fn jaccard_and_mmr_favor_diverse_results() {
        let a: BTreeSet<String> = ["x", "y"].into_iter().map(str::to_string).collect();
        let b: BTreeSet<String> = ["x", "y"].into_iter().map(str::to_string).collect();
        let c: BTreeSet<String> = ["p", "q"].into_iter().map(str::to_string).collect();
        assert!((jaccard(&a, &b) - 1.0).abs() < 1e-9);
        assert!(jaccard(&a, &c).abs() < 1e-9);

        #[derive(Clone)]
        struct Item {
            text: String,
            score: f64,
        }
        let items = vec![
            Item {
                text: "alpha beta".into(),
                score: 0.9,
            },
            Item {
                text: "alpha beta".into(),
                score: 0.8,
            },
            Item {
                text: "gamma delta".into(),
                score: 0.7,
            },
        ];
        let picked = mmr_rerank(items, 2, MMR_LAMBDA, |i| i.score, |i| &i.text);
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0].score, 0.9);
        assert_eq!(
            picked[1].score, 0.7,
            "the duplicate must lose to the diverse item"
        );
    }

    #[test]
    fn relevance_gate_reads_raw_cosine() {
        assert!(0.54 < episodic_threshold("short", false));
        assert!(0.55 >= episodic_threshold("short", false));
    }
}
