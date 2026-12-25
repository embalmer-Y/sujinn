//! Git 工作区：检测仓库、创建/清理 worktree、提交与合并。
//!
//! v1 用本机的 `git` 命令行实现。服务端主动执行的 git 操作（worktree 创建、自动提交、合并）
//! 不运行仓库里的 hooks，也不依赖用户的 git 身份配置：提交者固定为 sujinn。

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};

use sujinn_proto::methods::{CommitInfo, DiffFile};

use crate::{CoreError, Result};

const AGENT_NAME: &str = "sujinn";
const AGENT_EMAIL: &str = "sujinn@localhost";
const MAX_OUTPUT_CHARS: usize = 4000;

/// 一次分支 diff 的结果。
pub struct BranchDiff {
    pub head: String,
    pub diff_stat: String,
    pub files: Vec<DiffFile>,
    pub commits: Vec<CommitInfo>,
}

/// 合并的结果。
pub enum MergeOutcome {
    Merged,
    AlreadyMerged,
    Conflict { message: String },
}

fn base_command(dir: &Path, args: &[&str], mutate: bool) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir);
    command.args(["-c", "core.quotepath=false"]);
    if mutate {
        // 服务端提交/合并不跑仓库 hooks；提交身份固定，不依赖全局 git 配置。
        command.args(["-c", "core.hooksPath=/dev/null"]);
        command.env("GIT_AUTHOR_NAME", AGENT_NAME);
        command.env("GIT_AUTHOR_EMAIL", AGENT_EMAIL);
        command.env("GIT_COMMITTER_NAME", AGENT_NAME);
        command.env("GIT_COMMITTER_EMAIL", AGENT_EMAIL);
    }
    command.env("GIT_TERMINAL_PROMPT", "0");
    command.args(args);
    command
}

fn output_string(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_string()
}

fn short(message: &str) -> String {
    let condensed: String = message.chars().take(MAX_OUTPUT_CHARS).collect();
    condensed
}

fn detail(output: &Output) -> String {
    let stderr = output_string(&output.stderr);
    let stdout = output_string(&output.stdout);
    let text = if stderr.is_empty() {
        stdout
    } else if stdout.is_empty() {
        stderr
    } else {
        format!("{stderr}\n{stdout}")
    };
    short(&text)
}

fn run_git(dir: &Path, args: &[&str]) -> Result<Output> {
    Ok(base_command(dir, args, false).output()?)
}

fn run_git_mut(dir: &Path, args: &[&str]) -> Result<Output> {
    Ok(base_command(dir, args, true).output()?)
}

fn expect_git(dir: &Path, args: &[&str], what: &str) -> Result<String> {
    let output = run_git(dir, args)?;
    if !output.status.success() {
        return Err(CoreError::Invalid(format!(
            "{what} failed: {}",
            detail(&output)
        )));
    }
    Ok(output_string(&output.stdout))
}

/// 如果 `path` 在一个 git work tree 里，返回仓库根目录。
pub fn git_toplevel(path: &Path) -> Result<Option<PathBuf>> {
    let output = run_git(path, &["rev-parse", "--show-toplevel"])?;
    if !output.status.success() {
        return Ok(None);
    }
    let raw = output_string(&output.stdout);
    if raw.is_empty() {
        return Ok(None);
    }
    let root = PathBuf::from(raw);
    Ok(Some(root.canonicalize().unwrap_or(root)))
}

fn check_ref(reference: &str) -> Result<()> {
    if reference.trim().is_empty() {
        return Err(CoreError::Invalid("git ref is empty".to_string()));
    }
    if reference.starts_with('-') {
        return Err(CoreError::Invalid(format!(
            "git ref must not start with `-`: {reference}"
        )));
    }
    Ok(())
}

