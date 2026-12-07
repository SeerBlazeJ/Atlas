//! One place that turns whatever path a model (or user) wrote into a real absolute path.
//!
//! Models write `~/atlas_test/hello.py`, `$HOME/x`, `atlas_test/hello.py` or
//! `/home/someuser/hello.py`. Only a shell expands `~`, and a relative path resolves against the
//! *app's* working directory (`src-tauri/` in development), so passing such strings straight to
//! `std::fs` silently writes to the wrong place, for example `src-tauri/~/atlas_test/hello.py`.
//! Every tool that touches the filesystem resolves its paths here first, and validation runs on
//! the resolved path.

use std::path::{Component, Path, PathBuf};

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Collapses `.` and `..` lexically, without touching the filesystem. `..` at the root stays at
/// the root. This is what makes `~/../../etc/passwd` visible as `/etc/passwd` to validation.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// A model that invents a username (`/home/user/x.py`) means "my home directory". Remap such a
/// path only if that user's directory really does not exist and it is not under the real home.
fn remap_foreign_home(path: &str, home: &Path, exists: &impl Fn(&Path) -> bool) -> PathBuf {
    let p = Path::new(path);
    if let Ok(rest) = p.strip_prefix("/home") {
        let mut components = rest.components();
        if let Some(user) = components.next() {
            let user_dir = Path::new("/home").join(user.as_os_str());
            if !p.starts_with(home) && !exists(&user_dir) {
                return home.join(components.as_path());
            }
        }
    }
    p.to_path_buf()
}

/// Pure core of [`resolve_user_path`], with the home directory and an existence check injected
/// so it can be tested without touching the environment.
pub fn resolve_with_home(raw: &str, home: &Path, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let cleaned = raw
        .trim()
        .trim_matches(|c: char| c == '"' || c == '\'' || c == '`')
        .trim();
    if cleaned.is_empty() {
        return home.to_path_buf();
    }

    let expanded = if matches!(cleaned, "~" | "$HOME" | "${HOME}") {
        home.to_path_buf()
    } else if let Some(rest) = cleaned
        .strip_prefix("~/")
        .or_else(|| cleaned.strip_prefix("$HOME/"))
        .or_else(|| cleaned.strip_prefix("${HOME}/"))
    {
        // `join` with an absolute argument would replace the base, so drop leading slashes.
        home.join(rest.trim_start_matches('/'))
    } else if Path::new(cleaned).is_absolute() {
        remap_foreign_home(cleaned, home, &exists)
    } else {
        home.join(cleaned)
    };
    normalize(&expanded)
}

/// Absolute, normalized path for `raw`: `~` and `$HOME` expanded, relative paths resolved
/// against the user's home directory (never the app's working directory).
pub fn resolve_user_path(raw: &str) -> PathBuf {
    resolve_with_home(raw, &home_dir(), |p| p.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/home/real";

    fn resolve(raw: &str) -> String {
        resolve_with_home(raw, Path::new(HOME), |_| false)
            .to_string_lossy()
            .to_string()
    }

    #[test]
    fn expands_tilde_and_home_variables() {
        // The reported bug: this used to become `<cwd>/~/atlas_test/hello.py`.
        assert_eq!(resolve("~/atlas_test/hello.py"), "/home/real/atlas_test/hello.py");
        assert_eq!(resolve("~"), "/home/real");
        assert_eq!(resolve("$HOME/x.txt"), "/home/real/x.txt");
        assert_eq!(resolve("${HOME}/x.txt"), "/home/real/x.txt");
        assert_eq!(resolve("~//double//slash"), "/home/real/double/slash");
    }

    #[test]
    fn relative_paths_resolve_against_home_not_the_app_directory() {
        assert_eq!(resolve("atlas_test/hello.py"), "/home/real/atlas_test/hello.py");
        assert_eq!(resolve("./hello.py"), "/home/real/hello.py");
        assert_eq!(resolve(""), "/home/real");
    }

    #[test]
    fn dot_dot_cannot_hide_a_protected_directory() {
        assert_eq!(resolve("~/../../etc/passwd"), "/etc/passwd");
        assert_eq!(resolve("/home/real/../../etc/x"), "/etc/x");
        assert_eq!(resolve("/../etc/x"), "/etc/x");
        let resolved = resolve("~/../../etc/passwd");
        assert!(crate::tools::safeguards::validate_write_path(&resolved).is_err());
    }

    #[test]
    fn strips_quotes_the_model_may_add() {
        assert_eq!(resolve("\"~/a b.txt\""), "/home/real/a b.txt");
        assert_eq!(resolve("`~/a.txt`"), "/home/real/a.txt");
    }

    #[test]
    fn invented_home_directories_map_to_the_real_one() {
        // /home/user does not exist (exists -> false): the model meant "my home".
        assert_eq!(resolve("/home/user/hello.py"), "/home/real/hello.py");
        assert_eq!(resolve("/home/user"), "/home/real");
        // A real other user's directory is left alone.
        let other = resolve_with_home("/home/other/x", Path::new(HOME), |p| p == Path::new("/home/other"));
        assert_eq!(other, PathBuf::from("/home/other/x"));
        // The real home is never remapped, and ordinary absolute paths are untouched.
        assert_eq!(resolve("/home/real/x"), "/home/real/x");
        assert_eq!(resolve("/tmp/scratch.txt"), "/tmp/scratch.txt");
        assert_eq!(resolve("/"), "/");
    }
}
