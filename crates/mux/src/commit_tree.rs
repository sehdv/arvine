//! The tree a held `git commit` would land, found by running that commit for real on a copy of
//! the index, with a hook that records the tree and aborts before anything else is written.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::git::output_with_timeout;
use crate::review::{commit_args, CommitArg};

const TIMEOUT: Duration = Duration::from_secs(30);

/// Diff options under which neither attributes nor config hide or rewrite a change.
pub const DIFF_FLAGS: [&str; 11] = [
    "--text",
    "--ignore-submodules=none",
    "--no-textconv",
    "--no-ext-diff",
    "--no-color",
    "--submodule=short",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "-M",
    "-l1000", // git's default, whatever `diff.renameLimit` says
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

/// A hook script just written can still be held open by a process another thread is spawning.
fn retry_busy(mut run: impl FnMut() -> Result<String, String>) -> Result<String, String> {
    for _ in 0..4 {
        match run() {
            Err(e) if e.to_lowercase().contains("text file busy") => {
                std::thread::sleep(Duration::from_millis(50));
            }
            done => return done,
        }
    }
    run()
}

/// Puts a file back as it was; `None` means it did not exist.
fn restore(path: &Path, saved: Option<Vec<u8>>) -> std::io::Result<()> {
    match saved {
        Some(bytes) => std::fs::write(path, bytes),
        None if path.exists() => std::fs::remove_file(path),
        None => Ok(()),
    }
}

fn line(text: String) -> String {
    text.trim_end_matches(['\r', '\n']).to_string()
}

/// A path as git config and `-c` take it.
fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Copies a file; a missing source is skipped. Keeps the modification time, which git compares
/// to spot files changed since the index was written.
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_file() {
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

/// Records the tree git is about to commit, then stops the commit.
const CAPTURE: &str = "#!/bin/sh\ngit write-tree > \"$ARVINE_TREE_OUT\"\nexit 1\n";

/// What one `git commit` would land.
pub struct CommitTree {
    cwd: PathBuf,
    /// The command's own options ahead of `commit`.
    globals: Vec<String>,
    branch: String,
    head: String,
    /// The tree of the new commit's first parent; the empty tree for a root commit.
    pub base: String,
    pub tree: String,
    /// A hook that may change what lands exists.
    pub hooked: bool,
}

impl CommitTree {
    /// Previews `args` (program excluded), typed in `cwd`.
    /// `None` for an interactive commit, whose content is only chosen when it runs.
    pub fn new(cwd: &Path, args: &[String]) -> Result<Option<Self>, String> {
        let at = args
            .iter()
            .position(|a| a == "commit")
            .ok_or("not a git commit")?;
        if interactive(&args[at + 1..]) {
            return Ok(None);
        }
        let mut this = Self {
            cwd: cwd.to_path_buf(),
            globals: args[..at].to_vec(),
            branch: String::new(),
            head: String::new(),
            base: String::new(),
            tree: String::new(),
            hooked: false,
        };
        this.build(&args[at + 1..])?;
        Ok(Some(this))
    }

    fn command(&self) -> Command {
        let mut command = Command::new("git");
        command.current_dir(&self.cwd).args(&self.globals);
        command
    }

    /// Runs git on the repository, as the command names it.
    pub fn git(&self, args: &[&str]) -> Result<String, String> {
        run(self
            .command()
            .args(["-c", "core.quotepath=false"])
            .args(args))
    }

    /// One line of output.
    fn read(&self, args: &[&str]) -> Result<String, String> {
        self.git(args).map(line)
    }

    fn path(&self, what: &[&str]) -> Result<PathBuf, String> {
        let args = [&["rev-parse", "--path-format=absolute"][..], what].concat();
        self.read(&args).map(PathBuf::from)
    }

    /// `diff-tree` of what lands, with `format` choosing the output.
    pub fn diff(&self, format: &[&str]) -> Result<String, String> {
        // No flag overrides this one, and it strips the space off blank context lines.
        let mut args = vec!["-c", "diff.suppressBlankEmpty=false", "diff-tree", "-r"];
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

    fn head_now(&self) -> String {
        // Fails, and stays empty, on an unborn HEAD.
        self.read(&["rev-parse", "-q", "--verify", "HEAD"])
            .unwrap_or_default()
    }

    /// Once the real command ran: says which files differ from the reviewed tree.
    pub fn changed_after_commit(&self) -> Option<String> {
        let head = self.head_now();
        let tree = self.read(&["rev-parse", "-q", "--verify", "HEAD^{tree}"]);
        let tree = tree.ok().filter(|t| head != self.head && *t != self.tree)?;
        let args = ["diff-tree", "-r", "--name-only", "--ignore-submodules=none"];
        let names = self.git(&[&args[..], &[&self.tree, &tree]].concat());
        let names = names.map_or_else(|e| e, |n| n.lines().collect::<Vec<_>>().join(", "));
        Some(format!("a commit hook changed what landed: {names}"))
    }

    fn build(&mut self, rest: &[String]) -> Result<(), String> {
        self.branch = self
            .read(&["symbolic-ref", "-q", "HEAD"])
            .unwrap_or_default();
        self.head = self.head_now();
        let amend =
            commit_args(rest.iter().map(String::as_str)).fold(false, |amend, arg| match arg {
                CommitArg::Long("amend") => true,
                CommitArg::Long("no-amend") => false,
                _ => amend,
            });
        let parent = if amend {
            "HEAD^1^{tree}"
        } else {
            "HEAD^{tree}"
        };
        self.base = match self.read(&["rev-parse", "-q", "--verify", parent]) {
            Ok(tree) => tree,
            // Asked of git because the id differs between SHA-1 and SHA-256 repositories.
            Err(_) => self.read(&["hash-object", "-t", "tree", "--stdin"])?,
        };

        // Hooks defined in config run whatever `core.hooksPath` says.
        let configured = self
            .git(&[
                "config",
                "--name-only",
                "--get-regexp",
                r"^hook\..*\.command$",
            ])
            .unwrap_or_default();
        let configured: Vec<&str> = configured
            .lines()
            .filter_map(|key| key.strip_prefix("hook.")?.strip_suffix(".command"))
            .collect();
        let common = self.path(&["--git-common-dir"])?;
        let root = self.path(&["--show-toplevel"])?;
        let hooks = self
            .read(&["config", "--path", "core.hooksPath"])
            .map_or_else(|_| common.join("hooks"), |p| root.join(p));
        self.hooked = !configured.is_empty()
            || ["pre-commit", "prepare-commit-msg"]
                .iter()
                .any(|hook| hooks.join(hook).is_file());

        self.tree = self.capture(rest, &configured)?;
        Ok(())
    }

    /// Runs the user's own commit up to `prepare-commit-msg`, which `--no-verify` cannot skip.
    fn capture(&self, rest: &[String], configured: &[&str]) -> Result<String, String> {
        let scratch = Scratch::new()?;
        let failed = |e: std::io::Error| format!("prepare the preview: {e}");
        let hook = scratch.0.join("prepare-commit-msg");
        std::fs::write(&hook, CAPTURE).map_err(failed)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&hook, mode).map_err(failed)?;
        }
        let index = scratch.0.join("index");
        copy(&self.path(&["--git-path", "index"])?, &index).map_err(failed)?;
        let out = scratch.0.join("tree");

        let mut command = self.command();
        let hooks = format!("core.hooksPath={}", slashed(&scratch.0));
        command.args(["-c", &hooks, "-c", "core.fsmonitor=false"]);
        for name in configured {
            command.args(["-c", &format!("hook.{name}.enabled=false")]);
        }
        let end = rest.iter().position(|a| a == "--").unwrap_or(rest.len());
        command
            .arg("commit")
            .args(&rest[..end])
            .arg("--allow-empty")
            .args(&rest[end..])
            .env("GIT_INDEX_FILE", &index)
            .env("ARVINE_TREE_OUT", slashed(&out))
            .env("GIT_EDITOR", "true")
            .env("GIT_TERMINAL_PROMPT", "0");
        // git writes the message file before the hook stops it.
        let message = self.path(&["--git-path", "COMMIT_EDITMSG"])?;
        let saved = match std::fs::read(&message) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(failed(e)),
        };
        let said = retry_busy(|| run(&mut command));
        restore(&message, saved).map_err(|e| format!("restore COMMIT_EDITMSG: {e}"))?;
        if self.head_now() != self.head {
            return Err("HEAD moved while the commit was previewed; check git log".into());
        }
        let tree = std::fs::read_to_string(&out).unwrap_or_default();
        match (tree.trim(), said) {
            ("", Ok(_)) => Err("cannot review a command that would not commit".into()),
            ("", Err(e)) => Err(format!("cannot review this commit: {e}")),
            (tree, _) => Ok(tree.to_string()),
        }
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
        git("config user.name t");
        git("config user.email t@t");
        std::fs::write(repo.path().join("a"), "one\n").unwrap();
        git("add a");
        git("commit -q -m base");
        (repo, git)
    }

    #[test]
    fn a_users_diff_settings_do_not_change_the_held_diff() {
        let (repo, git) = repo();
        let body = |i| {
            let lines = (0..20).map(|n| format!("file {i} line {n}\n"));
            lines.collect::<String>() + "\nend\n"
        };
        let put =
            |name: String, text: String| std::fs::write(repo.path().join(name), text).unwrap();
        for i in 0..2 {
            put(format!("old{i}"), body(i));
        }
        git("add .");
        git("commit -q -m files");
        for i in 0..2 {
            std::fs::remove_file(repo.path().join(format!("old{i}"))).unwrap();
            put(format!("new{i}"), body(i) + "more\n");
        }
        git("add -A");
        git("config diff.renameLimit 1");
        git("config diff.suppressBlankEmpty true");
        let tree = CommitTree::new(repo.path(), &words("commit -m x"));
        let diff = tree.unwrap().unwrap().diff(&["-p"]).unwrap();
        assert_eq!(diff.matches("\nrename from ").count(), 2, "{diff}");
        assert!(diff.contains("\n \n end\n"), "{diff}");
    }

    #[test]
    fn the_tree_is_the_one_the_real_commit_records_and_the_repository_is_untouched() {
        for line in [
            "commit -m x",
            "commit -am x",
            "commit -m x -- a",
            "commit --amend -a --no-edit",
            "commit --ame --no-verify -a -m x",
            "commit -m merged",
        ] {
            let (repo, git) = repo();
            let a = repo.path().join("a");
            if line.ends_with("merged") {
                git("checkout -q -b topic");
                std::fs::write(repo.path().join("b"), "b\n").unwrap();
                git("add b");
                git("commit -q -m b");
                git("checkout -q main");
                git("merge -q --no-commit --no-ff topic");
            }
            std::fs::write(&a, "two\n").unwrap();
            git("add a");
            std::fs::write(&a, "three\n").unwrap();
            let state = || {
                (
                    git("rev-parse HEAD"),
                    git("for-each-ref"),
                    git("reflog --all"),
                    git("ls-files -s"),
                    std::fs::read(repo.path().join(".git/MERGE_HEAD")).ok(),
                    git("status --porcelain"),
                    std::fs::read(&a).unwrap(),
                )
            };
            let before = state();
            let got = CommitTree::new(repo.path(), &words(line)).unwrap().unwrap();
            assert!(state() == before, "{line}");
            git(&line.replace("commit", "commit -q"));
            assert_eq!(git("rev-parse HEAD^{tree}"), got.tree, "{line}");
        }
    }

    #[test]
    fn a_preview_leaves_the_commit_message_file_as_it_was_also_when_it_fails() {
        let (repo, _) = repo();
        let message = repo.path().join(".git/COMMIT_EDITMSG");
        // `--short` fails as a dry run; both leave the file alone.
        for line in ["commit -m new", "commit --short"] {
            for saved in [Some("kept\n"), None] {
                restore(&message, saved.map(|s| s.into())).unwrap();
                let _ = CommitTree::new(repo.path(), &words(line));
                let got = std::fs::read_to_string(&message).ok();
                assert_eq!(got.as_deref(), saved, "{line}");
            }
        }
    }

    #[test]
    fn a_busy_hook_script_is_run_again() {
        let mut runs = 0;
        let got = retry_busy(|| {
            runs += 1;
            if runs < 3 {
                Err("cannot exec 'x': Text file busy".into())
            } else {
                Ok("done".into())
            }
        });
        assert_eq!((got.as_deref(), runs), (Ok("done"), 3));
        let mut runs = 0;
        let other = retry_busy(|| {
            runs += 1;
            Err("other".into())
        });
        assert!(other.is_err() && runs == 1);
    }

    #[test]
    fn a_configured_hook_is_not_run_and_is_noted() {
        let (repo, git) = repo();
        git("config hook.own.command false");
        git("config hook.own.event prepare-commit-msg");
        let got = CommitTree::new(repo.path(), &words("commit -m x"));
        assert!(got.unwrap().unwrap().hooked);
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