/// 把一个 ref 解析成 commit。
pub fn resolve_commit(repo: &Path, reference: &str) -> Result<String> {
    check_ref(reference)?;
    let parsed = format!("{reference}^{{commit}}");
    let output = run_git(repo, &["rev-parse", "--verify", "--quiet", &parsed])?;
    if !output.status.success() {
        return Err(CoreError::Invalid(format!(
            "git ref `{reference}` does not resolve to a commit"
        )));
    }
    let sha = output_string(&output.stdout);
    if sha.is_empty() {
        return Err(CoreError::Invalid(format!(
            "git ref `{reference}` does not resolve to a commit"
        )));
    }
    Ok(sha)
}

/// 当前检出的本地分支；detached HEAD 或空仓库返回 None。
pub fn current_branch(repo: &Path) -> Result<Option<String>> {
    let output = run_git(repo, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if !output.status.success() {
        return Ok(None);
    }
    let branch = output_string(&output.stdout);
    if branch.is_empty() || branch == "HEAD" {
        Ok(None)
    } else {
        Ok(Some(branch))
    }
}

/// ref 是本地分支时返回分支名。
pub fn local_branch(repo: &Path, reference: &str) -> Result<Option<String>> {
    if reference.starts_with('-') {
        return Ok(None);
    }
    let output = run_git(repo, &["rev-parse", "--symbolic-full-name", reference])?;
    if !output.status.success() {
        return Ok(None);
    }
    let full = output_string(&output.stdout);
    Ok(full
        .strip_prefix("refs/heads/")
        .filter(|branch| !branch.is_empty())
        .map(str::to_string))
}

pub fn branch_exists(repo: &Path, branch: &str) -> Result<bool> {
    let full = format!("refs/heads/{branch}");
    let output = run_git(repo, &["show-ref", "--verify", "--quiet", &full])?;
    Ok(output.status.success())
}

pub fn branch_commit(repo: &Path, branch: &str) -> Result<String> {
    resolve_commit(repo, &format!("refs/heads/{branch}"))
}

/// 主检出的工作区是否干净（包括未跟踪、未忽略的文件）。
pub fn is_clean(repo: &Path) -> Result<bool> {
    let output = run_git(repo, &["status", "--porcelain"])?;
    Ok(output.status.success() && output.stdout.iter().all(u8::is_ascii_whitespace))
}

/// 仓库相对路径：不能是绝对路径，不能包含 `..` 或 `.git`。
pub fn normalize_relative_path(input: &str) -> Result<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Invalid("relative path is empty".to_string()));
    }
    if trimmed.chars().any(char::is_control)
        || trimmed
            .chars()
            .any(|ch| matches!(ch, '*' | '?' | '[' | ']' | '\\'))
    {
        return Err(CoreError::Invalid(format!(
            "path contains unsupported characters: {input}"
        )));
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        return Err(CoreError::Invalid(format!(
            "path must be relative to the project: {input}"
        )));
    }
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CoreError::Invalid(format!(
                    "path must stay inside the project: {input}"
                )));
            }
        }
    }
    if parts.is_empty() {
        return Err(CoreError::Invalid(format!(
            "path must not point at the project root: {input}"
        )));
    }
    if parts[0] == ".git" || parts[0] == ".sujinn" {
        return Err(CoreError::Invalid(format!(
            "path must not point into repository metadata: {input}"
        )));
    }
    Ok(parts.join("/"))
}

/// 仓库里这个相对路径是否被 gitignore（含 `.git/info/exclude`）。
pub fn is_ignored(repo: &Path, rel: &str) -> Result<bool> {
    let output = run_git(repo, &["check-ignore", "-q", "--", rel])?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(CoreError::Invalid(format!(
            "cannot check whether `{rel}` is ignored: {}",
            detail(&output)
        ))),
    }
}

/// 生成适合分支名和目录名的 ASCII slug。
pub fn slugify(text: &str, fallback: &str) -> String {
    let mut slug = String::new();
    let mut pending_dash = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            slug.push(ch.to_ascii_lowercase());
            pending_dash = false;
        } else {
            pending_dash = !slug.is_empty();
        }
        if slug.chars().count() >= 32 {
            break;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        fallback.to_string()
    } else {
        slug
    }
}

