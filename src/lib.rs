//! quilt — patch-series stack manager for the SigmaOS Debian-compat
//! layer (inspired by Debian's quilt patch workflow).
//!
//! Manages a `patches/` directory containing a `series` file (the
//! ordered list of all patches) and `.pc/` state tracking which
//! patches are currently applied. `push`/`pop` apply/reverse patches
//! via the system `patch` binary and keep `.pc/series` in sync —
//! the same on-disk contract quilt uses, so series files produced
//! here are interchangeable with quilt-managed trees.
// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Errors produced by quilt operations.
#[derive(Debug)]
pub enum QlError {
    /// Filesystem failure.
    Io(std::io::Error),
    /// Missing `patches/series` file or empty patch name.
    NoSeries(PathBuf),
    /// Patch named in `series` has no backing file.
    MissingPatch(String),
    /// No patch left to push / nothing applied to pop.
    StackEmpty(&'static str),
    /// `patch` subprocess failed; carries its stderr.
    PatchFailed(String),
    /// Series ordering violation (applied list isn't a prefix).
    BadState(String),
}

impl fmt::Display for QlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QlError::Io(e) => write!(f, "{e}"),
            QlError::NoSeries(p) => write!(f, "no series file: {}", p.display()),
            QlError::MissingPatch(n) => write!(f, "patch file missing: {n}"),
            QlError::StackEmpty(m) => write!(f, "{m}"),
            QlError::PatchFailed(e) => write!(f, "patch failed: {e}"),
            QlError::BadState(m) => write!(f, "bad quilt state: {m}"),
        }
    }
}

impl std::error::Error for QlError {}

impl From<std::io::Error> for QlError {
    fn from(e: std::io::Error) -> Self {
        QlError::Io(e)
    }
}

/// Parse a `series` file: one patch name per line, `#` comments and
/// blank lines skipped. Names may not contain whitespace.
pub fn parse_series(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.to_string())
        .collect()
}

/// A quilt working tree rooted at `root` (the directory `patch`
/// runs in). `patches_dir` defaults to `<root>/patches`,
/// `pc_dir` to `<root>/.pc`.
#[derive(Debug, Clone)]
pub struct Quilt {
    /// Tree root (where `patch -p1` executes).
    pub root: PathBuf,
    /// Directory holding `series` + patch files.
    pub patches_dir: PathBuf,
    /// Directory holding applied-stack state.
    pub pc_dir: PathBuf,
}

impl Quilt {
    /// Open a quilt tree with default `patches/` and `.pc/` layout.
    pub fn open(root: &Path) -> Self {
        Quilt {
            root: root.to_path_buf(),
            patches_dir: root.join("patches"),
            pc_dir: root.join(".pc"),
        }
    }

    /// Custom layout (honors `QUILT_PATCHES`/`QUILT_PC` style splits).
    pub fn with_dirs(root: &Path, patches_dir: &Path, pc_dir: &Path) -> Self {
        Quilt {
            root: root.to_path_buf(),
            patches_dir: patches_dir.to_path_buf(),
            pc_dir: pc_dir.to_path_buf(),
        }
    }

    fn series_path(&self) -> PathBuf {
        self.patches_dir.join("series")
    }

    fn pc_series_path(&self) -> PathBuf {
        self.pc_dir.join("series")
    }

    /// All patches in series order.
    pub fn series(&self) -> Result<Vec<String>, QlError> {
        let text = fs::read_to_string(self.series_path())
            .map_err(|_| QlError::NoSeries(self.series_path()))?;
        Ok(parse_series(&text))
    }

    /// Currently applied patches (prefix of `series`).
    pub fn applied(&self) -> Result<Vec<String>, QlError> {
        let path = self.pc_series_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let text = fs::read_to_string(path)?;
        Ok(parse_series(&text))
    }

    /// Topmost applied patch name, if any.
    pub fn top(&self) -> Result<Option<String>, QlError> {
        Ok(self.applied()?.last().cloned())
    }

    /// Next unapplied patch in series order.
    pub fn next(&self) -> Result<Option<String>, QlError> {
        let all = self.series()?;
        let applied = self.applied()?;
        self.check_prefix(&all, &applied)?;
        Ok(all.get(applied.len()).cloned())
    }

