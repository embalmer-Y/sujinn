//! 任务模板 registry。
//!
//! 模板只描述任务形状（输入槽、步骤、固定工具、验收和预算），不包含模型生成
//! 的可执行代码。R0 的 5 类模板以 JSON 存放在仓库根目录 `templates/`。

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    pub id: String,
    pub version: u32,
    pub ui: UiCopy,
    pub input_slots: Vec<InputSlot>,
    pub steps: Vec<TemplateStep>,
    pub tool_allowlist: Vec<String>,
    pub acceptance: AcceptanceSpec,
    #[serde(default)]
    pub budget: BudgetSpec,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiCopy {
    pub title: String,
    pub description: String,
    pub input_placeholder: String,
    pub submit_label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputSlotKind {
    File,
    Text,
    Choice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputSlot {
    pub id: String,
    pub label: String,
    pub kind: InputSlotKind,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub multiple: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepted_file_types: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateStep {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptanceSpec {
    pub success_basis: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rubric: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetSpec {
    /// 任务的总 token 预算（`tokens.total`）；未校准时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_seconds: Option<u64>,
    #[serde(default = "default_max_attempts")]
    pub max_attempts: u32,
}

impl Default for BudgetSpec {
    fn default() -> Self {
        Self {
            budget_tokens: None,
            wall_seconds: None,
            max_attempts: default_max_attempts(),
        }
    }
}

fn default_max_attempts() -> u32 {
    2
}

impl Template {
    pub fn validate(&self) -> Result<()> {
        if self.id.trim().is_empty() {
            bail!("template id must not be empty");
        }
        if self.version == 0 {
            bail!("template {} version must be greater than zero", self.id);
        }
        for (field, value) in [
            ("ui.title", &self.ui.title),
            ("ui.description", &self.ui.description),
            ("ui.input_placeholder", &self.ui.input_placeholder),
            ("ui.submit_label", &self.ui.submit_label),
        ] {
            if value.trim().is_empty() {
                bail!("template {} has empty {field}", self.id);
            }
        }
        if self.input_slots.is_empty() {
            bail!("template {} has no input slots", self.id);
        }
        let mut slot_ids = HashSet::new();
        for slot in &self.input_slots {
            if slot.id.trim().is_empty() || slot.label.trim().is_empty() {
                bail!("template {} has an input slot with empty id/label", self.id);
            }
            if !slot_ids.insert(slot.id.as_str()) {
                bail!("template {} has duplicate input slot {}", self.id, slot.id);
            }
            match slot.kind {
                InputSlotKind::File => {
                    if slot.accepted_file_types.is_empty() {
                        bail!(
                            "template {} file slot {} has no accepted file types",
                            self.id,
                            slot.id
                        );
                    }
                }
                InputSlotKind::Choice => {
                    if slot.choices.is_empty() {
                        bail!(
                            "template {} choice slot {} has no choices",
                            self.id,
                            slot.id
                        );
                    }
                }
                InputSlotKind::Text => {}
            }
        }
        if self.steps.is_empty() {
            bail!("template {} has no steps", self.id);
        }
        let mut step_ids = HashSet::new();
        for step in &self.steps {
            if step.id.trim().is_empty() || step.title.trim().is_empty() {
                bail!("template {} has a step with empty id/title", self.id);
            }
            if !step_ids.insert(step.id.as_str()) {
                bail!("template {} has duplicate step {}", self.id, step.id);
            }
        }
        if self.tool_allowlist.is_empty() {
            bail!("template {} has an empty tool allowlist", self.id);
        }
        let mut tools = HashSet::new();
        for tool in &self.tool_allowlist {
            if tool.trim().is_empty() {
                bail!("template {} has an empty tool id", self.id);
            }
            if !tools.insert(tool.as_str()) {
                bail!("template {} has duplicate tool {tool}", self.id);
            }
        }
        if self.acceptance.success_basis.trim().is_empty() {
            bail!("template {} acceptance has empty success_basis", self.id);
        }
        if self.acceptance.checks.is_empty() && self.acceptance.script.is_none() {
            bail!("template {} acceptance needs checks or a script", self.id);
        }
        if self.budget.max_attempts == 0 {
            bail!("template {} budget.max_attempts must be > 0", self.id);
        }
        if self.budget.budget_tokens == Some(0) {
            bail!("template {} budget.budget_tokens must be > 0", self.id);
        }
        if self.budget.wall_seconds == Some(0) {
            bail!("template {} budget.wall_seconds must be > 0", self.id);
        }
        Ok(())
    }
}

/// 按 id 查询模板。重复 id 直接拒绝，避免运行到不确定的版本。
#[derive(Debug, Clone)]
pub struct TemplateRegistry {
    templates: BTreeMap<String, Template>,
}

impl TemplateRegistry {
    pub fn new(templates: Vec<Template>) -> Result<Self> {
        let mut map = BTreeMap::new();
        for template in templates {
            template.validate()?;
            if map.contains_key(&template.id) {
                bail!("duplicate template id {}", template.id);
            }
            map.insert(template.id.clone(), template);
        }
        Ok(Self { templates: map })
    }

    /// 从目录加载所有 `.json` 模板；文件名不参与 id。
    pub fn load_dir(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let mut files: Vec<PathBuf> = std::fs::read_dir(path)
            .with_context(|| format!("read templates directory {}", path.display()))?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|file| file.extension().is_some_and(|ext| ext == "json"))
            .collect();
        files.sort();
        if files.is_empty() {
            bail!("no template JSON files in {}", path.display());
        }
        let mut templates = Vec::with_capacity(files.len());
        for file in files {
            let text = std::fs::read_to_string(&file)
                .with_context(|| format!("read template {}", file.display()))?;
            let template: Template = serde_json::from_str(&text)
                .with_context(|| format!("parse template {}", file.display()))?;
            templates.push(template);
        }
        Self::new(templates)
    }

    pub fn get(&self, id: &str) -> Option<&Template> {
        self.templates.get(id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Template> {
        self.templates.values()
    }

    pub fn len(&self) -> usize {
        self.templates.len()
    }

    pub fn is_empty(&self) -> bool {
        self.templates.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn builtin_dir() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates")
    }

    #[test]
    fn loads_five_builtin_templates() {
        let registry = TemplateRegistry::load_dir(builtin_dir()).unwrap();
        assert_eq!(registry.len(), 5);
        for id in [
            "file_convert",
            "spreadsheet_cleanup",
            "receipt_archive",
            "research_draft",
            "scheduled_followup",
        ] {
            assert!(registry.get(id).is_some(), "missing template {id}");
        }
        for template in registry.iter() {
            assert!(!template.tool_allowlist.is_empty());
            assert!(template.tool_allowlist.iter().all(|tool| !tool.is_empty()));
            assert_eq!(template.budget.budget_tokens, Some(40_305));
        }
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let registry = TemplateRegistry::load_dir(builtin_dir()).unwrap();
        let duplicate = registry.get("file_convert").unwrap().clone();
        let error = TemplateRegistry::new(vec![duplicate.clone(), duplicate])
            .expect_err("duplicate templates should fail");
        assert!(error.to_string().contains("duplicate template id"));
    }

    #[test]
    fn empty_tool_allowlist_is_rejected() {
        let registry = TemplateRegistry::load_dir(builtin_dir()).unwrap();
        let mut template = registry.get("file_convert").unwrap().clone();
        template.tool_allowlist.clear();
        assert!(template.validate().is_err());
    }

    #[test]
    fn every_template_tool_is_registered() {
        let registry = TemplateRegistry::load_dir(builtin_dir()).unwrap();
        let known: HashSet<&str> = crate::tools::TOOL_SPECS
            .iter()
            .map(|spec| spec.id)
            .collect();
        for template in registry.iter() {
            for tool in &template.tool_allowlist {
                assert!(
                    known.contains(tool.as_str()),
                    "template {} references unknown tool {tool}",
                    template.id
                );
            }
        }
    }
}
