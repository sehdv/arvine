//! The tree a held `git commit` would land, found by running that commit against a throwaway
//! git directory: git computes it, and nothing is written to the real repository.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::git::output_with_timeout;
use crate::review::{commit_args, CommitArg};

const TIMEOUT: Duration = Duration::from_secs(30);

/// Diff options under which neither attributes nor config hide or rewrite a change.
pub const DIFF_FLAGS: [&str; 10] = [
    "--text",
    "--ignore-submodules=none",
    "--no-textconv",
    "--no-ext-diff",
    "--no-color",
    "--submodule=short",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "-M",
    "-U1000000",
];

/// A directory of our own under the system temp directory, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("arvine-commit-{}-{nanos}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir(&dir).map_err(|e| format!("temp dir: {e}"))?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(command: &mut Command) -> Result<String, String> {
    let out = output_with_timeout(command, TIMEOUT).map_err(|e| format!("run git: {e}"))?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    if !out.status.success() {
        let said = text(&out.stderr) + &text(&out.stdout);
        return Err(said.trim().to_string());
    }
    Ok(text(&out.stdout))
}

fn line(text: String) -> String {
    text.trim_end_matches(['\r', '\n']).to_string()
}

/// A path as git config and `-c` take it.
fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Copies a file or a directory; a missing source is skipped. Keeps the modification time,
/// which git compares to spot files changed since the index was written.
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let name = entry?.file_name();
            copy(&from.join(&name), &to.join(&name))?;
        }
    } else if from.is_file() {
        let modified = std::fs::metadata(from)?.modified()?;
        std::fs::copy(from, to)?;
        let file = std::fs::File::options().write(true).open(to)?;
        file.set_modified(modified)?;
    }
    Ok(())
}

/// `-p`, `--patch` or `--interactive` among the arguments after `commit`.
pub(crate) fn interactive(args: &[String]) -> bool {
    commit_args(args.iter().map(String::as_str)).any(|arg| match arg {
        CommitArg::Long(name) => name.starts_with("int") || name.starts_with("patc"),
        CommitArg::Short(flags) => flags.contains('p'),
        CommitArg::Path => false,
    })
}

/// What one `git commit` would land.
pub struct CommitTree {
    scratch: Scratch,
    cwd: PathBuf,
    /// The command's own options ahead of `commit`, and without those naming the repository.
    globals: Vec<String>,
    pinned: Vec<String>,
    env: Vec<(&'static str, PathBuf)>,
    branch: String,
    head: String,
    /// The tree of the new commit's first parent; the empty tree for a root commit.
    pub base: String,
    pub tree: String,
    /// A hook that may change what lands exists.
    pub hooked: bool,
}

impl CommitTree {
    /// Runs `args` (program excluded), typed in `cwd`, against a scratch git directory.
    /// `None` for an interactive commit, whose content is only chosen when it runs.
    pub fn new(cwd: &Path, args: &[String]) -> Result<Option<Self>, String> {
        let at = args
            .iter()
            .position(|a| a == "commit")
            .ok_or("not a git commit")?;
        if interactive(&args[at + 1..]) {
            return Ok(None);
        }
        let globals = args[..at].to_vec();
        let mut pinned = Vec::new();
        let mut words = globals.iter();
        while let Some(word) = words.next() {
            match word.as_str() {
                "--git-dir" | "--work-tree" => {
                    words.next();
                }
                "--bare" => {}
                w if w.starts_with("--git-dir=") || w.starts_with("--work-tree=") => {}
                "-C" | "-c" | "--config-env" | "--namespace" => {
                    pinned.push(word.clone());
                    pinned.extend(words.next().cloned());
                }
                _ => pinned.push(word.clone()),
            }
        }
        let mut this = Self {
            scratch: Scratch::new()?,
            cwd: cwd.to_path_buf(),
            globals,
            pinned,
            env: Vec::new(),
            branch: String::new(),
            head: String::new(),
            base: String::new(),
            tree: String::new(),
            hooked: false,
        };
        this.build(&args[at + 1..])?;
        Ok(Some(this))
    }

    /// Runs git on the real repository, as the command names it.
    fn real(&self, args: &[&str]) -> Result<String, String> {
        let mut command = Command::new("git");
        command
            .current_dir(&self.cwd)
            .args(&self.globals)
            .args(args);
        run(&mut command).map(line)
    }

    fn command(&self) -> Command {
        let mut command = Command::new("git");
        command
            .current_dir(&self.cwd)
            .args(&self.pinned)
            .env_remove("GIT_COMMON_DIR")
            .envs(self.env.iter().map(|(k, v)| (k, v)));
        command
    }

    /// Runs git on the scratch repository, which sees the new objects and the real ones.
    pub fn git(&self, args: &[&str]) -> Result<String, String> {
        run(self
            .command()
            .args(["-c", "core.quotepath=false"])
            .args(args))
    }

