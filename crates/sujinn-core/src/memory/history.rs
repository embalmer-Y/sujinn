//! 偏好、项目与近期历史三个文件层。
//!
//! 文件布局和分层规则移植自 KiroCrew <https://github.com/kirodotdev/KiroCrew>
//! @06b10fdac486116b50dc659533d8f291f7b12937，`src/kiro_crew/memory.py`
//! （`read_preferences` / `read_projects` / `append_history` / `_read_recent_history_uncached`）。
//! Copyright Amazon.com, Inc. or its affiliates. Licensed under the Apache License 2.0;
//! see `licenses/kirocrew-LICENSE.txt`.
//!
//! Changes: translated to Rust; files live under `$SUJINN_HOME/memory`; there is no V2
//! member store or FTS index on the file layer (SQLite covers semantic/episodic).

use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Days, Local, NaiveDate};

use crate::{CoreError, Result};

pub const PREFERENCES_FILE: &str = "preferences.md";
pub const PROJECTS_FILE: &str = "projects.md";
pub const HISTORY_DIR: &str = "history";
/// KiroCrew 的默认标题；文件存在但只有标题时不算有内容。
pub const DEFAULT_PREFERENCES: &str = "# User Preferences\n\n<!-- Learned from conversations -->\n";
pub const DEFAULT_PROJECTS: &str = "# Active Projects\n\n<!-- Current work context -->\n";
/// 0–13 天完整加载。
pub const FULL_HISTORY_DAYS: u32 = 14;
/// 14–60 天只保留标题和第一条。
pub const SUMMARY_HISTORY_DAYS: u32 = 61;
/// 61–180 天只保留日期和条数。
pub const COUNTED_HISTORY_DAYS: u32 = 181;
/// 超过这么多天的历史文件由清理删除。
pub const KEEP_HISTORY_DAYS: u32 = 365;

pub struct MemoryFiles {
    dir: PathBuf,
}

impl MemoryFiles {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn preferences_path(&self) -> PathBuf {
        self.dir.join(PREFERENCES_FILE)
    }

    fn projects_path(&self) -> PathBuf {
        self.dir.join(PROJECTS_FILE)
    }

    fn history_dir(&self) -> PathBuf {
        self.dir.join(HISTORY_DIR)
    }

    pub fn ensure(&self) -> Result<()> {
        std::fs::create_dir_all(self.history_dir())?;
        if !self.preferences_path().exists() {
            write_atomic(&self.preferences_path(), DEFAULT_PREFERENCES)?;
        }
        if !self.projects_path().exists() {
            write_atomic(&self.projects_path(), DEFAULT_PROJECTS)?;
        }
        Ok(())
    }

    pub fn read_preferences(&self) -> Result<String> {
        read_text(&self.preferences_path())
    }

    pub fn read_projects(&self) -> Result<String> {
        read_text(&self.projects_path())
    }

    pub fn write_preferences(&self, content: &str) -> Result<()> {
        write_atomic(&self.preferences_path(), content)
    }

    pub fn write_projects(&self, content: &str) -> Result<()> {
        write_atomic(&self.projects_path(), content)
    }

    /// 偏好/项目文件中实际要注入的内容；只有默认标题时返回 None。
    pub fn effective_preferences(&self) -> Result<Option<String>> {
        let content = self.read_preferences()?;
        Ok(
            if content.trim() == DEFAULT_PREFERENCES.trim() || content.trim().is_empty() {
                None
            } else {
                Some(content.trim().to_string())
            },
        )
    }

    pub fn effective_projects(&self) -> Result<Option<String>> {
        let content = self.read_projects()?;
        Ok(
            if content.trim() == DEFAULT_PROJECTS.trim() || content.trim().is_empty() {
                None
            } else {
                Some(content.trim().to_string())
            },
        )
    }

    /// today 的历史文件路径。
    fn history_path_for(&self, date: NaiveDate) -> PathBuf {
        self.history_dir()
            .join(format!("{}.md", date.format("%Y-%m-%d")))
    }

