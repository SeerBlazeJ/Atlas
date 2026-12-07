pub mod stt;
pub mod tts;

use std::path::PathBuf;

/// Locates a model directory that was being addressed with a bare `./name` relative path.
///
/// That worked only when the process's current working directory happened to be the
/// `src-tauri/` folder (e.g. `cargo tauri dev` run by hand from there) — not when Atlas is
/// launched as an installed app, from a desktop launcher, or by systemd, all of which can start
/// the process with an arbitrary CWD. In those cases `./sherpa-onnx-...` resolved to nothing,
/// `OfflineRecognizer::create` / `OfflineTts::create` returned `None`, and STT/TTS silently did
/// not start — this is why voice never started reliably outside of one specific dev workflow.
///
/// Resolution order: an explicit `env_override` (so a packaged build can pin the install
/// location), the directory the running executable lives in, then the current working
/// directory (kept last so the original dev workflow still works unchanged). The first
/// candidate that actually exists on disk wins; if none exist, every path tried is logged so
/// the failure is visible instead of a silent `None`.
pub(crate) fn resolve_model_dir(env_override: &str, relative_name: &str) -> Option<PathBuf> {
    let mut tried: Vec<PathBuf> = Vec::new();

    if let Ok(dir) = std::env::var(env_override) {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            return Some(p);
        }
        tried.push(p);
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let p = exe_dir.join(relative_name);
            if p.is_dir() {
                return Some(p);
            }
            tried.push(p);
        }
    }

    let cwd_relative = PathBuf::from(".").join(relative_name);
    if cwd_relative.is_dir() {
        return Some(cwd_relative);
    }
    tried.push(cwd_relative);

    eprintln!(
        "[atlas] voice model directory '{relative_name}' not found; tried: {}. Set {env_override} to override.",
        tried
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    None
}
