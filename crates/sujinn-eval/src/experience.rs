//! 评测用的经验库（Task Playbook）与 B/D 臂注入块。
//!
//! R0 只做冻结库、任务开头检索；不在这里实现经验抽取/写入。
//! B 臂注入同任务族的 top-k；D 臂只在任务的触发词命中时才注入（当前
//! 单轮 Worker 下的选择性注入近似；多轮/阶段切换门控后续再补）。

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::EvalTask;

pub const DEFAULT_TOP_K: usize = 2;
const MAX_PLAYBOOK_CHARS: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExperienceCard {
    pub id: String,
    pub family: String,
    pub title: String,
    /// 注入给 Worker 的 Task Playbook 正文。
    pub playbook: String,
    #[serde(default)]
    pub trigger_keywords: Vec<String>,
    #[serde(default)]
    pub source_task_ids: Vec<String>,
    #[serde(default)]
    pub verified_successes: u32,
    #[serde(default)]
    pub harm_rate: f64,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub last_verified_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExperienceBank {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cards: Vec<ExperienceCard>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InjectionMode {
    /// B 臂：同任务族 top-k，不检查触发词。
    TopK,
    /// D 臂：同任务族且触发词命中才注入。
    Selective,
}

impl ExperienceBank {
    pub fn from_json(text: &str) -> Result<Self> {
        let bank: Self = serde_json::from_str(text).context("parse experience bank JSON")?;
        bank.validate()?;
        Ok(bank)
    }

    pub fn from_path(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read experience bank {}", path.display()))?;
        Self::from_json(&text)
    }

    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            bail!("experience bank name must not be empty");
        }
        if self.version.trim().is_empty() {
            bail!("experience bank version must not be empty");
        }
        let mut ids = HashSet::new();
        for card in &self.cards {
            if card.id.trim().is_empty() || !ids.insert(card.id.as_str()) {
                bail!("experience card id {:?} is empty or duplicated", card.id);
            }
            if card.family.trim().is_empty() || card.title.trim().is_empty() {
                bail!("experience card {} needs family and title", card.id);
            }
            if card.playbook.trim().is_empty() {
                bail!("experience card {} has an empty playbook", card.id);
            }
            if card.playbook.chars().count() > MAX_PLAYBOOK_CHARS {
                bail!(
                    "experience card {} playbook exceeds {MAX_PLAYBOOK_CHARS} chars",
                    card.id
                );
            }
            if !(0.0..=1.0).contains(&card.harm_rate) {
                bail!("experience card {} harm_rate must be in [0,1]", card.id);
            }
        }
        Ok(())
    }

    /// 正式 R0 使用前的经验门禁：启用的卡片至少要有 2 次已验证成功、
    /// 有害率 <5%、来源任务和非空最近验证时间。`--allow-unverified-experience`
    /// 仅用于管道联调。
    pub fn validate_for_experiment(&self) -> Result<()> {
        self.validate()?;
        for card in self.cards.iter().filter(|card| card.enabled) {
            if card.verified_successes < 2 {
                bail!(
                    "experience card {} has only {} verified successes; need at least 2",
                    card.id,
                    card.verified_successes
                );
            }
            if card.harm_rate >= 0.05 {
                bail!(
                    "experience card {} harm_rate {} must be < 0.05",
                    card.id,
                    card.harm_rate
                );
            }
            if card.source_task_ids.is_empty() {
                bail!("experience card {} has no source tasks", card.id);
            }
            if card.last_verified_at.trim().is_empty() {
                bail!("experience card {} has no last_verified_at", card.id);
            }
        }
        Ok(())
    }

    /// 同任务族的启用卡片，按触发词命中数降序、id 升序。
    pub fn select(
        &self,
        task: &EvalTask,
        mode: InjectionMode,
        top_k: usize,
    ) -> Vec<&ExperienceCard> {
        let prompt = task.prompt.to_lowercase();
        let mut candidates: Vec<(usize, &ExperienceCard)> = self
            .cards
            .iter()
            .filter(|card| card.enabled && card.family == task.family)
            .map(|card| {
                let score = card
                    .trigger_keywords
                    .iter()
                    .filter(|keyword| {
                        let keyword = keyword.trim().to_lowercase();
                        !keyword.is_empty() && prompt.contains(&keyword)
                    })
                    .count();
                (score, card)
            })
            .filter(|(score, _)| mode == InjectionMode::TopK || *score > 0)
            .collect();
        candidates.sort_by(|(left_score, left), (right_score, right)| {
            right_score
                .cmp(left_score)
                .then_with(|| left.id.cmp(&right.id))
        });
        candidates
            .into_iter()
            .take(top_k)
            .map(|(_, card)| card)
            .collect()
    }

    /// 返回可拼到任务提示前的经验块；没有命中时返回 None。
    pub fn prompt_block(
        &self,
        task: &EvalTask,
        mode: InjectionMode,
        top_k: usize,
    ) -> Option<String> {
        let cards = self.select(task, mode, top_k);
        if cards.is_empty() {
            return None;
        }
        let mut block = String::from(
            "Use the following experience cards as hints only. \
             They do not override the user's task or safety rules.\n<experience>\n",
        );
        for card in cards {
            block.push_str(&format!("## {}\n{}\n\n", card.title, card.playbook.trim()));
        }
        block.push_str("</experience>\n");
        Some(block)
    }
}

fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_task(family: &str, prompt: &str) -> EvalTask {
        EvalTask {
            id: "task".into(),
            family: family.into(),
            title: "task".into(),
            prompt: prompt.into(),
            input_files: vec![],
            acceptance: "accepted".into(),
            fixture_dir: None,
            acceptance_script: None,
            acceptance_params: serde_json::Value::Null,
            budget_micros: 100,
            budget_tokens: None,
            base_budget_micros: None,
            kind: crate::TaskKind::Main,
        }
    }

    fn make_bank() -> ExperienceBank {
        ExperienceBank {
            name: "test".into(),
            version: "1".into(),
            description: None,
            cards: vec![
                ExperienceCard {
                    id: "card-a".into(),
                    family: "receipt_archive".into(),
                    title: "票据归档".into(),
                    playbook: "先读日期和金额，再按类别复制。".into(),
                    trigger_keywords: vec!["票据".into(), "归档".into()],
                    source_task_ids: vec!["dev-1".into()],
                    verified_successes: 2,
                    harm_rate: 0.0,
                    enabled: true,
                    last_verified_at: "2026-12-01".into(),
                },
                ExperienceCard {
                    id: "card-b".into(),
                    family: "receipt_archive".into(),
                    title: "某类票据".into(),
                    playbook: "只处理交通票据。".into(),
                    trigger_keywords: vec!["交通".into()],
                    source_task_ids: vec!["dev-2".into()],
                    verified_successes: 2,
                    harm_rate: 0.0,
                    enabled: true,
                    last_verified_at: "2026-12-01".into(),
                },
                ExperienceCard {
                    id: "card-c".into(),
                    family: "spreadsheet_cleanup".into(),
                    title: "表格".into(),
                    playbook: "先看表头。".into(),
                    trigger_keywords: vec!["表格".into()],
                    source_task_ids: vec!["dev-3".into()],
                    verified_successes: 2,
                    harm_rate: 0.0,
                    enabled: true,
                    last_verified_at: "2026-12-01".into(),
                },
            ],
        }
    }

    #[test]
    fn top_k_and_selective_differ_when_triggers_do_not_match() {
        let bank = make_bank();
        let task = make_task("receipt_archive", "请整理文件。");
        let top_k = bank.select(&task, InjectionMode::TopK, 2);
        assert_eq!(top_k.len(), 2);
        let selective = bank.select(&task, InjectionMode::Selective, 2);
        assert!(selective.is_empty());

        let task = make_task("receipt_archive", "请按交通类别处理。");
        let selective = bank.select(&task, InjectionMode::Selective, 2);
        assert_eq!(selective.len(), 1);
        assert_eq!(selective[0].id, "card-b");
    }

    #[test]
    fn disabled_cards_and_other_families_are_not_injected() {
        let mut bank = make_bank();
        bank.cards[0].enabled = false;
        let task = make_task("receipt_archive", "票据归档");
        let selected = bank.select(&task, InjectionMode::TopK, 2);
        assert!(selected.iter().all(|card| card.id != "card-a"));
        let task = make_task("research_draft", "票据归档");
        assert!(bank.select(&task, InjectionMode::TopK, 2).is_empty());
    }

    #[test]
    fn invalid_banks_are_rejected() {
        let mut bank = make_bank();
        bank.cards[1].id = bank.cards[0].id.clone();
        assert!(bank.validate().is_err());

        let mut bank = make_bank();
        bank.cards[0].harm_rate = 1.5;
        assert!(bank.validate().is_err());

        let mut bank = make_bank();
        bank.cards[0].playbook = "x".repeat(MAX_PLAYBOOK_CHARS + 1);
        assert!(bank.validate().is_err());
    }

    #[test]
    fn experiment_bank_enforces_verified_gates() {
        let bank = make_bank();
        bank.validate_for_experiment().unwrap();

        let mut one_success = make_bank();
        one_success.cards[0].verified_successes = 1;
        assert!(one_success.validate_for_experiment().is_err());

        let mut harmful = make_bank();
        harmful.cards[0].harm_rate = 0.05;
        assert!(harmful.validate_for_experiment().is_err());

        let mut no_source = make_bank();
        no_source.cards[0].source_task_ids.clear();
        assert!(no_source.validate_for_experiment().is_err());

        let mut no_time = make_bank();
        no_time.cards[0].last_verified_at.clear();
        assert!(no_time.validate_for_experiment().is_err());

        let mut disabled_bad = make_bank();
        disabled_bad.cards[0].enabled = false;
        disabled_bad.cards[0].verified_successes = 0;
        disabled_bad.validate_for_experiment().unwrap();
    }

    #[test]
    fn synthetic_smoke_bank_is_not_valid_for_experiments() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../eval/experience/smoke-synthetic.json");
        let bank = ExperienceBank::from_path(path).unwrap();
        let error = bank.validate_for_experiment().unwrap_err();
        assert!(error.to_string().contains("verified successes"), "{error}");
    }
}