    /// 追加一条带时间戳的历史记录，格式与 KiroCrew 一致。
    pub fn append_history(&self, entry: &str, now: DateTime<Local>) -> Result<()> {
        let entry = entry.trim();
        if entry.is_empty() {
            return Ok(());
        }
        std::fs::create_dir_all(self.history_dir())?;
        let path = self.history_path_for(now.date_naive());
        let mut content = std::fs::read_to_string(&path).unwrap_or_default();
        if content.is_empty() {
            content = format!("# {}\n", now.format("%Y-%m-%d"));
        }
        let stamp = now.format("%H:%M %Z").to_string();
        content.push_str(&format!("\n#### {stamp}\n{entry}\n"));
        write_atomic(&path, &content)
    }

    /// 近期历史的多级衰减：新到旧依次为完整、首条摘要、日期加条数。
    /// 超过 `KEEP_HISTORY_DAYS` 的文件顺手删除；181–364 天的不加载。
    pub fn recent_history(&self, today: NaiveDate) -> Result<String> {
        let _ = self.prune_history(today, KEEP_HISTORY_DAYS);
        let mut parts: Vec<String> = Vec::new();
        for days_ago in 0..COUNTED_HISTORY_DAYS {
            let Some(date) = today.checked_sub_days(Days::new(days_ago as u64)) else {
                break;
            };
            let path = self.history_path_for(date);
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            let content = content.trim();
            if content.is_empty() {
                continue;
            }
            if days_ago < FULL_HISTORY_DAYS {
                parts.push(content.to_string());
            } else if days_ago < SUMMARY_HISTORY_DAYS {
                parts.push(summarize_day(content));
            } else {
                let count = entry_starts(content).len();
                parts.push(format!(
                    "# {}\n_{} conversation(s)_",
                    date.format("%Y-%m-%d"),
                    count
                ));
            }
        }
        Ok(parts.join("\n\n"))
    }

    /// 删除超过 `keep_days` 的历史文件。
    pub fn prune_history(&self, today: NaiveDate, keep_days: u32) -> Result<usize> {
        let dir = self.history_dir();
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Ok(0);
        };
        let Some(cutoff) = today.checked_sub_days(Days::new(u64::from(keep_days))) else {
            return Ok(0);
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let Some(date) = NaiveDate::parse_from_str(stem, "%Y-%m-%d").ok() else {
                continue;
            };
            if date < cutoff && std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// 磁盘上历史文件的天数（不分层）。
    pub fn history_day_count(&self) -> i64 {
        let Ok(entries) = std::fs::read_dir(self.history_dir()) else {
            return 0;
        };
        entries
            .flatten()
            .filter(|entry| {
                entry
                    .path()
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .and_then(|stem| NaiveDate::parse_from_str(stem, "%Y-%m-%d").ok())
                    .is_some()
            })
            .count() as i64
    }

    /// 今天的日期，供调用方传入 `recent_history`。
    pub fn today() -> NaiveDate {
        Local::now().date_naive()
    }
}

/// 文件开头 `#### HH:MM TZ` 行的字节偏移。正文里 `#### Findings` 不算边界。
pub fn entry_starts(content: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut offset = 0usize;
    for line in content.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if is_history_stamp(trimmed) {
            starts.push(offset);
        }
        offset += line.len();
    }
    starts
}

fn is_history_stamp(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("#### ") else {
        return false;
    };
    let Some((time, _)) = rest.split_once(' ') else {
        return false;
    };
    let mut parts = time.split(':');
    let (Some(hour), Some(minute), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    hour.len() == 2
        && minute.len() == 2
        && hour.chars().all(|c| c.is_ascii_digit())
        && minute.chars().all(|c| c.is_ascii_digit())
}

/// 14–60 天的一天：标题加第一条记录，并标明还有多少条。
fn summarize_day(content: &str) -> String {
    let starts = entry_starts(content);
    if starts.is_empty() {
        return content.trim().to_string();
    }
    let header = content[..starts[0]].trim();
    let first_start = starts[0] + "####".len();
    let first_end = starts.get(1).copied().unwrap_or(content.len());
    let first = content[first_start..first_end].trim();
    let mut result = header.to_string();
    if !first.is_empty() {
        result.push_str("\n#### ");
        result.push_str(first);
    }
    let more = starts.len().saturating_sub(1);
    if more > 0 {
        result.push_str(&format!("\n_…{more} more entries_"));
    }
    result
}

fn read_text(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(CoreError::Io(error)),
    }
}

