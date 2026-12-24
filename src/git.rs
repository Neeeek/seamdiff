//! Everything that talks to git: which files changed and their two versions.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::unicode::{decode_name, name_bytes};
use anyhow::{Context, Result, anyhow, bail};

pub const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// The most lines a text search returns.
pub const GREP_MAX: usize = 1000;
/// The longest line of a search result kept, in bytes.
const GREP_LINE_MAX: usize = 4096;

/// A line found by a text search.
#[derive(Clone, Debug, PartialEq)]
pub struct GrepHit {
    pub path: String,
    /// From 1.
    pub line: usize,
    pub text: String,
}

/// What a text search found: the first `GREP_MAX` lines, and whether there
/// were more.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grep {
    pub hits: Vec<GrepHit>,
    pub more: bool,
    /// What git said about files it could not read: the lines found are not
    /// all there are.
    pub warning: Option<String>,
}

/// What a fetch of the base brought: the ref fetched, such as
/// `origin/main`, and the files a merge with it would conflict in (`None`
/// where git cannot tell).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fetched {
    pub base: String,
    pub conflicts: Option<Trial>,
}

/// What a trial merge found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trial {
    /// The paths in the merged tree that hold conflicts, sorted: what is
    /// counted and named.
    pub files: Vec<String>,
    /// Every path of this side a conflict involves: the same, and also the
    /// name a file has here when the base renamed it, or the folder in the
    /// way of a file.
    pub here: Vec<String>,
}

/// How long `--fetch` waits for the remote.
const FETCH_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Unmerged,
    Untracked,
    /// Not changed: opened from the project tree to be read.
    Unchanged,
}

impl FileStatus {
    fn from_code(c: char) -> FileStatus {
        match c {
            'A' => FileStatus::Added,
            'D' => FileStatus::Deleted,
            'R' => FileStatus::Renamed,
            'C' => FileStatus::Copied,
            'T' => FileStatus::TypeChanged,
            'U' => FileStatus::Unmerged,
            _ => FileStatus::Modified,
        }
    }

    /// As said of a file: "2 modified".
    pub fn name(self) -> &'static str {
        match self {
            FileStatus::Modified => "modified",
            FileStatus::Added => "added",
            FileStatus::Deleted => "deleted",
            FileStatus::Renamed => "renamed",
            FileStatus::Copied => "copied",
            FileStatus::TypeChanged => "of another type",
            FileStatus::Unmerged => "unmerged",
            FileStatus::Untracked => "untracked",
            FileStatus::Unchanged => "unchanged",
        }
    }

    pub fn has_left(self) -> bool {
        match self {
            FileStatus::Added
            | FileStatus::Untracked
            | FileStatus::Copied
            | FileStatus::Unchanged => false,
            FileStatus::Modified
            | FileStatus::Deleted
            | FileStatus::Renamed
            | FileStatus::TypeChanged
            | FileStatus::Unmerged => true,
        }
    }

    pub fn has_right(self) -> bool {
        match self {
            FileStatus::Deleted => false,
            FileStatus::Modified
            | FileStatus::Added
            | FileStatus::Renamed
            | FileStatus::Copied
            | FileStatus::TypeChanged
            | FileStatus::Unmerged
            | FileStatus::Untracked
            | FileStatus::Unchanged => true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ChangedFile {
    /// Path on the right side (the left one for deletions), relative to the root.
    pub path: String,
    /// Path on the left side.
    pub old_path: String,
    pub status: FileStatus,
}

/// One side of a comparison.
#[derive(Clone, Debug)]
pub enum Source {
    Rev {
        rev: String,
        label: String,
    },
    Index,
    Worktree,
    /// A plain file outside of git (`--files a b`).
    File(PathBuf),
}

impl Source {
    pub fn label(&self) -> String {
        match self {
            Source::Rev { label, .. } => label.clone(),
            Source::Index => "Staged".into(),
            Source::Worktree => "Working tree".into(),
            Source::File(p) => crate::herdr::tilde(p),
        }
    }
}

/// What the viewer compares.
#[derive(Clone, Debug)]
pub struct Spec {
    pub left: Source,
    pub right: Source,
    /// Arguments for `git diff --name-status` that list exactly these changes.
    pub list_args: Vec<String>,
    pub include_untracked: bool,
}

pub enum Content {
    Text(String),
    Missing,
    Binary(u64),
    TooLarge(u64),
    Error(String),
}

#[derive(Clone)]
pub struct Repo {
    pub root: PathBuf,
}

/// A name for git or the disk: its own bytes (see `unicode::decode_name`).
fn os_name(s: &str) -> OsString {
    OsString::from_vec(name_bytes(s))
}

/// A file of ours that goes when it is dropped (with git's lock beside it).
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let mut lock = self.0.clone().into_os_string();
        lock.push(".lock");
        let _ = fs::remove_file(lock);
    }
}

