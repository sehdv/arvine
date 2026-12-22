use std::path::{Path, PathBuf};

/// Home directory: `ARVINE_HOME` when set and non-empty, else `~/.arvine`.
pub fn arvine_home(arvine_env: Option<&str>, user_home: &Path) -> PathBuf {
    arvine_env
        .filter(|v| !v.is_empty())
        .map_or_else(|| user_home.join(".arvine"), PathBuf::from)
}