    /// Validate that `applied` is a strict prefix of `all`.
    fn check_prefix(&self, all: &[String], applied: &[String]) -> Result<(), QlError> {
        if applied.len() > all.len() || !all.starts_with(applied) {
            return Err(QlError::BadState(format!(
                "applied stack {:?} is not a prefix of series {:?}",
                applied, all
            )));
        }
        Ok(())
    }

    /// Apply the next patch in the series via `patch -p1`.
    /// Returns the applied patch name.
    pub fn push(&self) -> Result<String, QlError> {
        let name = self
            .next()?
            .ok_or(QlError::StackEmpty("no patches left to push"))?;
        let patch_file = self.patches_dir.join(&name);
        if !patch_file.exists() {
            return Err(QlError::MissingPatch(name));
        }
        run_patch(&self.root, &patch_file, false)?;
        self.record_applied(&name, true)?;
        Ok(name)
    }

    /// Reverse-apply the topmost patch via `patch -p1 -R`.
    /// Returns the popped patch name.
    pub fn pop(&self) -> Result<String, QlError> {
        let applied = self.applied()?;
        let name = applied
            .last()
            .cloned()
            .ok_or(QlError::StackEmpty("no patches applied to pop"))?;
        let patch_file = self.patches_dir.join(&name);
        run_patch(&self.root, &patch_file, true)?;
        self.record_applied(&name, false)?;
        Ok(name)
    }

    /// Push (apply) every remaining patch in series order.
    /// Returns names applied, in order.
    pub fn push_all(&self) -> Result<Vec<String>, QlError> {
        let mut done = Vec::new();
        while self.next()?.is_some() {
            done.push(self.push()?);
        }
        Ok(done)
    }

    /// Pop (reverse) every applied patch, top-down.
    /// Returns names popped, in order.
    pub fn pop_all(&self) -> Result<Vec<String>, QlError> {
        let mut done = Vec::new();
        while self.top()?.is_some() {
            done.push(self.pop()?);
        }
        Ok(done)
    }

    /// Create a new patch: appends `name` to `series` and creates an
    /// empty patch file. Like `quilt new` before editing.
    pub fn create(&self, name: &str) -> Result<(), QlError> {
        validate_name(name)?;
        fs::create_dir_all(&self.patches_dir)?;
        let series_path = self.series_path();
        let mut lines = if series_path.exists() {
            fs::read_to_string(&series_path)?
        } else {
            String::new()
        };
        if !lines.is_empty() && !lines.ends_with('\n') {
            lines.push('\n');
        }
        lines.push_str(name);
        lines.push('\n');
        fs::write(&series_path, lines)?;
        let patch_path = self.patches_dir.join(name);
        if !patch_path.exists() {
            fs::write(&patch_path, b"")?;
        }
        Ok(())
    }

    /// Remove `name` from `series` (and `.pc/series` if applied —
    /// caller must pop it first for a clean tree).
    pub fn delete(&self, name: &str) -> Result<(), QlError> {
        self.remove_from_series_file(&self.series_path(), name)?;
        let pc = self.pc_series_path();
        if pc.exists() {
            self.remove_from_series_file(&pc, name)?;
        }
        let patch_path = self.patches_dir.join(name);
        if patch_path.exists() {
            fs::remove_file(patch_path)?;
        }
        Ok(())
    }

    /// Rename a patch in `series` and on disk.
    pub fn rename(&self, old: &str, new: &str) -> Result<(), QlError> {
        validate_name(new)?;
        self.rename_in_series_file(&self.series_path(), old, new)?;
        let pc = self.pc_series_path();
        if pc.exists() {
            self.rename_in_series_file(&pc, old, new)?;
        }
        fs::rename(self.patches_dir.join(old), self.patches_dir.join(new))?;
        Ok(())
    }

    /// Import a patch file: copies `src` into `patches/` as `name`
    /// and appends to `series`.
    pub fn import(&self, name: &str, src: &Path) -> Result<(), QlError> {
        validate_name(name)?;
        fs::create_dir_all(&self.patches_dir)?;
        fs::copy(src, self.patches_dir.join(name))?;
        let mut lines = if self.series_path().exists() {
            fs::read_to_string(self.series_path())?
        } else {
            String::new()
        };
        if !lines.is_empty() && !lines.ends_with('\n') {
            lines.push('\n');
        }
        lines.push_str(name);
        lines.push('\n');
        fs::write(self.series_path(), lines)?;
        Ok(())
    }