/// A git command for the repository at `dir`.
///
/// The repository is not trusted: its `.git/config` may come from an archive
/// or from an agent. `core.fsmonitor` would run a command from it on every
/// comparison with the working tree; it is only a speed-up, so it is off.
/// (Clean filters stay: git-lfs depends on them, like `git status` does.)
/// Its hooks never run.
fn git_cmd(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.current_dir(dir)
        .args(["-c", "core.quotepath=off"])
        .args(["-c", "core.fsmonitor=false"])
        .args(["-c", "core.hooksPath=/dev/null"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        // A partial clone may go to its remote for a file: git must not
        // ask for a password over the review.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    // Unit tests run git as the viewer does, not with the settings of
    // whoever runs them.
    #[cfg(test)]
    c.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    c
}

impl Repo {
    pub fn discover(cwd: &Path) -> Result<Repo> {
        let out = git_cmd(cwd)
            .args(["rev-parse", "--show-toplevel"])
            .output()
            .context("failed to run git")?;
        if !out.status.success() {
            // git's reason, unless it is the plain one (dubious ownership,
            // a bare repository, inside .git).
            let err = String::from_utf8_lossy(&out.stderr);
            let first = err.lines().next().unwrap_or_default();
            let why = first.strip_prefix("fatal: ").unwrap_or(first).trim();
            if why.is_empty() || why.starts_with("not a git repository") {
                bail!("not a git repository: {}", cwd.display());
            }
            bail!("{}: {why}", cwd.display());
        }
        // Only the newline: a folder's name may end in a blank.
        let mut root = out.stdout;
        if root.last() == Some(&b'\n') {
            root.pop();
        }
        Ok(Repo {
            root: PathBuf::from(OsString::from_vec(root)),
        })
    }

    fn run(&self, args: &[&str]) -> Result<(bool, Vec<u8>, String)> {
        let out = git_cmd(&self.root)
            .args(args.iter().map(|a| os_name(a)))
            .output()
            .context("failed to run git")?;
        Ok((
            out.status.success(),
            out.stdout,
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        let (ok, out, err) = self.run(args)?;
        if !ok {
            bail!("git {}: {}", args.join(" "), err);
        }
        Ok(decode_name(&out))
    }

    /// A copy of the index, with the same time, so that git judges the
    /// files' times against it as against the index itself.
    fn index_copy(&self) -> Option<TempFile> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let (ok, out, _) = self.run(&["rev-parse", "--git-path", "index"]).ok()?;
        if !ok {
            return None;
        }
        let index = self.root.join(String::from_utf8_lossy(&out).trim());
        let modified = fs::metadata(&index).ok()?.modified().ok()?;
        let n = N.fetch_add(1, Ordering::Relaxed);
        let copy = TempFile(
            std::env::temp_dir().join(format!("seamdiff-index-{}-{n}", std::process::id())),
        );
        fs::copy(&index, &copy.0).ok()?;
        File::options()
            .write(true)
            .open(&copy.0)
            .ok()?
            .set_modified(modified)
            .ok()?;
        Some(copy)
    }

    /// The best common ancestor of `a` and `b`; git says nothing when
    /// there is none, so the error says it.
    fn merge_base(&self, a: &str, b: &str) -> Result<String> {
        let (ok, out, err) = self.run(&["merge-base", a, b])?;
        match (ok, err.is_empty()) {
            (true, _) => Ok(String::from_utf8_lossy(&out).trim().to_string()),
            (false, true) => bail!("{b} has no commit in common with {a}"),
            (false, false) => bail!("git merge-base {a} {b}: {err}"),
        }
    }

    fn resolve(&self, rev: &str) -> Option<String> {
        let tree = format!("{rev}^{{tree}}");
        let (ok, _, _) = self.run(&["rev-parse", "--verify", "-q", &tree]).ok()?;
        if !ok {
            return None;
        }
        let (ok, out, _) = self.run(&["rev-parse", "--verify", "-q", rev]).ok()?;
        ok.then(|| String::from_utf8_lossy(&out).trim().to_string())
    }

    fn short(&self, sha: &str) -> String {
        self.git(&["rev-parse", "--short", sha])
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| sha.chars().take(8).collect())
    }

    fn rev_source(&self, sha: &str, display: &str) -> Source {
        let short = self.short(sha);
        let label = if display == short || display.is_empty() {
            short
        } else {
            format!("{display} ({short})")
        };
        Source::Rev {
            rev: sha.to_string(),
            label,
        }
    }

    /// The branch checked out, if one is.
    pub fn current_branch(&self) -> Option<String> {
        let s = self.git(&["symbolic-ref", "-q", "--short", "HEAD"]).ok()?;
        Some(s.trim().to_string())
    }

    /// What origin's HEAD points to, such as `origin/main`, if it is set.
    fn origin_head(&self) -> Option<String> {
        let s = self
            .git(&["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"])
            .ok()?;
        let s = s.trim();
        (!s.is_empty()).then(|| s.to_string())
    }

    /// The branch new work is usually compared against: what origin's HEAD
    /// points to, else main or master, origin's copy before the local one
    /// (which is often behind).
    fn default_branch(&self) -> Option<String> {
        // origin's HEAD may name a branch that is gone (renamed on the
        // remote, then pruned): then the list below.
        let head = self.origin_head().filter(|h| self.resolve(h).is_some());
        head.or_else(|| {
            ["origin/main", "origin/master", "main", "master"]
                .into_iter()
                .find(|b| self.resolve(b).is_some())
                .map(str::to_string)
        })
    }

    /// The `--branch` comparison: merge base with the default branch ↔
    /// working tree.
    pub fn branch_spec(&self) -> Result<Spec> {
        let base_ref = self.default_branch().ok_or_else(|| {
            anyhow!("cannot find the default branch (origin/main, main or master)")
        })?;
        let tip = self
            .resolve(&base_ref)
            .ok_or_else(|| anyhow!("unknown revision: {base_ref}"))?;
        let base = self.merge_base(&base_ref, "HEAD")?;
        let tip_short = (tip != base).then(|| self.short(&tip));
        Ok(Spec {
            left: Source::Rev {
                label: base_label(&self.short(&base), &base_ref, tip_short.as_deref()),
                rev: base.clone(),
            },
            right: Source::Worktree,
            list_args: vec![base],
            include_untracked: true,
        })
    }

    /// The branch `--fetch` brings from origin: the one origin's HEAD points
    /// to, else main or master, whichever is known here.
    fn fetch_branch(&self) -> Option<String> {
        if let Some(h) = self.origin_head()
            && let Some(b) = h.strip_prefix("origin/")
        {
            return Some(b.to_string());
        }
        ["main", "master"]
            .into_iter()
            .find(|b| self.resolve(&format!("origin/{b}")).is_some())
            .or_else(|| {
                ["main", "master"]
                    .into_iter()
                    .find(|b| self.resolve(b).is_some())
            })
            .map(str::to_string)
    }

    /// Fetches the default branch from origin, for `--fetch`; Ok names the
    /// ref it updated, Err says in a few words why it could not.
    ///
    /// Unlike everything else here this talks to the network and writes to
    /// the repository (one remote-tracking ref), so it runs only when asked
    /// and as little of the repository's own setup as fetching allows: no
    /// hooks, no `ext::` transports, no submodules, no tags, no FETCH_HEAD,
    /// no prompts. It has no terminal either (a new session), so ssh or a
    /// credential helper cannot ask for a password over the viewer's screen;
    /// keys from an agent and stored credentials still work.
    /// Fetches the base, then tries a merge with it (`conflicts`).
    pub fn fetch_and_try_merge(&self) -> std::result::Result<Fetched, String> {
        let base = self.fetch_base()?;
        let conflicts = self.conflicts(&format!("refs/remotes/{base}"));
        Ok(Fetched { base, conflicts })
    }

    /// The files a merge of `HEAD` with `base` would conflict in, by a trial
    /// merge (`git merge-tree`, git 2.38 or later). It touches no branch,
    /// index or file; it only adds the merged versions to the object store,
    /// as a fetch adds what it brings. `None` where git cannot tell (an older
    /// git, no commit yet).
    pub fn conflicts(&self, base: &str) -> Option<Trial> {
        let out = git_cmd(&self.root)
            .args(["merge-tree", "--write-tree", "--name-only", "-z"])
            .args(["HEAD", base])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        // 0: it merges cleanly, 1: with conflicts.
        if !matches!(out.status.code(), Some(0 | 1)) {
            return None;
        }
        // The merged tree, then the conflicted paths. Without the tree it is
        // git saying it could not merge at all (1 too).
        let mut parts = out.stdout.split(|&b| b == 0);
        let tree = parts.next().unwrap_or_default();
        if tree.is_empty() || !tree.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        // The conflicted paths, up to an empty field; then the messages,
        // each: a count, that many paths, its kind, its text.
        let mut files: Vec<String> = parts
            .by_ref()
            .take_while(|p| !p.is_empty())
            .map(decode_name)
            .collect();
        files.sort();
        files.dedup();
        let mut here = files.clone();
        while let Some(n) = parts.next() {
            let Ok(n) = String::from_utf8_lossy(n).parse::<usize>() else {
                break;
            };
            let paths: Vec<String> = parts.by_ref().take(n).map(decode_name).collect();
            let kind = parts.next().unwrap_or_default();
            parts.next(); // the text
            if kind.starts_with(b"CONFLICT") {
                here.extend(paths);
            }
        }
        // A file the base renamed: here it has its old name.
        if !files.is_empty()
            && let Ok(mb) = self.merge_base("HEAD", base)
            && let Ok(out) = self.git(&[
                "diff",
                "--name-status",
                "-z",
                "-M",
                "--no-ext-diff",
                &mb,
                base,
                "--",
            ])
        {
            let mut parts = out.split('\0');
            while let Some(st) = parts.next() {
                if st.starts_with('R') {
                    let old = parts.next().unwrap_or_default();
                    let new = parts.next().unwrap_or_default();
                    if files.iter().any(|f| f == new) {
                        here.push(old.to_string());
                    }
                } else if st.starts_with('C') {
                    parts.next();
                    parts.next();
                } else if !st.is_empty() {
                    parts.next();
                }
            }
        }
        here.sort();
        here.dedup();
        Some(Trial { files, here })
    }

    pub fn fetch_base(&self) -> std::result::Result<String, String> {
        let (ok, _, _) = self
            .run(&["remote", "get-url", "origin"])
            .map_err(|e| e.to_string())?;
        if !ok {
            return Err("no remote named origin".into());
        }
        let branch = self
            .fetch_branch()
            .ok_or("cannot tell which branch to fetch")?;
        let refspec = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
        let mut cmd = git_cmd(&self.root);
        cmd.args(["-c", "protocol.ext.allow=never"])
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(["fetch", "--quiet", "--no-tags", "--no-recurse-submodules"])
            .args(["--no-write-fetch-head", "origin", &refspec])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        // An alarm of its own as well, which outlives exec: if the review
        // ends first, nobody is left to stop a fetch that hangs.
        // SAFETY: setsid and alarm are async-signal-safe and touch no memory.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                libc::alarm(FETCH_TIMEOUT.as_secs() as libc::c_uint + 5);
                Ok(())
            });
        }
        let mut child = cmd.spawn().map_err(|e| format!("cannot run git: {e}"))?;
        let mut stderr = child.stderr.take();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut s = String::new();
            if let Some(e) = stderr.as_mut() {
                let _ = e.read_to_string(&mut s);
            }
            let _ = tx.send(s);
        });
        let deadline = Instant::now() + FETCH_TIMEOUT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
                Ok(None) => {
                    // git leads its own process group: ssh goes with it.
                    // SAFETY: plain syscall on a process group we started.
                    unsafe {
                        libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
                    }
                    let _ = child.wait();
                    return Err("timed out".into());
                }
                Err(e) => return Err(e.to_string()),
            }
        };
        if status.success() {
            return Ok(format!("origin/{branch}"));
        }
        // A daemon git started (a credential cache) may hold the pipe open.
        let err = rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
        Err(git_error(&err).unwrap_or_else(|| format!("git fetch failed ({status})")))
    }

    /// Turns command line arguments into a comparison:
    /// * nothing: HEAD ↔ working tree (staged, unstaged and untracked changes)
    /// * `--staged`: HEAD ↔ index
    /// * `--branch`: merge-base with the default branch ↔ working tree
    /// * `rev`: rev ↔ working tree
    /// * `a b` or `a..b`: a ↔ b; `a...b`: merge-base(a, b) ↔ b
    pub fn spec(&self, revs: &[String], staged: bool, branch: bool) -> Result<Spec> {
        let (head, head_rev) = match self.resolve("HEAD") {
            Some(sha) => (self.rev_source(&sha, "HEAD"), sha),
            None => {
                let empty = self.git(&["hash-object", "-t", "tree", "/dev/null"])?;
                let rev = empty.trim().to_string();
                let head = Source::Rev {
                    rev: rev.clone(),
                    label: "(no commits)".into(),
                };
                (head, rev)
            }
        };

        if staged {
            return Ok(Spec {
                left: head,
                right: Source::Index,
                list_args: vec!["--cached".into(), head_rev],
                include_untracked: false,
            });
        }

        if branch {
            return self.branch_spec();
        }

        let (a, b, merge_base) = match revs {
            [] => {
                return Ok(Spec {
                    left: head,
                    right: Source::Worktree,
                    list_args: vec![head_rev],
                    include_untracked: true,
                });
            }
            [one] => {
                if let Some((a, b)) = one.split_once("...") {
                    (a.to_string(), Some(b.to_string()), true)
                } else if let Some((a, b)) = one.split_once("..") {
                    (a.to_string(), Some(b.to_string()), false)
                } else {
                    (one.clone(), None, false)
                }
            }
            [a, b] => (a.clone(), Some(b.clone()), false),
            _ => bail!("expected at most two revisions"),
        };
        let a = if a.is_empty() { "HEAD".to_string() } else { a };
        let a_sha = self
            .resolve(&a)
            .ok_or_else(|| anyhow!("unknown revision: {a}"))?;

        let Some(b) = b else {
            return Ok(Spec {
                left: self.rev_source(&a_sha, &a),
                right: Source::Worktree,
                list_args: vec![a_sha],
                include_untracked: false,
            });
        };
        let b = if b.is_empty() { "HEAD".to_string() } else { b };
        let b_sha = self
            .resolve(&b)
            .ok_or_else(|| anyhow!("unknown revision: {b}"))?;
        let (left_sha, left_name) = if merge_base {
            let mb = self
                .merge_base(&a_sha, &b_sha)
                .map_err(|_| anyhow!("{a} and {b} have no commit in common"))?;
            (mb, format!("merge-base {a}"))
        } else {
            (a_sha, a)
        };
        Ok(Spec {
            left: self.rev_source(&left_sha, &left_name),
            right: self.rev_source(&b_sha, &b),
            list_args: vec![left_sha, b_sha],
            include_untracked: false,
        })
    }

    pub fn changes(&self, spec: &Spec) -> Result<Vec<ChangedFile>> {
        let mut args = vec!["diff", "--name-status", "-z", "-M", "--no-ext-diff"];
        args.extend(spec.list_args.iter().map(String::as_str));
        args.push("--");
        // Against the working tree, `git diff` refreshes the index and
        // writes it back: here it does that to a copy, so the repository's
        // own index is never written (an agent's `git add` would find it
        // locked).
        let copy = match spec.right {
            Source::Worktree => self.index_copy(),
            _ => None,
        };
        let out = match &copy {
            Some(c) => {
                let mut cmd = git_cmd(&self.root);
                cmd.args(["-c", "core.splitIndex=false"])
                    .args(args.iter().map(|a| os_name(a)))
                    .env("GIT_INDEX_FILE", &c.0);
                let out = cmd.output().context("failed to run git")?;
                if !out.status.success() {
                    let err = String::from_utf8_lossy(&out.stderr);
                    bail!("git {}: {}", args.join(" "), err.trim());
                }
                decode_name(&out.stdout)
            }
            None => self.git(&args)?,
        };
        let mut parts = out.split('\0');
        let mut files = Vec::new();
        while let Some(st) = parts.next() {
            let Some(code) = st.chars().next() else {
                continue;
            };
            let status = FileStatus::from_code(code);
            if matches!(status, FileStatus::Renamed | FileStatus::Copied) {
                let old_path = parts.next().unwrap_or_default().to_string();
                let path = parts.next().unwrap_or_default().to_string();
                files.push(ChangedFile {
                    path,
                    old_path,
                    status,
                });
            } else {
                let path = parts.next().unwrap_or_default().to_string();
                files.push(ChangedFile {
                    old_path: path.clone(),
                    path,
                    status,
                });
            }
        }
        if spec.include_untracked {
            let out = self.git(&["ls-files", "--others", "--exclude-standard", "-z"])?;
            // A repository of its own inside comes as `nested/`: a folder,
            // named without the slash, like a submodule.
            for p in out
                .split('\0')
                .map(|p| p.strip_suffix('/').unwrap_or(p))
                .filter(|p| !p.is_empty())
            {
                // Deleted in the index and back in the working tree: one
                // file with both sides, changed, not two.
                if let Some(f) = files
                    .iter_mut()
                    .find(|f| f.path == p && f.status == FileStatus::Deleted)
                {
                    f.status = FileStatus::Modified;
                    continue;
                }
                files.push(ChangedFile {
                    path: p.to_string(),
                    old_path: p.to_string(),
                    status: FileStatus::Untracked,
                });
            }
        }
        Ok(files)
    }

    /// Every file of the project in `src`, the version under review: what
    /// git tracks there and, in the working tree, the untracked files it
    /// does not ignore. Sorted, each once.
    pub fn all_files(&self, src: &Source, untracked: bool) -> Result<Vec<String>> {
        let out = match src {
            Source::Worktree if untracked => self.git(&[
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ])?,
            Source::Worktree => self.git(&["ls-files", "-z", "--cached"])?,
            Source::Index => self.git(&["ls-files", "-z", "--cached"])?,
            Source::Rev { rev, .. } => self.git(&["ls-tree", "-r", "-z", "--name-only", rev])?,
            Source::File(_) => String::new(),
        };
        Ok(project_paths(&out))
    }

    /// The `git grep` that looks for `query` (as it is, not a pattern) in
    /// `src`; `None` where there is nothing to look in. The repository's
    /// own settings could change what it prints (`grep.column`) or make it
    /// fail (`submodule.recurse` with `--untracked`): they are overridden.
    fn grep_command(&self, src: &Source, untracked: bool, query: &str) -> Option<Command> {
        let mut c = git_cmd(&self.root);
        // -i folds Cyrillic and other letters only in a UTF-8 locale. A
        // partial clone would fetch every file it lacks from its remote, with
        // the remote's settings (core.sshCommand) from the repository.
        c.env("LC_ALL", "C.UTF-8")
            .env("GIT_NO_LAZY_FETCH", "1")
            .args(["-c", "grep.column=false", "grep", "-n", "-I", "-z", "-F"])
            .args(["--no-color", "--no-textconv", "--no-recurse-submodules"])
            .arg("--full-name");
        if !query.chars().any(char::is_uppercase) {
            c.arg("-i");
        }
        match src {
            Source::Worktree if untracked => c.args(["--untracked", "--exclude-standard"]),
            Source::Worktree => &mut c,
            Source::Index => c.arg("--cached"),
            Source::Rev { .. } => &mut c,
            Source::File(_) => return None,
        };
        c.arg("-e").arg(query);
        if let Source::Rev { rev, .. } = src {
            c.arg(rev);
        }
        c.arg("--");
        Some(c)
    }

    /// Looks for `query` in the files of `src`, the version under review.
    /// Stops early, killing git, when `stop` is set.
    pub fn grep(
        &self,
        src: &Source,
        untracked: bool,
        query: &str,
        stop: &AtomicBool,
    ) -> std::result::Result<Grep, String> {
        let query = query.lines().next().unwrap_or_default();
        let Some(mut cmd) = self
            .grep_command(src, untracked, query)
            .filter(|_| !query.is_empty())
        else {
            return Ok(Grep::default());
        };
        let prefix = match src {
            Source::Rev { rev, .. } => format!("{rev}:"),
            _ => String::new(),
        };
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run git: {e}"))?;
        let stdout = child.stdout.take();
        let mut stderr = child.stderr.take();
        // The start of what git says, and the rest read to nowhere: a pipe
        // closed early would stop git (warnings on unreadable files can run
        // long).
        let err = thread::spawn(move || {
            let mut said = Vec::new();
            if let Some(e) = stderr.as_mut() {
                let _ = e.take(4096).read_to_end(&mut said);
                let _ = std::io::copy(e, &mut std::io::sink());
            }
            String::from_utf8_lossy(&said).into_owned()
        });
        // Read in a thread of its own, so that a search taking long can be
        // stopped between lines.
        let (tx, rx) = mpsc::channel();
        let reader = thread::spawn(move || {
            if let Some(out) = stdout {
                let mut r = BufReader::new(out);
                while let Some(hit) = read_hit(&mut r) {
                    if tx.send(hit).is_err() {
                        break;
                    }
                }
            }
        });
        let mut found = Grep::default();
        let mut killed = false;
        let mut stopped = false;
        loop {
            if stop.load(Ordering::Relaxed) {
                let _ = child.kill();
                killed = true;
                stopped = true;
                break;
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(mut hit) => {
                    if found.hits.len() == GREP_MAX {
                        found.more = true;
                        let _ = child.kill();
                        killed = true;
                        break;
                    }
                    if let Some(p) = hit.path.strip_prefix(&prefix) {
                        hit.path = p.to_string();
                    }
                    found.hits.push(hit);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        drop(rx);
        let status = child.wait().map_err(|e| e.to_string())?;
        let _ = reader.join();
        let err = err.join().unwrap_or_default();
        if stopped {
            // Not all of it: nobody waits for this answer.
            return Err("stopped".into());
        }
        // 0: found, 1: not found; either may come with complaints about
        // files git could not read.
        if killed || status.success() || status.code() == Some(1) {
            found.warning = git_error(&err);
            return Ok(found);
        }
        Err(git_error(&err).unwrap_or_else(|| format!("git grep failed ({status})")))
    }

    /// The file's mode in `src` (`0o100644`, `0o100755`, `0o120000` for a
    /// symbolic link), as git records it.
    pub fn mode(&self, src: &Source, path: &str) -> Option<u32> {
        let spec = format!(":(literal){path}");
        let out = match src {
            Source::Worktree => {
                let m = fs::symlink_metadata(self.root.join(os_name(path))).ok()?;
                use std::os::unix::fs::PermissionsExt;
                return Some(if m.file_type().is_symlink() {
                    0o120000
                } else if m.permissions().mode() & 0o111 != 0 {
                    0o100755
                } else {
                    0o100644
                });
            }
            Source::Index => self.git(&["ls-files", "-s", "-z", "--", &spec]).ok()?,
            Source::Rev { rev, .. } => self.git(&["ls-tree", "-z", rev, "--", &spec]).ok()?,
            Source::File(_) => return None,
        };
        u32::from_str_radix(out.split_whitespace().next()?, 8).ok()
    }

    /// What tells the two versions of each of `files` compared by `spec` (a
    /// revision and the working tree): their modes and git's hashes of what
    /// they hold. A file it cannot tell, such as a submodule, is left out.
    pub fn versions(&self, spec: &Spec, files: &[&ChangedFile]) -> HashMap<String, String> {
        let (Source::Rev { rev, .. }, Source::Worktree) = (&spec.left, &spec.right) else {
            return HashMap::new();
        };
        let literal;
        let mut ls = vec!["ls-tree", "-r", "-z", rev];
        if let [f] = files {
            literal = format!(":(literal){}", f.old_path);
            ls.extend(["--", &literal]);
        }
        let Ok(out) = self.git(&ls) else {
            return HashMap::new();
        };
        // `<mode> <type> <hash>\t<path>` each.
        let left: HashMap<&str, &str> = out
            .split('\0')
            .filter_map(|l| l.split_once('\t'))
            .map(|(id, path)| (path, id))
            .collect();
        let regular: Vec<&str> = files
            .iter()
            .filter(|f| f.status.has_right())
            .map(|f| f.path.as_str())
            .filter(|p| fs::symlink_metadata(self.root.join(os_name(p))).is_ok_and(|m| m.is_file()))
            .collect();
        let hashes = self.hash_files(&regular);
        let version = |f: &ChangedFile| {
            let l = match f.status.has_left() {
                true => left.get(f.old_path.as_str())?,
                false => "-",
            };
            if !f.status.has_right() {
                return Some(format!("{l} -"));
            }
            let r = match hashes.get(f.path.as_str()) {
                Some(hash) => hash.clone(),
                None => fs::read_link(self.root.join(os_name(&f.path)))
                    .ok()?
                    .display()
                    .to_string(),
            };
            let mode = self.mode(&spec.right, &f.path)?;
            Some(format!("{l} {mode:o} {r}"))
        };
        files
            .iter()
            .filter_map(|f| Some((f.path.clone(), version(f)?)))
            .collect()
    }

    /// git's hashes of what the regular files `paths` of the working tree
    /// hold, as they are: no filter runs.
    fn hash_files<'a>(&self, paths: &[&'a str]) -> HashMap<&'a str, String> {
        let hash = |some: &[&'a str]| -> Option<Vec<String>> {
            // Absolute, so none reads as an option or as a quoted name.
            let mut list = Vec::new();
            for p in some {
                list.extend(self.root.join(os_name(p)).into_os_string().into_vec());
                list.push(b'\n');
            }
            let mut child = git_cmd(&self.root)
                .args(["hash-object", "--no-filters", "--stdin-paths"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let mut stdin = child.stdin.take()?;
            // Beside the reading: git answers while it is still being asked.
            let asking = thread::spawn(move || {
                let _ = stdin.write_all(&list);
            });
            let out = child.wait_with_output().ok()?;
            let _ = asking.join();
            let found: Vec<String> = String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::to_string)
                .collect();
            (out.status.success() && found.len() == some.len()).then_some(found)
        };
        // One git for all of them; one each if some file stops it (it went
        // meanwhile, or may not be read). A newline in a name ends it there.
        let (plain, _): (Vec<&str>, Vec<&str>) = paths.iter().partition(|p| !p.contains('\n'));
        if plain.is_empty() {
            return HashMap::new();
        }
        match hash(&plain) {
            Some(found) => plain.into_iter().zip(found).collect(),
            None => plain
                .into_iter()
                .filter_map(|p| Some((p, hash(&[p])?.pop()?)))
                .collect(),
        }
    }

    /// Whether `path` is in the index in several versions, a merge's
    /// conflict not resolved yet.
    fn unmerged(&self, path: &str) -> bool {
        let spec = format!(":(literal){path}");
        self.git(&["ls-files", "-u", "-z", "--", &spec])
            .is_ok_and(|out| !out.is_empty())
    }

    pub fn read(&self, src: &Source, path: &str) -> Content {
        match src {
            Source::Worktree => read_file(&self.root.join(os_name(path))),
            Source::File(p) => read_file(p),
            Source::Index | Source::Rev { .. } => {
                let spec = match src {
                    Source::Rev { rev, .. } => format!("{rev}:{path}"),
                    // Stage 0 by name: `:0:x` alone would be read as
                    // stage 0 of `x`.
                    _ => format!(":0:{path}"),
                };
                // Ask for the size first, so a huge blob is never loaded.
                if let Ok((true, out, _)) = self.run(&["cat-file", "-s", &spec])
                    && let Ok(size) = String::from_utf8_lossy(&out).trim().parse::<u64>()
                    && size > MAX_FILE_BYTES
                {
                    return Content::TooLarge(size);
                }
                match self.run(&["cat-file", "blob", &spec]) {
                    Ok((true, bytes, _)) => classify(bytes),
                    Ok((false, _, err)) => match self.git(&["cat-file", "-t", &spec]) {
                        Ok(t) if t.trim() == "commit" => Content::Error("Submodule".into()),
                        _ if matches!(src, Source::Index) && self.unmerged(path) => Content::Error(
                            "Unmerged: resolve the conflict and stage the file".into(),
                        ),
                        _ => unread(&err),
                    },
                    Err(e) => Content::Error(e.to_string()),
                }
            }
        }
    }
}

