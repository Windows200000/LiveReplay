//! Where LiveReplay keeps its files (desktop only).

use std::path::PathBuf;

fn project() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("", "", "LiveReplay")
}

/// Settings and the replay index (`LIVEREPLAY_HOME`: somewhere else, for tests).
pub fn config_dir() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("LIVEREPLAY_HOME") {
        return Some(PathBuf::from(home).join("config"));
    }
    project().map(|p| p.config_dir().to_path_buf())
}

/// Rebuildable data (3D caches).
pub fn cache_dir() -> Option<PathBuf> {
    project().map(|p| p.cache_dir().to_path_buf())
}

/// Every place LiveReplay keeps something, for the settings window: (what, where).
pub fn locations() -> Vec<(&'static str, PathBuf)> {
    let mut v = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        v.push(("Program", exe));
    }
    if let Some(c) = config_dir() {
        v.push(("Settings, replay index, upload key", c.join("config.json")));
        v.push(("Archived battle results (copied from the game)", c.join("battle_results")));
        v.push(("Interrupted battles (what the game recorded)", c.join("interrupted")));
        v.push(("All settings and data", c));
    }
    if let Some(c) = cache_dir() {
        v.push(("3D cache (rebuilt when deleted)", c));
    }
    v
}

/// Show a file (selected) or folder in the system's file manager.
pub fn reveal(p: &std::path::Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new("explorer");
        // Quoted, so commas or spaces in the path can't add explorer arguments.
        let shown = p.display().to_string().replace('"', "");
        if p.is_file() {
            cmd.raw_arg(format!("/select,\"{shown}\""));
        } else {
            cmd.raw_arg(format!("\"{shown}\""));
        }
        let _ = cmd.spawn();
    }
    #[cfg(not(windows))]
    {
        let dir = if p.is_file() { p.parent().unwrap_or(p) } else { p };
        let _ = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(dir).spawn();
    }
}

/// One-time move of the folders used before the rename, so settings and caches carry over.
pub fn migrate_old_folders() {
    let (Some(old), Some(new)) = (directories::ProjectDirs::from("com", "wot", "wot-replay-manager"), project()) else { return };
    for (from, to) in [(old.config_dir(), new.config_dir()), (old.cache_dir(), new.cache_dir())] {
        if from.exists() && !to.exists() {
            if let Some(parent) = to.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::rename(from, to);
        }
    }
}