fn apply_shared(
    repo: &Path,
    worktree: &Path,
    shared_dirs: &[String],
    copy_files: &[String],
) -> Result<()> {
    for rel in shared_dirs {
        let source = repo.join(rel);
        let dest = worktree.join(rel);
        if !source.exists() || dest.exists() {
            continue;
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&source, &dest)?;
        #[cfg(not(unix))]
        {
            let _ = (&source, &dest);
            return Err(CoreError::Invalid(
                "shared_dirs needs symbolic links, which this platform does not support"
                    .to_string(),
            ));
        }
    }
    for rel in copy_files {
        let source = repo.join(rel);
        if !source.exists() {
            continue;
        }
        if !source.is_file() {
            return Err(CoreError::Invalid(format!(
                "copy_files entry `{rel}` must be a file"
            )));
        }
        let dest = worktree.join(rel);
        if dest.exists() {
            continue;
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&source, &dest)?;
    }
    Ok(())
}

/// `vendor/` 这种目录通配符会被 clone 出来的软链当作文件而不匹配；在仓库的
/// `.git/info/exclude` 里补一条不带斜杠的路径，保证软链本身也被忽略。
fn ensure_shared_symlink_ignored(worktree: &Path, rel: &str) -> Result<()> {
    if is_ignored(worktree, rel)? {
        return Ok(());
    }
    let common = expect_git(
        worktree,
        &["rev-parse", "--git-common-dir"],
        "git rev-parse",
    )?;
    let mut common = PathBuf::from(common);
    if !common.is_absolute() {
        common = worktree.join(common);
    }
    let exclude = common.join("info").join("exclude");
    if let Some(parent) = exclude.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let pattern = format!("/{rel}");
    let existing = std::fs::read_to_string(&exclude).unwrap_or_default();
    if existing.lines().any(|line| line.trim() == pattern) {
        return Ok(());
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&exclude)?;
    if !existing.is_empty() && !existing.ends_with('\n') {
        writeln!(file)?;
    }
    writeln!(file, "{pattern}")?;
    Ok(())
}

/// 创建任务 worktree、分支并应用共享路径。失败时尽量回滚已创建的东西。
pub fn add_worktree(
    repo: &Path,
    worktree: &Path,
    branch: &str,
    base_commit: &str,
    shared_dirs: &[String],
    copy_files: &[String],
) -> Result<()> {
    if worktree.exists() {
        return Err(CoreError::Invalid(format!(
            "worktree already exists: {}",
            worktree.display()
        )));
    }
    if branch_exists(repo, branch)? {
        return Err(CoreError::Invalid(format!(
            "branch already exists: {branch}"
        )));
    }
    if let Some(parent) = worktree.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let worktree_text = worktree.to_string_lossy().into_owned();
    let added = run_git_mut(
        repo,
        &["worktree", "add", "-b", branch, &worktree_text, base_commit],
    )?;
    if !added.status.success() {
        return Err(CoreError::Invalid(format!(
            "cannot create worktree: {}",
            detail(&added)
        )));
    }

    let prepared = (|| -> Result<()> {
        for rel in shared_dirs {
            let check = format!("{rel}/");
            if !is_ignored(worktree, &check)? {
                return Err(CoreError::Invalid(format!(
                    "shared path `{rel}` is not ignored in the new worktree"
                )));
            }
            ensure_shared_symlink_ignored(worktree, rel)?;
        }
        for rel in copy_files {
            if !is_ignored(worktree, rel)? {
                return Err(CoreError::Invalid(format!(
                    "copied path `{rel}` is not ignored in the new worktree"
                )));
            }
        }
        apply_shared(repo, worktree, shared_dirs, copy_files)
    })();
    if let Err(error) = prepared {
        let _ = remove_worktree(repo, worktree, true);
        let _ = delete_branch(repo, branch, true);
        return Err(error);
    }
    Ok(())
}