    /// Names present in `series` but missing their patch file.
    pub fn missing(&self) -> Result<Vec<String>, QlError> {
        let mut out = Vec::new();
        for name in self.series()? {
            if !self.patches_dir.join(&name).exists() {
                out.push(name);
            }
        }
        Ok(out)
    }

    /// Patch names in `series` that are not applied yet.
    pub fn unapplied(&self) -> Result<Vec<String>, QlError> {
        let all = self.series()?;
        let applied = self.applied()?;
        self.check_prefix(&all, &applied)?;
        Ok(all[applied.len()..].to_vec())
    }

    /// Set membership sanity check used by tests/consumers.
    pub fn series_set(&self) -> Result<BTreeSet<String>, QlError> {
        Ok(self.series()?.into_iter().collect())
    }

    fn record_applied(&self, name: &str, push: bool) -> Result<(), QlError> {
        fs::create_dir_all(&self.pc_dir)?;
        let mut applied = self.applied()?;
        if push {
            applied.push(name.to_string());
        } else {
            applied.pop();
        }
        let text = applied.join("\n") + if applied.is_empty() { "" } else { "\n" };
        fs::write(self.pc_series_path(), text)?;
        Ok(())
    }

    fn remove_from_series_file(&self, path: &Path, name: &str) -> Result<(), QlError> {
        if !path.exists() {
            return Ok(());
        }
        let text = fs::read_to_string(path)?;
        let parsed = parse_series(&text);
        let kept: Vec<&str> = parsed
            .iter()
            .map(|s| s.as_str())
            .filter(|s| *s != name)
            .collect();
        fs::write(
            path,
            kept.join("\n") + if kept.is_empty() { "" } else { "\n" },
        )?;
        Ok(())
    }

    fn rename_in_series_file(&self, path: &Path, old: &str, new: &str) -> Result<(), QlError> {
        if !path.exists() {
            return Ok(());
        }
        let text = fs::read_to_string(path)?;
        let kept: Vec<String> = parse_series(&text)
            .iter()
            .map(|s| if s == old { new.to_string() } else { s.clone() })
            .collect();
        fs::write(
            path,
            kept.join("\n") + if kept.is_empty() { "" } else { "\n" },
        )?;
        Ok(())
    }
}

/// Patch names must be single path components (no `/`, `\`, `..`).
fn validate_name(name: &str) -> Result<(), QlError> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name == "."
        || name == ".."
        || name.chars().any(char::is_whitespace)
    {
        return Err(QlError::BadState(format!("invalid patch name: {name:?}")));
    }
    Ok(())
}

