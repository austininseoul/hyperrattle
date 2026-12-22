//! File-system access policy for one engine session.
//!
//! Every engine, CLI, and MCP operation that reads or writes a file checks [`IoPolicy`].
//! - In **unrestricted** mode (desktop app and default CLI), paths resolve normally.
//! - In **confined** mode (MCP server and CLI `--automation-read-root` / `--automation-write-root`),
//!   reads are restricted to `read_roots` and writes to `write_roots`, defending against `..`
//!   traversal, prefix collisions, symbolic link escapes, and dangling symlinks.
//! - Writes are atomic: bytes are written to a unique temporary file in the target directory,
//!   synced to disk, and renamed into place so crashes never leave partial files and a symlink
//!   at the target path is replaced instead of followed.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// File-system read and write confinement policy for a RattleFX session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IoPolicy {
    confined: bool,
    read_roots: Vec<PathBuf>,
    write_roots: Vec<PathBuf>,
}

impl IoPolicy {
    /// Unrestricted policy for the desktop application and default CLI usage.
    pub fn unrestricted() -> Self {
        Self::default()
    }

    /// Confined policy with one read root and one write root.
    /// Both roots must be absolute paths of existing directories.
    pub fn confined(read_root: &Path, write_root: &Path) -> Result<Self, String> {
        Ok(Self { confined: true, read_roots: vec![canonical_root(read_root)?], write_roots: vec![canonical_root(write_root)?] })
    }

    /// Confined policy with explicit lists of allowed read roots and write roots.
    ///
    /// Every root must be an absolute path to an existing directory. An empty list denies
    /// all operations of that kind (e.g. empty `write_roots` yields a read-only policy).
    pub fn with_roots(read_roots: &[PathBuf], write_roots: &[PathBuf]) -> Result<Self, String> {
        let mut canon_read = Vec::with_capacity(read_roots.len());
        for root in read_roots {
            canon_read.push(canonical_root(root)?);
        }
        let mut canon_write = Vec::with_capacity(write_roots.len());
        for root in write_roots {
            canon_write.push(canonical_root(root)?);
        }
        Ok(Self { confined: true, read_roots: canon_read, write_roots: canon_write })
    }

    /// Builds a policy from optional CLI flags (`--automation-read-root` / `--automation-write-root`).
    /// If both slices are empty, returns [`IoPolicy::unrestricted`]; otherwise returns a confined policy.
    pub fn from_cli_roots(read_roots: &[PathBuf], write_roots: &[PathBuf]) -> Result<Self, String> {
        if read_roots.is_empty() && write_roots.is_empty() { Ok(Self::unrestricted()) } else { Self::with_roots(read_roots, write_roots) }
    }

    /// Returns `true` when path confinement is active.
    #[inline]
    pub fn is_confined(&self) -> bool {
        self.confined
    }

    /// Allowed canonical read roots (empty in unrestricted mode, or when all reads are denied).
    #[inline]
    pub fn read_roots(&self) -> &[PathBuf] {
        &self.read_roots
    }

    /// Allowed canonical write roots (empty in unrestricted mode, or when all writes are denied).
    #[inline]
    pub fn write_roots(&self) -> &[PathBuf] {
        &self.write_roots
    }

    /// Returns `true` when external helper processes may be spawned.
    /// Confined sessions never spawn external processes.
    #[inline]
    pub fn allows_external_process(&self) -> bool {
        !self.confined
    }

    /// Validates a path for reading and returns the resolved canonical path to use.
    pub fn check_read(&self, path: impl AsRef<Path>) -> Result<PathBuf, String> {
        let p = path.as_ref();
        validate_path_basics(p)?;
        if !self.confined {
            return Ok(p.to_path_buf());
        }
        resolve_against_roots(p, &self.read_roots, "read")
    }

    /// Validates a path for writing and returns the resolved path to use.
    pub fn check_write(&self, path: impl AsRef<Path>) -> Result<PathBuf, String> {
        let p = path.as_ref();
        validate_path_basics(p)?;
        if !self.confined {
            return Ok(p.to_path_buf());
        }
        resolve_against_roots(p, &self.write_roots, "write")
    }

    /// Alias for [`IoPolicy::check_read`].
    #[inline]
    pub fn resolve_read(&self, path: impl AsRef<Path>) -> Result<PathBuf, String> {
        self.check_read(path)
    }

    /// Alias for [`IoPolicy::check_write`].
    #[inline]
    pub fn resolve_write(&self, path: impl AsRef<Path>) -> Result<PathBuf, String> {
        self.check_write(path)
    }

    /// Reads the entire contents of `path` after enforcing read confinement.
    pub fn read_bytes(&self, path: impl AsRef<Path>) -> Result<Vec<u8>, String> {
        let resolved = self.check_read(path)?;
        fs::read(&resolved).map_err(|e| format!("Cannot read {}: {e}", resolved.display()))
    }