/// 删除 worktree；目录已经不在了就只清理 git 的元数据。
pub fn remove_worktree(repo: &Path, worktree: &Path, force: bool) -> Result<()> {
    if worktree.exists() {
        let worktree_text = worktree.to_string_lossy().into_owned();
        let mut args = vec!["worktree", "remove"];
        if force {
            args.push("--force");
        }
        args.push(&worktree_text);
        let output = run_git_mut(repo, &args)?;
        if !output.status.success() {
            return Err(CoreError::Invalid(format!(
                "cannot remove worktree: {}",
                detail(&output)
            )));
        }
    }
    let _ = run_git_mut(repo, &["worktree", "prune"]);
    Ok(())
}

/// 删除本地分支；分支不存在也算成功。
pub fn delete_branch(repo: &Path, branch: &str, force: bool) -> Result<()> {
    if !branch_exists(repo, branch)? {
        return Ok(());
    }
    let flag = if force { "-D" } else { "-d" };
    let output = run_git_mut(repo, &["branch", flag, branch])?;
    if !output.status.success() {
        return Err(CoreError::Invalid(format!(
            "cannot delete branch {branch}: {}",
            detail(&output)
        )));
    }
    Ok(())
}

/// 把 worktree 里的所有改动（包括新文件）提交到当前分支；没有改动就什么都不做。
/// `.sujinn` 目录不进入提交。不运行仓库 hooks。
pub fn ensure_committed(worktree: &Path, message: &str) -> Result<Option<String>> {
    if !worktree.is_dir() {
        return Err(CoreError::Invalid(format!(
            "worktree does not exist: {}",
            worktree.display()
        )));
    }
    let added = run_git_mut(worktree, &["add", "-A", "--", ".", ":(exclude).sujinn"])?;
    if !added.status.success() {
        return Err(CoreError::Invalid(format!(
            "git add failed: {}",
            detail(&added)
        )));
    }
    let staged = run_git(worktree, &["diff", "--cached", "--quiet"])?;
    match staged.status.code() {
        Some(0) => return Ok(None),
        Some(1) => {}
        _ => {
            return Err(CoreError::Invalid(format!(
                "cannot inspect the worktree index: {}",
                detail(&staged)
            )));
        }
    }
    let committed = run_git_mut(worktree, &["commit", "-m", message])?;
    if !committed.status.success() {
        return Err(CoreError::Invalid(format!(
            "git commit failed: {}",
            detail(&committed)
        )));
    }
    let head = expect_git(worktree, &["rev-parse", "HEAD"], "git rev-parse")?;
    Ok(Some(head))
}

/// 给唤醒提示用的简短改动统计：相对 base 的 diff，加上未跟踪的新文件名。
pub fn worktree_diff_stat(worktree: &Path, base_commit: Option<&str>) -> String {
    let mut out = String::new();
    let args: Vec<&str> = match base_commit {
        Some(base) => vec!["diff", "--stat", "--no-color", base],
        None => vec!["diff", "--stat", "--no-color"],
    };
    if let Ok(output) = run_git(worktree, &args)
        && output.status.success()
    {
        out.push_str(&output_string(&output.stdout));
    }
    if let Ok(output) = run_git(worktree, &["ls-files", "--others", "--exclude-standard"])
        && output.status.success()
    {
        let names: Vec<String> = output_string(&output.stdout)
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(str::to_string)
            .collect();
        if !names.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str("未跟踪的新文件：\n");
            out.push_str(&names.join("\n"));
        }
    }
    out.chars().take(2000).collect()
}