/// Run `patch -p1 [--forward] -i <file>` (or `-R` for reverse) in `dir`.
fn run_patch(dir: &Path, patch_file: &Path, reverse: bool) -> Result<(), QlError> {
    let mut cmd = Command::new("patch");
    cmd.arg("-p1").arg("--forward").arg("-s").arg("-i");
    cmd.arg(patch_file);
    if reverse {
        cmd.arg("-R");
    }
    let out = cmd.current_dir(dir).output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Err(QlError::PatchFailed(if stderr.is_empty() {
            stdout
        } else {
            stderr
        }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> (tempfile::TempDir, Quilt) {
        let d = tempfile::tempdir().unwrap();
        let q = Quilt::open(d.path());
        fs::create_dir_all(&q.patches_dir).unwrap();
        (d, q)
    }

    fn seed(q: &Quilt, names: &[&str]) {
        let text = names.join("\n") + "\n";
        fs::write(q.series_path(), text).unwrap();
        for n in names {
            fs::write(q.patches_dir.join(n), format!("diff for {n}\n")).unwrap();
        }
    }

    #[test]
    fn parse_series_skips_comments() {
        let s = parse_series("# header\n\nfoo.patch\n  bar.patch  \n# tail\n");
        assert_eq!(s, vec!["foo.patch", "bar.patch"]);
    }

    #[test]
    fn series_and_stack_state() {
        let (_d, q) = tree();
        seed(&q, &["a.patch", "b.patch", "c.patch"]);
        assert_eq!(q.series().unwrap(), vec!["a.patch", "b.patch", "c.patch"]);
        assert_eq!(q.applied().unwrap(), Vec::<String>::new());
        assert_eq!(q.next().unwrap().as_deref(), Some("a.patch"));
        assert_eq!(
            q.unapplied().unwrap(),
            vec!["a.patch", "b.patch", "c.patch"]
        );
    }

    #[test]
    fn create_appends_to_series() {
        let (_d, q) = tree();
        q.create("one.patch").unwrap();
        q.create("two.patch").unwrap();
        assert_eq!(q.series().unwrap(), vec!["one.patch", "two.patch"]);
        assert!(q.patches_dir.join("one.patch").exists());
        assert!(q.patches_dir.join("two.patch").exists());
    }

    #[test]
    fn delete_and_rename() {
        let (_d, q) = tree();
        seed(&q, &["a.patch", "b.patch"]);
        q.rename("a.patch", "aa.patch").unwrap();
        assert_eq!(q.series().unwrap(), vec!["aa.patch", "b.patch"]);
        assert!(q.patches_dir.join("aa.patch").exists());
        q.delete("aa.patch").unwrap();
        assert_eq!(q.series().unwrap(), vec!["b.patch"]);
        assert!(!q.patches_dir.join("aa.patch").exists());
    }

    #[test]
    fn import_copies_and_appends() {
        let (d, q) = tree();
        let src = d.path().join("ext.patch");
        fs::write(&src, "external diff\n").unwrap();
        q.import("imported.patch", &src).unwrap();
        assert_eq!(q.series().unwrap(), vec!["imported.patch"]);
        assert_eq!(
            fs::read_to_string(q.patches_dir.join("imported.patch")).unwrap(),
            "external diff\n"
        );
    }

    #[test]
    fn missing_detects_absent_files() {
        let (_d, q) = tree();
        fs::write(q.series_path(), "a.patch\nb.patch\n").unwrap();
        fs::write(q.patches_dir.join("a.patch"), "x\n").unwrap();
        assert_eq!(q.missing().unwrap(), vec!["b.patch"]);
    }

    #[test]
    fn bad_names_rejected() {
        let (_d, q) = tree();
        assert!(q.create("../evil").is_err());
        assert!(q.create("a b.patch").is_err());
        assert!(q.create("").is_err());
        assert!(q.create("ok.patch").is_ok());
    }

    #[test]
    fn push_pop_require_patch_binary_and_real_patch() {
        // full push/pop cycle against a real patch(1) if available
        if Command::new("patch").arg("--version").output().is_err() {
            return; // patch(1) not installed — skip live test
        }
        let d = tempfile::tempdir().unwrap();
        let q = Quilt::open(d.path());
        fs::create_dir_all(&q.patches_dir).unwrap();
        fs::write(d.path().join("file.txt"), "line1\nline2\nline3\n").unwrap();
        // create patch: line2 -> LINE2
        let diff =
            "--- a/file.txt\n+++ b/file.txt\n@@ -1,3 +1,3 @@\n line1\n-line2\n+LINE2\n line3\n";
        fs::write(q.patches_dir.join("change.patch"), diff).unwrap();
        fs::write(q.series_path(), "change.patch\n").unwrap();

        assert_eq!(q.push().unwrap(), "change.patch");
        assert_eq!(
            fs::read_to_string(d.path().join("file.txt")).unwrap(),
            "line1\nLINE2\nline3\n"
        );
        assert_eq!(q.top().unwrap().as_deref(), Some("change.patch"));
        assert!(q.next().unwrap().is_none());

        assert_eq!(q.pop().unwrap(), "change.patch");
        assert_eq!(
            fs::read_to_string(d.path().join("file.txt")).unwrap(),
            "line1\nline2\nline3\n"
        );
        assert!(q.top().unwrap().is_none());
    }

    #[test]
    fn pop_empty_errors() {
        let (_d, q) = tree();
        seed(&q, &["a.patch"]);
        assert!(matches!(q.pop(), Err(QlError::StackEmpty(_))));
    }

    #[test]
    fn push_missing_file_errors() {
        let (_d, q) = tree();
        fs::write(q.series_path(), "ghost.patch\n").unwrap();
        assert!(matches!(q.push(), Err(QlError::MissingPatch(_))));
    }

    #[test]
    fn prefix_violation_detected() {
        let (_d, q) = tree();
        seed(&q, &["a.patch", "b.patch"]);
        // forge .pc/series claiming b applied without a
        fs::create_dir_all(&q.pc_dir).unwrap();
        fs::write(q.pc_series_path(), "b.patch\n").unwrap();
        assert!(matches!(q.next(), Err(QlError::BadState(_))));
    }
}
