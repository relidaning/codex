//! Detached checkouts. Merge in the object database before touching the caller's index.
use super::graph::safe;
use anyhow::{Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .current_dir(root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()?;
    ensure!(
        out.status.success(),
        "git {}: {} {}",
        args[0],
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    Ok(String::from_utf8(out.stdout)?.trim_end().to_owned())
}
pub(super) fn tracked_paths(root: &Path, filter: &str) -> Result<serde_json::Value> {
    let names = git(root, &["ls-files", "-z"])?;
    Ok(serde_json::json!(
        names
            .split_terminator('\0')
            .filter(|p| p.contains(filter))
            .take(200)
            .collect::<Vec<_>>()
    ))
}

pub(super) fn target(root: &Path) -> Result<String> {
    ensure!(
        git(root, &["rev-parse", "--show-toplevel"])? == root.to_string_lossy(),
        "start swarm at the Git root"
    );
    ensure!(
        git(
            root,
            &["status", "--porcelain", "--", ".", ":(exclude).swarm"]
        )
        .is_ok_and(|s| s.is_empty()),
        "commit or stash changes before /swarm"
    );
    ensure!(
        git(root, &["ls-files", "--", ".swarm"])?.is_empty(),
        ".swarm must be untracked"
    );
    git(root, &["rev-parse", "HEAD"])
}
pub(super) struct Tree {
    root: PathBuf,
    pub path: PathBuf,
    snapshot: PathBuf,
    base: String,
    accepted: bool,
}
impl Tree {
    pub fn new(root: &Path, dir: &Path, id: &str, base: &str) -> Result<Self> {
        let path = dir.join(format!("tree-{id}"));
        ensure!(path.to_str().is_some(), "worktree needs a UTF-8 path");
        git(
            root,
            &[
                "worktree",
                "add",
                "--detach",
                path.to_str().expect("UTF-8 run path"),
                base,
            ],
        )?;
        Ok(Self {
            root: root.into(),
            path,
            snapshot: dir.join(format!("{id}.patch")),
            base: base.into(),
            accepted: false,
        })
    }
    pub fn changes(&self) -> Result<(String, String)> {
        git(&self.path, &["add", "-A"])?;
        Ok((
            git(&self.path, &["diff", "--cached", "--name-only", "-z"])?,
            git(&self.path, &["diff", "--cached", "--stat"])?,
        ))
    }
    pub fn merge(&mut self, head: &str, id: &str) -> Result<String> {
        ensure!(target(&self.root)? == head, "target changed during swarm");
        let mut next = head.to_owned();
        if !self.changes()?.0.is_empty() {
            git(&self.path, &["commit", "-m", &format!("swarm: {id}")])?;
            let tip = git(&self.path, &["rev-parse", "HEAD"])?;
            let tree = git(&self.root, &["merge-tree", "--write-tree", head, &tip])?;
            next = git(
                &self.root,
                &[
                    "commit-tree",
                    &tree,
                    "-p",
                    head,
                    "-p",
                    &tip,
                    "-m",
                    &format!("Merge swarm task {id}"),
                ],
            )?;
            git(
                &self.root,
                &["merge", "--ff-only", "--no-overwrite-ignore", &next],
            )?;
        }
        self.accepted = true;
        Ok(next)
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        if !self.accepted {
            let snapshot = (|| -> Result<()> {
                git(&self.path, &["add", "-A"])?;
                let patch = git(&self.path, &["diff", "--binary", &self.base])?;
                fs::write(&self.snapshot, format!("{patch}\n"))?;
                Ok(())
            })();
            if let Err(error) = snapshot {
                tracing::error!(%error,"preserving swarm checkout after snapshot failure");
                return;
            }
        }
        if let Err(error) = git(
            &self.root,
            &[
                "worktree",
                "remove",
                "--force",
                self.path.to_str().expect("UTF-8 run path"),
            ],
        ) {
            tracing::error!(%error,"swarm cleanup failed");
        }
    }
}

pub(super) fn write(
    root: &Path,
    allowed: &[String],
    name: &str,
    contents: Option<&str>,
) -> Result<()> {
    ensure!(
        safe(name) && allowed.iter().any(|p| Path::new(name).starts_with(p)),
        "outside allowed paths"
    );
    let path = root.join(name);
    // Protect existing test suites even when a parent permits an entire source directory.
    let is_test = Path::new(name).iter().any(|part| {
        let part = part.to_string_lossy().to_ascii_lowercase();
        matches!(
            part.as_str(),
            "tests" | "test" | "__tests__" | "spec" | "specs"
        ) || part.starts_with("test_")
            || part.starts_with("tests.")
            || ["_test.", "_tests.", ".test.", ".spec."]
                .iter()
                .any(|suffix| part.contains(suffix))
    });
    if is_test {
        ensure!(
            git(
                root,
                &[
                    "--literal-pathspecs",
                    "ls-tree",
                    "--name-only",
                    "HEAD",
                    "--",
                    name
                ]
            )?
            .is_empty(),
            "existing test files are protected during swarm verification"
        );
    }
    let ignored = Command::new("git")
        .current_dir(root)
        .args(["check-ignore", "-q", "--", name])
        .status()?;
    ensure!(ignored.code() == Some(1), "ignored or invalid file");
    for p in path.ancestors().take_while(|p| *p != root) {
        ensure!(!p.is_symlink(), "symlink in path");
    }
    if let Some(text) = contents {
        fs::create_dir_all(path.parent().expect("relative file below checkout"))?;
        fs::write(path, text)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleanup_and_merge() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        git(root, &["init"])?;
        git(root, &["config", "user.name", "test"])?;
        git(root, &["config", "user.email", "test@example.org"])?;
        git(root, &["commit", "--allow-empty", "-m", "base"])?;
        fs::write(root.join("tests.rs"), "original")?;
        git(root, &["add", "tests.rs"])?;
        git(root, &["commit", "-m", "tests"])?;
        let dir = root.join(".swarm");
        fs::create_dir(&dir)?;
        let head = target(root)?;
        for id in ["bad", "good"] {
            let mut t = Tree::new(root, &dir, id, &head)?;
            let path = t.path.clone();
            write(&path, &["src".into()], "src/x", Some("ok"))?;
            assert!(write(&path, &["src".into()], "src/../x", Some("oops")).is_err());
            assert!(write(&path, &["tests.rs".into()], "tests.rs", Some("weakened")).is_err());
            if id == "good" {
                t.merge(&head, id)?;
            }
            drop(t);
            assert!(!path.exists());
        }
        assert!(fs::read_to_string(dir.join("bad.patch"))?.contains("+ok"));
        assert_eq!(fs::read_to_string(root.join("src/x"))?, "ok");
        let head = target(root)?;
        let mut left = Tree::new(root, &dir, "left", &head)?;
        let mut right = Tree::new(root, &dir, "right", &head)?;
        write(&left.path, &["src".into()], "src/x", Some("left"))?;
        write(&right.path, &["src".into()], "src/x", Some("right"))?;
        let next = left.merge(&head, "left")?;
        assert!(right.merge(&next, "right").is_err());
        drop((left, right));
        assert_eq!(target(root)?, next);
        assert_eq!(fs::read_to_string(root.join("src/x"))?, "left");
        assert!(fs::read_to_string(dir.join("right.patch"))?.contains("+right"));
        assert_eq!(git(root, &["worktree", "list"])?.lines().count(), 1);
        Ok(())
    }
}