    /// `diff-tree` of what lands, with `format` choosing the output.
    pub fn diff(&self, format: &[&str]) -> Result<String, String> {
        let mut args = vec!["diff-tree", "-r"];
        args.extend(format);
        args.extend(DIFF_FLAGS);
        args.extend([self.base.as_str(), self.tree.as_str(), "--"]);
        self.git(&args)
    }

    /// Identifies the branch, the commit built on and the content that would land.
    pub fn snapshot(&self) -> String {
        let Self {
            branch,
            head,
            base,
            tree,
            ..
        } = self;
        format!("{branch}\n{head}\n{base}\n{tree}")
    }

    /// Once the real command ran: says which files differ from the reviewed tree.
    pub fn changed_after_commit(&self) -> Option<String> {
        let head = self.real(&["rev-parse", "-q", "--verify", "HEAD"]).ok()?;
        let tree = self.real(&["rev-parse", "-q", "--verify", "HEAD^{tree}"]);
        let tree = tree.ok().filter(|t| head != self.head && *t != self.tree)?;
        let args = ["diff-tree", "-r", "--name-only", "--ignore-submodules=none"];
        let names = self.git(&[&args[..], &[&self.tree, &tree]].concat());
        let names = names.map_or_else(|e| e, |n| n.lines().collect::<Vec<_>>().join(", "));
        Some(format!("a commit hook changed what landed: {names}"))
    }

    fn build(&mut self, rest: &[String]) -> Result<(), String> {
        let path = |me: &Self, what: &[&str]| {
            let args = [&["rev-parse", "--path-format=absolute"][..], what].concat();
            me.real(&args).map(PathBuf::from)
        };
        let git_dir = path(self, &["--absolute-git-dir"])?;
        let common = path(self, &["--git-common-dir"])?;
        let root = path(self, &["--show-toplevel"])?;
        let index = path(self, &["--git-path", "index"])?;
        let objects = path(self, &["--git-path", "objects"])?;
        // Both fail, and stay empty, on an unborn or detached HEAD.
        self.branch = self
            .real(&["symbolic-ref", "-q", "HEAD"])
            .unwrap_or_default();
        self.head = self
            .real(&["rev-parse", "-q", "--verify", "HEAD"])
            .unwrap_or_default();
        self.hooked = {
            let hooks = self
                .real(&["config", "--path", "core.hooksPath"])
                .map_or_else(|_| common.join("hooks"), |p| root.join(p));
            ["pre-commit", "prepare-commit-msg"]
                .iter()
                .any(|hook| hooks.join(hook).is_file())
        };

        let scratch = self.scratch.0.join("git");
        let no_hooks = self.scratch.0.join("hooks");
        let failed = |e: std::io::Error| format!("copy the repository: {e}");
        for dir in [&no_hooks, &scratch.join("objects"), &scratch.join("info")] {
            std::fs::create_dir_all(dir).map_err(failed)?;
        }
        std::fs::create_dir_all(scratch.join("refs")).map_err(failed)?;
        for name in [
            "packed-refs",
            "refs",
            "reftable",
            "info/exclude",
            "info/attributes",
        ] {
            copy(&common.join(name), &scratch.join(name)).map_err(failed)?;
        }
        let own = [
            "HEAD",
            "config.worktree",
            "info/sparse-checkout",
            "MERGE_HEAD",
            "MERGE_MODE",
            "MERGE_MSG",
            "SQUASH_MSG",
            "CHERRY_PICK_HEAD",
        ];
        for name in own {
            copy(&git_dir.join(name), &scratch.join(name)).map_err(failed)?;
        }
        // A split index keeps its shared half beside it.
        for entry in std::fs::read_dir(&git_dir).map_err(failed)?.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("sharedindex.") {
                copy(&entry.path(), &scratch.join(name)).map_err(failed)?;
            }
        }
        copy(&index, &scratch.join("index")).map_err(failed)?;

        // git reads the format and extensions only from the file itself, not from includes.
        let config = common.join("config");
        let file = slashed(&config);
        let format = self.real(&[
            "config",
            "--file",
            &file,
            "--get-regexp",
            r"^(core\.repositoryformatversion|extensions\.)",
        ]);
        let mut text = String::new();
        for entry in format.unwrap_or_default().lines() {
            let (key, value) = entry.split_once(' ').unwrap_or((entry, "true"));
            if let Some((section, name)) = key.split_once('.') {
                text += &format!("[{section}]\n\t{name} = {value}\n");
            }
        }
        let quoted = file.replace('"', "\\\"");
        text += &format!("[include]\n\tpath = \"{quoted}\"\n");
        std::fs::write(scratch.join("config"), text).map_err(failed)?;