/// The left label of a branch review: the merge base and the ref it came
/// from, with the ref's own tip when it has moved on since.
fn base_label(base: &str, from: &str, tip: Option<&str>) -> String {
    match tip {
        Some(tip) => format!("base {base} ({from} @ {tip})"),
        None => format!("base {base} ({from})"),
    }
}

/// The line of git's complaint worth showing: the first that says what
/// went wrong (ssh's own comes before git's "fatal:"), without the prefix,
/// shortened.
fn git_error(stderr: &str) -> Option<String> {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let line = lines
        .iter()
        .find(|l| {
            ["ssh: ", "fatal: ", "error: "]
                .iter()
                .any(|p| l.starts_with(p))
        })
        .or(lines.last())?;
    let line = ["fatal: ", "error: "]
        .iter()
        .find_map(|p| line.strip_prefix(p))
        .unwrap_or(line);
    let mut s: String = line.chars().take(120).collect();
    if line.chars().count() > 120 {
        s.push('…');
    }
    Some(s)
}

pub fn read_file(p: &Path) -> Content {
    let meta = match fs::symlink_metadata(p) {
        Ok(m) => m,
        Err(_) => return Content::Missing,
    };
    if meta.file_type().is_symlink() {
        return match fs::read_link(p) {
            Ok(t) => Content::Text(t.display().to_string()),
            Err(e) => Content::Error(e.to_string()),
        };
    }
    if meta.is_dir() {
        return Content::Error("Submodule or directory".into());
    }
    // A FIFO or a device would block or never end.
    if !meta.is_file() {
        return Content::Error("Not a regular file".into());
    }
    if meta.len() > MAX_FILE_BYTES {
        return Content::TooLarge(meta.len());
    }
    // The file may grow while it is read: read no more than the limit.
    let mut bytes = Vec::new();
    match File::open(p).and_then(|f| f.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)) {
        Ok(_) => classify(bytes),
        Err(e) => Content::Error(e.to_string()),
    }
}