/// base..branch 的 diff 统计、文件改动和提交列表。
pub fn branch_diff(repo: &Path, branch: &str, base_commit: &str) -> Result<BranchDiff> {
    let head = branch_commit(repo, branch)?;
    let diff_stat = expect_git(
        repo,
        &["diff", "--stat", "--no-color", base_commit, branch],
        "git diff",
    )?;
    let numstat = expect_git(
        repo,
        &["diff", "--numstat", "--no-color", base_commit, branch],
        "git diff",
    )?;
    let mut files = Vec::new();
    for line in numstat.lines() {
        let mut fields = line.splitn(3, '\t');
        let Some(additions) = fields.next() else {
            continue;
        };
        let Some(deletions) = fields.next() else {
            continue;
        };
        let Some(path) = fields.next() else {
            continue;
        };
        files.push(DiffFile {
            path: path.to_string(),
            additions: additions.parse().unwrap_or(0),
            deletions: deletions.parse().unwrap_or(0),
            binary: additions == "-" || deletions == "-",
        });
    }
    let log = expect_git(
        repo,
        &[
            "log",
            "--format=%H%x1f%an%x1f%aI%x1f%s",
            &format!("{base_commit}..{branch}"),
        ],
        "git log",
    )?;
    let commits = log
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| {
            let mut fields = line.splitn(4, '\u{1f}');
            Some(CommitInfo {
                hash: fields.next()?.to_string(),
                author: fields.next()?.to_string(),
                date: fields.next()?.to_string(),
                subject: fields.next()?.to_string(),
            })
        })
        .collect();
    Ok(BranchDiff {
        head,
        diff_stat,
        files,
        commits,
    })
}

/// 把 base_branch 合并到任务分支。要求主检出干净且正检出 base_branch；冲突时中止并返回 Conflict。
pub fn merge_branch(
    repo: &Path,
    branch: &str,
    base_branch: &str,
    message: &str,
) -> Result<MergeOutcome> {
    if !is_clean(repo)? {
        return Err(CoreError::Invalid(
            "the main checkout is not clean; commit or stash its changes first".to_string(),
        ));
    }
    match current_branch(repo)? {
        Some(current) if current == base_branch => {}
        Some(current) => {
            return Err(CoreError::Invalid(format!(
                "the main checkout is on `{current}`; switch to `{base_branch}` before merging"
            )));
        }
        None => {
            return Err(CoreError::Invalid(format!(
                "the main checkout is in detached HEAD; switch to `{base_branch}` before merging"
            )));
        }
    }
    if !branch_exists(repo, base_branch)? {
        return Err(CoreError::Invalid(format!(
            "base branch `{base_branch}` does not exist in the main checkout"
        )));
    }
    let merged = run_git_mut(repo, &["merge", "--no-ff", "-m", message, branch])?;
    if merged.status.success() {
        let text = format!(
            "{}\n{}",
            output_string(&merged.stdout),
            output_string(&merged.stderr)
        );
        if text.to_lowercase().contains("already up to date") {
            return Ok(MergeOutcome::AlreadyMerged);
        }
        return Ok(MergeOutcome::Merged);
    }
    let text = detail(&merged);
    let is_conflict = text.contains("CONFLICT") || text.contains("Automatic merge failed");
    let conflicted = run_git(repo, &["diff", "--name-only", "--diff-filter=U"])
        .ok()
        .filter(|output| output.status.success())
        .map(|output| {
            output_string(&output.stdout)
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    // 不管是不是冲突，先尽量把主检出恢复到合并前的状态。
    let _ = run_git_mut(repo, &["merge", "--abort"]);
    if is_conflict {
        let files = if conflicted.is_empty() {
            String::new()
        } else {
            format!(" in {}", conflicted.join(", "))
        };
        return Ok(MergeOutcome::Conflict {
            message: short(&format!("merge conflict{files}")),
        });
    }
    Err(CoreError::Invalid(format!("merge failed: {text}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_are_normalized_and_checked() {
        assert_eq!(
            normalize_relative_path("./node_modules").unwrap(),
            "node_modules"
        );
        assert_eq!(
            normalize_relative_path("a/b/../c").unwrap_err().to_string(),
            "invalid: path must stay inside the project: a/b/../c"
        );
        assert!(normalize_relative_path("/abs").is_err());
        assert!(normalize_relative_path(".git/config").is_err());
        assert!(normalize_relative_path(".").is_err());
    }

    #[test]
    fn slugs_are_ascii_and_safe() {
        assert_eq!(slugify("Add Login API!", "task"), "add-login-api");
        assert_eq!(slugify("中文标题", "task"), "task");
        assert_eq!(slugify("  ---  ", "fallback"), "fallback");
        assert!(slugify(&"x".repeat(100), "task").len() <= 32);
    }
}