    /// Reads a UTF-8 text file after enforcing read confinement.
    pub fn read_to_string(&self, path: impl AsRef<Path>) -> Result<String, String> {
        let resolved = self.check_read(path)?;
        fs::read_to_string(&resolved).map_err(|e| format!("Cannot read {}: {e}", resolved.display()))
    }

    /// Lists entries inside directory `path`, sorted lexicographically, after enforcing read confinement.
    pub fn read_dir(&self, path: impl AsRef<Path>) -> Result<Vec<PathBuf>, String> {
        let resolved = self.check_read(path)?;
        let entries = fs::read_dir(&resolved).map_err(|e| format!("Cannot list {}: {e}", resolved.display()))?;
        let mut out = Vec::new();
        for entry in entries {
            out.push(entry.map_err(|e| format!("Cannot list {}: {e}", resolved.display()))?.path());
        }
        out.sort();
        Ok(out)
    }

    /// Writes `bytes` atomically to `path`, creating missing parent directories as needed.
    ///
    /// Re-verifies parent canonicalization after directory creation in confined mode so symlink
    /// races cannot escape `write_roots`.
    pub fn write_bytes(&self, path: impl AsRef<Path>, bytes: &[u8]) -> Result<PathBuf, String> {
        let target = self.check_write(path)?;
        let name = target.file_name().ok_or_else(|| format!("Cannot write {}: path has no file name", target.display()))?.to_os_string();
        let parent = match target.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        fs::create_dir_all(&parent).map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;

        if self.confined {
            let real_parent = fs::canonicalize(&parent).map_err(|e| format!("Cannot resolve {}: {e}", parent.display()))?;
            if !self.write_roots.iter().any(|r| real_parent.starts_with(r)) {
                return Err(denied_roots(&target, &self.write_roots, "write"));
            }
        }
        if target.is_dir() {
            return Err(format!("Cannot write {}: path is a directory", target.display()));
        }

        let mut temp_name = OsString::from(".");
        temp_name.push(&name);
        temp_name.push(format!(".{}-{}.tmp", std::process::id(), TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)));
        let temp = parent.join(temp_name);

        let result = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_data()))
            .and_then(|()| fs::rename(&temp, &target));

        if let Err(e) = result {
            let _ = fs::remove_file(&temp);
            return Err(format!("Cannot write {}: {e}", target.display()));
        }
        Ok(target)
    }

    /// Writes a UTF-8 string atomically to `path`.
    pub fn write_string(&self, path: impl AsRef<Path>, content: &str) -> Result<PathBuf, String> {
        self.write_bytes(path, content.as_bytes())
    }

    /// Creates a directory and all missing parents after enforcing write confinement.
    pub fn create_dir_all(&self, path: impl AsRef<Path>) -> Result<PathBuf, String> {
        let resolved = self.check_write(path)?;
        fs::create_dir_all(&resolved).map_err(|e| format!("Cannot create {}: {e}", resolved.display()))?;
        if self.confined {
            let real = fs::canonicalize(&resolved).map_err(|e| format!("Cannot resolve {}: {e}", resolved.display()))?;
            if !self.write_roots.iter().any(|r| real.starts_with(r)) {
                return Err(denied_roots(&resolved, &self.write_roots, "write"));
            }
        }
        Ok(resolved)
    }

    /// Removes a file after enforcing write confinement.
    pub fn remove_file(&self, path: impl AsRef<Path>) -> Result<(), String> {
        let resolved = self.check_write(path)?;
        fs::remove_file(&resolved).map_err(|e| format!("Cannot remove {}: {e}", resolved.display()))
    }

    /// Returns a default output path for `file_name` (first write root when confined, else system temp dir).
    pub fn default_output(&self, file_name: &str) -> PathBuf {
        if let Some(root) = self.write_roots.first() { root.join(file_name) } else { std::env::temp_dir().join(file_name) }
    }
}

fn validate_path_basics(path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("Access denied: empty path".to_string());
    }
    if let Some(s) = path.to_str()
        && s.contains('\0')
    {
        return Err("Access denied: path contains NUL byte".to_string());
    }
    Ok(())
}

fn canonical_root(root: &Path) -> Result<PathBuf, String> {
    if !root.is_absolute() {
        return Err(format!("Root {} must be an absolute path", root.display()));
    }
    let real = fs::canonicalize(root).map_err(|e| format!("Cannot use root {}: {e}", root.display()))?;
    if !real.is_dir() {
        return Err(format!("Root {} is not a directory", root.display()));
    }
    Ok(real)
}

fn denied_roots(path: &Path, roots: &[PathBuf], op: &str) -> String {
    if roots.is_empty() {
        format!("Access denied: {op} access is disabled in this session ({})", path.display())
    } else {
        let list: Vec<String> = roots.iter().map(|r| r.display().to_string()).collect();
        format!("Access denied: {} is outside allowed {op} roots [{}]", path.display(), list.join(", "))
    }
}