fn classify(bytes: Vec<u8>) -> Content {
    let len = bytes.len() as u64;
    if len > MAX_FILE_BYTES {
        return Content::TooLarge(len);
    }
    if bytes[..bytes.len().min(8000)].contains(&0) {
        return Content::Binary(len);
    }
    match String::from_utf8(bytes) {
        Ok(s) => Content::Text(s),
        Err(e) => Content::Text(String::from_utf8_lossy(e.as_bytes()).into_owned()),
    }
}

/// Splits text into lines the way git counts them: a trailing newline does
/// not start another line, and CR of CRLF endings is dropped.
pub fn split_lines(s: &str) -> Vec<String> {
    if s.is_empty() {
        return Vec::new();
    }
    let body = s.strip_suffix('\n').unwrap_or(s);
    body.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect()
}

/// One line of `git grep -n -z`: `path\0line\0text\n`; a long text is cut.
fn read_hit(r: &mut impl BufRead) -> Option<GrepHit> {
    let path = decode_name(&read_field(r, 0, usize::MAX)?);
    let line = String::from_utf8_lossy(&read_field(r, 0, 32)?)
        .trim()
        .parse()
        .ok()?;
    let text = read_field(r, b'\n', GREP_LINE_MAX)?;
    // A character cut in two is replaced, the rest kept; the CR of a CRLF
    // line goes, as in the file view.
    let text = String::from_utf8_lossy(text.strip_suffix(b"\r").unwrap_or(&text)).into_owned();
    Some(GrepHit { path, line, text })
}

