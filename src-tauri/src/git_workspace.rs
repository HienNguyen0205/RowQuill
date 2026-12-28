use crate::error::AppError;
use git2::{DiffFormat, DiffOptions, ErrorCode, Repository, Status, StatusOptions};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

const MAX_FILES: usize = 400;
const MAX_DIFF_BYTES: usize = 256 * 1024;

#[derive(Clone)]
pub struct GitWorkspace {
    root: PathBuf,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiffLayer {
    Working,
    Staged,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFile {
    pub path: String,
    pub staged: Option<&'static str>,
    pub working: Option<&'static str>,
    pub conflicted: bool,
}

#[derive(Debug, Serialize)]
pub struct GitSnapshot {
    pub root: String,
    pub branch: String,
    pub files: Vec<GitFile>,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct GitPatch {
    pub text: String,
    pub truncated: bool,
}

fn failure(code: &'static str, message: &'static str) -> AppError {
    AppError::new(code, message, false)
}

fn repo_error() -> AppError {
    failure("git_repository", "Choose an accessible Git working tree.")
}

fn path_error() -> AppError {
    failure(
        "git_path",
        "Choose a SQL file inside the selected Git working tree.",
    )
}

fn diff_error() -> AppError {
    failure(
        "git_diff",
        "Rowquill could not read the diff for this SQL file.",
    )
}

fn sql_path(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("sql"))
}

fn relative_sql(path: &str) -> Result<&Path, AppError> {
    if path.contains('\0') {
        return Err(path_error());
    }
    let path = Path::new(path);
    if path
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
        && sql_path(path)
    {
        Ok(path)
    } else {
        Err(path_error())
    }
}

fn kind(status: Status, options: [(Status, &'static str); 5]) -> Option<&'static str> {
    options
        .into_iter()
        .find_map(|(flag, label)| status.contains(flag).then_some(label))
}

impl GitWorkspace {
    pub fn discover(folder: &Path) -> Result<Self, AppError> {
        let folder = folder.canonicalize().map_err(|_| repo_error())?;
        let repo = Repository::open(&folder).map_err(|_| repo_error())?;
        let root = repo
            .workdir()
            .ok_or_else(repo_error)?
            .canonicalize()
            .map_err(|_| repo_error())?;
        if folder != root {
            return Err(repo_error());
        }
        Ok(Self { root })
    }

    fn repository(&self) -> Result<Repository, AppError> {
        let repo = Repository::open(&self.root).map_err(|_| repo_error())?;
        let root = repo
            .workdir()
            .ok_or_else(repo_error)?
            .canonicalize()
            .map_err(|_| repo_error())?;
        if root != self.root {
            return Err(repo_error());
        }
        Ok(repo)
    }

    pub fn snapshot(&self) -> Result<GitSnapshot, AppError> {
        let repo = self.repository()?;
        let head = repo.find_reference("HEAD").map_err(|_| repo_error())?;
        let branch = if let Some(target) = head.symbolic_target().map_err(|_| repo_error())? {
            target
                .strip_prefix("refs/heads/")
                .unwrap_or(target)
                .to_owned()
        } else {
            let id = head.target().ok_or_else(repo_error)?.to_string();
            format!("Detached {}", &id[..7])
        };
        let mut options = StatusOptions::new();
        options
            .include_untracked(true)
            .recurse_untracked_dirs(true)
            .exclude_submodules(true);
        let statuses = repo
            .statuses(Some(&mut options))
            .map_err(|_| repo_error())?;
        let mut files = statuses
            .iter()
            .filter_map(|entry| {
                let path = entry.path().ok()?;
                relative_sql(path).ok()?;
                let status = entry.status();
                Some(GitFile {
                    path: path.into(),
                    staged: kind(
                        status,
                        [
                            (Status::INDEX_NEW, "added"),
                            (Status::INDEX_MODIFIED, "modified"),
                            (Status::INDEX_DELETED, "deleted"),
                            (Status::INDEX_TYPECHANGE, "typeChanged"),
                            (Status::INDEX_RENAMED, "renamed"),
                        ],
                    ),
                    working: kind(
                        status,
                        [
                            (Status::WT_NEW, "untracked"),
                            (Status::WT_MODIFIED, "modified"),
                            (Status::WT_DELETED, "deleted"),
                            (Status::WT_TYPECHANGE, "typeChanged"),
                            (Status::WT_RENAMED, "renamed"),
                        ],
                    ),
                    conflicted: status.contains(Status::CONFLICTED),
                })
            })
            .filter(|entry| entry.staged.is_some() || entry.working.is_some() || entry.conflicted)
            .collect::<Vec<_>>();
        files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        let truncated = files.len() > MAX_FILES;
        files.truncate(MAX_FILES);
        Ok(GitSnapshot {
            root: self.root.to_string_lossy().into_owned(),
            branch,
            files,
            truncated,
        })
    }

    pub fn diff(&self, path: &str, layer: DiffLayer) -> Result<GitPatch, AppError> {
        let relative = relative_sql(path)?;
        let repo = self.repository()?;
        if self.root.join(relative).exists() {
            self.checked_worktree_path(relative)?;
        }
        let head = match repo.head() {
            Ok(head) => Some(head.peel_to_tree().map_err(|_| diff_error())?),
            Err(error) if error.code() == ErrorCode::UnbornBranch => None,
            Err(_) => return Err(diff_error()),
        };
        let index = repo.index().map_err(|_| diff_error())?;
        let mut options = DiffOptions::new();
        options
            .pathspec(path)
            .map_err(|_| diff_error())?
            .disable_pathspec_match(true)
            .ignore_submodules(true)
            .include_untracked(true)
            .recurse_untracked_dirs(true)
            .show_untracked_content(true)
            .context_lines(4)
            .max_size(2 * 1024 * 1024);
        let diff = match layer {
            DiffLayer::Staged => {
                repo.diff_tree_to_index(head.as_ref(), Some(&index), Some(&mut options))
            }
            DiffLayer::Working => repo.diff_index_to_workdir(Some(&index), Some(&mut options)),
        }
        .map_err(|_| diff_error())?;
        let mut bytes = Vec::new();
        let mut truncated = false;
        let mut lines = 0;
        let printed = diff.print(DiffFormat::Patch, |delta, _, line| {
            if ![delta.old_file().path(), delta.new_file().path()]
                .into_iter()
                .flatten()
                .any(|entry| entry == relative)
            {
                return true;
            }
            let prefixed = matches!(line.origin(), '+' | '-' | ' ');
            if lines == 2500
                || bytes.len() + line.content().len() + usize::from(prefixed) > MAX_DIFF_BYTES
            {
                truncated = true;
                return false;
            }
            lines += 1;
            if prefixed {
                bytes.push(line.origin() as u8);
            }
            bytes.extend_from_slice(line.content());
            true
        });
        if !truncated {
            printed.map_err(|_| diff_error())?;
        }
        Ok(GitPatch {
            text: String::from_utf8_lossy(&bytes).into_owned(),
            truncated,
        })
    }

    fn checked_worktree_path(&self, relative: &Path) -> Result<PathBuf, AppError> {
        let joined = self.root.join(relative);
        let meta = std::fs::symlink_metadata(&joined).map_err(|_| path_error())?;
        let path = joined.canonicalize().map_err(|_| path_error())?;
        if !meta.is_file() || !path.starts_with(&self.root) {
            return Err(path_error());
        }
        Ok(path)
    }

    pub fn open_sql(&self, path: &str) -> Result<PathBuf, AppError> {
        self.checked_worktree_path(relative_sql(path)?)
    }
}