fn resolve_against_roots(path: &Path, roots: &[PathBuf], op: &str) -> Result<PathBuf, String> {
    if roots.is_empty() {
        return Err(denied_roots(path, roots, op));
    }
    if path.is_absolute() {
        let resolved = resolve_with_symlinks(path)?;
        if roots.iter().any(|r| resolved.starts_with(r)) { Ok(resolved) } else { Err(denied_roots(path, roots, op)) }
    } else {
        // Relative path: try each allowed root (prefer an existing target for reads, else first valid root).
        let mut first_valid: Option<PathBuf> = None;
        for root in roots {
            let candidate = root.join(path);
            if let Ok(resolved) = resolve_with_symlinks(&candidate)
                && resolved.starts_with(root)
            {
                if op == "read" && resolved.exists() {
                    return Ok(resolved);
                }
                if first_valid.is_none() {
                    first_valid = Some(resolved);
                }
            }
        }
        first_valid.ok_or_else(|| denied_roots(path, roots, op))
    }
}

/// Resolves every existing prefix component via `canonicalize` (catching symlinks and dangling links),
/// and rejects `..` after any non-existent component.
fn resolve_with_symlinks(absolute: &Path) -> Result<PathBuf, String> {
    let mut resolved = PathBuf::new();
    let mut exists = true;
    for component in absolute.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => resolved.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !exists {
                    return Err(format!("Access denied: {} has `..` after a missing directory", absolute.display()));
                }
                resolved.pop();
            }
            Component::Normal(name) => {
                let candidate = resolved.join(name);
                if exists && fs::symlink_metadata(&candidate).is_ok() {
                    resolved =
                        fs::canonicalize(&candidate).map_err(|e| format!("Access denied: {} is a broken symbolic link: {e}", candidate.display()))?;
                } else {
                    exists = false;
                    resolved = candidate;
                }
            }
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rfx_io_{name}_{}_{}", std::process::id(), TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(&d).unwrap();
        fs::canonicalize(d).unwrap()
    }

    #[test]
    fn confined_policy_enforces_roots_and_traversal() {
        let base = temp_dir("confined");
        let r1 = base.join("read1");
        let r2 = base.join("read2");
        let w1 = base.join("write1");
        fs::create_dir_all(r1.join("sub")).unwrap();
        fs::create_dir_all(&r2).unwrap();
        fs::create_dir_all(&w1).unwrap();
        fs::write(r2.join("asset.txt"), b"hello").unwrap();

        let io = IoPolicy::with_roots(&[r1.clone(), r2.clone()], std::slice::from_ref(&w1)).unwrap();
        assert!(io.is_confined());
        assert!(!io.allows_external_process());
        assert_eq!(io.read_bytes("asset.txt").unwrap(), b"hello");

        let written = io.write_bytes(w1.join("nested/out.bin"), b"payload").unwrap();
        assert_eq!(fs::read(&written).unwrap(), b"payload");
        // Cannot read from write root or write to read root.
        assert!(io.read_bytes(&written).is_err());
        assert!(io.write_bytes(r1.join("nope.txt"), b"x").is_err());
        // Traversal and sibling-prefix escapes are denied.
        assert!(io.write_bytes(w1.join("nested/../../escape.bin"), b"x").is_err());
        assert!(io.write_bytes(w1.join("missing/../../escape.bin"), b"x").is_err());
        fs::create_dir_all(base.join("write1_sibling")).unwrap();
        assert!(io.write_bytes(base.join("write1_sibling/a.bin"), b"x").is_err());

        fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn confined_policy_blocks_symlink_and_dangling_escapes() {
        use std::os::unix::fs::symlink;
        let base = temp_dir("symlinks");
        let root = base.join("root");
        let outside = base.join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), b"secret").unwrap();
        symlink(&outside, root.join("dir_link")).unwrap();
        symlink(outside.join("secret.txt"), root.join("file_link")).unwrap();
        symlink(outside.join("not_yet.txt"), root.join("dangling")).unwrap();

        let io = IoPolicy::confined(&root, &root).unwrap();
        assert!(io.read_bytes(root.join("file_link")).is_err());
        assert!(io.read_bytes(root.join("dir_link/secret.txt")).is_err());
        assert!(io.write_bytes(root.join("dir_link/new.txt"), b"x").is_err());
        assert!(io.write_bytes(root.join("dangling"), b"x").is_err());
        assert!(!outside.join("new.txt").exists());
        assert!(!outside.join("not_yet.txt").exists());

        fs::write(root.join("inside.txt"), b"ok").unwrap();
        symlink(root.join("inside.txt"), root.join("inner_link")).unwrap();
        assert_eq!(io.read_bytes(root.join("inner_link")).unwrap(), b"ok");

        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn atomic_writes_leave_no_temp_files() {
        let base = temp_dir("atomic");
        let io = IoPolicy::unrestricted();
        let target = base.join("a/b/file.json");
        io.write_bytes(&target, b"first").unwrap();
        io.write_bytes(&target, b"second").unwrap();
        assert_eq!(io.read_to_string(&target).unwrap(), "second");
        assert_eq!(fs::read_dir(base.join("a/b")).unwrap().count(), 1);
        fs::remove_dir_all(&base).unwrap();
    }
}