/// Why git could not give a version: there is none (the file is not in
/// it), or it could not be read, which is said rather than shown as an
/// empty file (a partial clone with its remote out of reach, a damaged
/// object, an unmerged file).
fn unread(err: &str) -> Content {
    if err.contains("does not exist") || err.is_empty() {
        return Content::Missing;
    }
    let first = err.lines().next().unwrap_or_default();
    let why = first.strip_prefix("fatal: ").unwrap_or(first);
    Content::Error(format!("Cannot read this version: {why}"))
}

/// Reads up to `end` and past it, keeping the first `keep` bytes: a line
/// of a huge file is not held whole. `None` at the end of the output.
fn read_field(r: &mut impl BufRead, end: u8, keep: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut any = false;
    loop {
        let buf = r.fill_buf().ok()?;
        if buf.is_empty() {
            return any.then_some(out);
        }
        any = true;
        let (n, done) = match buf.iter().position(|&b| b == end) {
            Some(i) => (i, true),
            None => (buf.len(), false),
        };
        let room = keep.saturating_sub(out.len());
        out.extend_from_slice(&buf[..n.min(room)]);
        r.consume(if done { n + 1 } else { n });
        if done {
            return Some(out);
        }
    }
}

/// The paths in the output of `git ls-files -z` / `ls-tree -z`: without the
/// slash a repository inside ends with, each once (a conflict lists a path
/// for each stage), sorted.
fn project_paths(out: &str) -> Vec<String> {
    let mut paths: Vec<String> = out
        .split('\0')
        .map(|p| p.strip_suffix('/').unwrap_or(p))
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_read_in_small_pieces() {
        // A reader that hands out a few bytes at a time: a field spans many.
        let long = "x".repeat(GREP_LINE_MAX + 500);
        let out = format!("a.txt\x007\x00{long}\nb.txt\x0012\x00short\n");
        let mut r = BufReader::with_capacity(7, out.as_bytes());
        let first = read_hit(&mut r).unwrap();
        assert_eq!((first.path.as_str(), first.line), ("a.txt", 7));
        assert_eq!(first.text.len(), GREP_LINE_MAX);
        let second = read_hit(&mut r).unwrap();
        assert_eq!(
            (second.path.as_str(), second.line, second.text.as_str()),
            ("b.txt", 12, "short")
        );
        assert!(read_hit(&mut r).is_none());
    }

    #[test]
    fn grep_lines() {
        let out = b"src/cart.ts\x001\x00let total = 1;\nweird\nname:x.md\x0012\x00a\xffb\n";
        let mut r = &out[..];
        assert_eq!(
            read_hit(&mut r),
            Some(GrepHit {
                path: "src/cart.ts".into(),
                line: 1,
                text: "let total = 1;".into()
            })
        );
        let hit = read_hit(&mut r).unwrap();
        assert_eq!((hit.path.as_str(), hit.line), ("weird\nname:x.md", 12));
        assert_eq!(hit.text, "a\u{fffd}b");
        assert_eq!(read_hit(&mut r), None);

        let long = [b"a.txt\x007\x00".as_slice(), &[b'x'; 5000], b"\n"].concat();
        assert_eq!(read_hit(&mut &long[..]).unwrap().text.len(), GREP_LINE_MAX);
    }

    #[test]
    fn project_paths_are_clean() {
        let out = "nested/\0src/new.ts\0a b.txt\0f.txt\0f.txt\0f.txt\0docs/we:ird.md\0\0";
        assert_eq!(
            project_paths(out),
            ["a b.txt", "docs/we:ird.md", "f.txt", "nested", "src/new.ts"]
        );
    }

    #[test]
    fn base_labels() {
        assert_eq!(
            base_label("3f2c1a9", "origin/main", None),
            "base 3f2c1a9 (origin/main)"
        );
        assert_eq!(
            base_label("3f2c1a9", "origin/main", Some("a01e18e")),
            "base 3f2c1a9 (origin/main @ a01e18e)"
        );
    }

    #[test]
    fn fetch_errors() {
        assert_eq!(git_error(""), None);
        assert_eq!(
            git_error("fatal: unable to access 'https://x/': Could not resolve host: x\n\n"),
            Some("unable to access 'https://x/': Could not resolve host: x".into())
        );
        assert_eq!(
            git_error(&"e".repeat(200)).map(|s| s.chars().count()),
            Some(121)
        );
        let ssh = "ssh: Could not resolve hostname x: Name or service not known\n\
                   fatal: Could not read from remote repository.\n\n\
                   Please make sure you have the correct access rights\n\
                   and the repository exists.\n";
        assert_eq!(
            git_error(ssh),
            Some("ssh: Could not resolve hostname x: Name or service not known".into())
        );
    }

    #[test]
    fn splits_like_git() {
        assert_eq!(split_lines(""), Vec::<String>::new());
        assert_eq!(split_lines("a"), vec!["a"]);
        assert_eq!(split_lines("a\n"), vec!["a"]);
        assert_eq!(split_lines("a\r\nb\r\n"), vec!["a", "b"]);
        assert_eq!(split_lines("\n"), vec![""]);
        assert_eq!(split_lines("a\n\nb"), vec!["a", "", "b"]);
    }
}