/// 同目录写临时文件再 rename，权限 600。
pub fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let Some(parent) = path.parent() else {
        return Err(CoreError::Invalid(format!(
            "cannot write a file without a parent: {}",
            path.display()
        )));
    };
    std::fs::create_dir_all(parent)?;
    let id = uuid::Uuid::new_v4().simple();
    let temp = parent.join(format!(".{}.{id}.tmp", file_name(path)));
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)?;
    if let Err(error) = file
        .write_all(content.as_bytes())
        .and_then(|_| file.sync_all())
    {
        let _ = std::fs::remove_file(&temp);
        return Err(CoreError::Io(error));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600));
    }
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(CoreError::Io(error));
    }
    Ok(())
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("memory")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(year, month, day, hour, minute, 0)
            .single()
            .unwrap()
    }

    #[test]
    fn preferences_and_projects_are_created_with_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let files = MemoryFiles::new(dir.path().to_path_buf());
        files.ensure().unwrap();
        assert_eq!(files.read_preferences().unwrap(), DEFAULT_PREFERENCES);
        assert_eq!(files.read_projects().unwrap(), DEFAULT_PROJECTS);
        assert!(files.effective_preferences().unwrap().is_none());
        files
            .write_preferences("# User Preferences\n\n- 喜欢短回复\n")
            .unwrap();
        assert_eq!(
            files.effective_preferences().unwrap().as_deref(),
            Some("# User Preferences\n\n- 喜欢短回复")
        );
    }

    #[test]
    fn history_is_appended_with_a_stamp_per_entry() {
        let dir = tempfile::tempdir().unwrap();
        let files = MemoryFiles::new(dir.path().to_path_buf());
        files
            .append_history("第一条", at(2026, 12, 20, 9, 30))
            .unwrap();
        files
            .append_history("第二条", at(2026, 12, 20, 10, 0))
            .unwrap();
        let content = std::fs::read_to_string(files.history_dir().join("2026-12-20.md")).unwrap();
        assert!(content.starts_with("# 2026-12-20\n"));
        assert!(content.contains("#### 09:30"), "{content}");
        assert!(content.contains("第一条"), "{content}");
        assert!(content.contains("第二条"), "{content}");
        assert_eq!(entry_starts(&content).len(), 2);
    }

    #[test]
    fn history_decays_by_age() {
        let dir = tempfile::tempdir().unwrap();
        let files = MemoryFiles::new(dir.path().to_path_buf());
        let today = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        // 0 天、20 天、90 天、200 天、400 天各写一天。
        for (days_ago, text) in [
            (0u64, "今天"),
            (20, "二十天"),
            (90, "九十天"),
            (200, "二百天"),
        ] {
            let date = today.checked_sub_days(Days::new(days_ago)).unwrap();
            let path = files
                .history_dir()
                .join(format!("{}.md", date.format("%Y-%m-%d")));
            std::fs::create_dir_all(files.history_dir()).unwrap();
            let content = format!(
                "# {}\n\n#### 09:00 UTC\n{text}\n\n#### 10:00 UTC\n{text}2\n",
                date.format("%Y-%m-%d")
            );
            std::fs::write(path, content).unwrap();
        }
        // 400 天前的文件应被清理。
        let old_date = today.checked_sub_days(Days::new(400)).unwrap();
        let old_path = files
            .history_dir()
            .join(format!("{}.md", old_date.format("%Y-%m-%d")));
        std::fs::write(&old_path, "# old\n").unwrap();
        let recent = files.recent_history(today).unwrap();
        assert!(recent.contains("今天"));
        assert!(recent.contains("_…1 more entries_"), "{recent}");
        assert!(recent.contains("_2 conversation(s)_"), "{recent}");
        assert!(
            !recent.contains("二百天"),
            "181+ days is not loaded: {recent}"
        );
        assert!(!old_path.exists());
        assert!(files.history_day_count() >= 4);
    }

    #[test]
    fn entry_stamp_detection_ignores_body_headings() {
        assert!(is_history_stamp("#### 09:30 UTC"));
        assert!(!is_history_stamp("#### Findings"));
        assert!(!is_history_stamp("### 09:30 UTC"));
    }
}