        self.env = vec![
            ("GIT_DIR", scratch.clone()),
            ("GIT_WORK_TREE", root),
            ("GIT_INDEX_FILE", scratch.join("index")),
            ("GIT_OBJECT_DIRECTORY", scratch.join("objects")),
            ("GIT_ALTERNATE_OBJECT_DIRECTORIES", objects),
        ];
        self.commit(rest, &no_hooks)?;
        self.tree = line(self.git(&["rev-parse", "HEAD^{tree}"])?);
        self.base = match self.git(&["rev-parse", "-q", "--verify", "HEAD^1^{tree}"]) {
            Ok(tree) => line(tree),
            // Asked of git because the id differs between SHA-1 and SHA-256 repositories.
            Err(_) => line(self.git(&["hash-object", "-t", "tree", "--stdin"])?),
        };
        Ok(())
    }

    /// The user's own commit, with whatever could run code, prompt or refuse turned off.
    fn commit(&self, rest: &[String], no_hooks: &Path) -> Result<(), String> {
        let head = || self.git(&["rev-parse", "-q", "--verify", "HEAD"]).ok();
        let before = head();
        let end = rest.iter().position(|a| a == "--").unwrap_or(rest.len());
        let hooks = format!("core.hooksPath={}", slashed(no_hooks));
        let mut command = self.command();
        for config in [
            &hooks,
            "core.fsmonitor=false",
            "gc.auto=0",
            "maintenance.auto=false",
        ] {
            command.args(["-c", config]);
        }
        command
            .arg("commit")
            .args(&rest[..end])
            .args([
                "--no-verify",
                "--allow-empty",
                "--allow-empty-message",
                "--no-gpg-sign",
            ])
            .args(&rest[end..])
            .env("GIT_EDITOR", "true")
            .env("GIT_TERMINAL_PROMPT", "0");
        // The tree does not depend on who commits.
        for who in ["GIT_AUTHOR", "GIT_COMMITTER"] {
            command
                .env(format!("{who}_NAME"), "preview")
                .env(format!("{who}_EMAIL"), "preview@localhost");
        }
        run(&mut command).map_err(|e| format!("cannot review this commit: {e}"))?;
        if head() == before {
            return Err("cannot review a command that would not commit".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    fn repo() -> (tempfile::TempDir, impl Fn(&str) -> String) {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path().to_path_buf();
        let git = move |args: &str| {
            let mut command = Command::new("git");
            command.current_dir(&root).args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ]);
            line(run(command.args(words(args))).unwrap())
        };
        git("init -q -b main");
        std::fs::write(repo.path().join("a"), "one\n").unwrap();
        git("add a");
        git("commit -q -m base");
        (repo, git)
    }

    #[test]
    fn the_tree_is_the_one_the_real_commit_records_and_nothing_is_written() {
        for line in [
            "commit -m x",
            "commit -am x",
            "commit -m x -- a",
            "commit --amend -a --no-edit",
        ] {
            let (repo, git) = repo();
            std::fs::write(repo.path().join("a"), "two\n").unwrap();
            git("add a");
            let state = || {
                (
                    std::fs::read(repo.path().join(".git/index")).unwrap(),
                    git("count-objects -v"),
                    git("rev-parse HEAD"),
                )
            };
            let before = state();
            let got = CommitTree::new(repo.path(), &words(line)).unwrap().unwrap();
            let scratch = got.scratch.0.clone();
            assert_eq!(got.diff(&["--name-only"]).unwrap(), "a\n", "{line}");
            assert!(state() == before, "{line}");
            git(&line.replace("commit", "commit -q"));
            assert_eq!(git("rev-parse HEAD^{tree}"), got.tree, "{line}");
            drop(got);
            assert!(!scratch.exists(), "{line}");
        }
    }

    #[test]
    fn a_different_tree_after_the_commit_names_the_files() {
        let (repo, git) = repo();
        let got = CommitTree::new(repo.path(), &words("commit -m x"))
            .unwrap()
            .unwrap();
        assert_eq!(got.changed_after_commit(), None);
        std::fs::write(repo.path().join("b"), "extra\n").unwrap();
        git("add b");
        git("commit -q -m x");
        let warning = "a commit hook changed what landed: b";
        assert_eq!(got.changed_after_commit().as_deref(), Some(warning));
    }

    #[test]
    fn a_dry_run_and_an_interactive_commit_have_no_tree() {
        let (repo, _) = repo();
        assert!(CommitTree::new(repo.path(), &words("commit --short")).is_err());
        let interactive = CommitTree::new(repo.path(), &words("commit -p"));
        assert!(interactive.unwrap().is_none());
    }

    #[test]
    fn interactive_commits_are_detected() {
        for line in [
            "-p",
            "-ap",
            "--patch",
            "--interactive",
            "-m x --inter",
            "-q -pm x",
        ] {
            assert!(interactive(&words(line)), "{line}");
        }
        for line in [
            "-am x",
            "-m -p",
            "-mpatch",
            "-uno",
            "--pathspec-from-file=f",
            "-- -p",
        ] {
            assert!(!interactive(&words(line)), "{line}");
        }
    }
}
