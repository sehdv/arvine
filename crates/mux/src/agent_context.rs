//! Read-only discovery of the context an agent loads: instruction, memory, skill, rule and hook
//! files, plus MCP server names. MCP env, headers, args and every other value are never returned.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// `~/.claude.json` holds per-project history and can reach megabytes.
const MAX_CONFIG_BYTES: u64 = 16 * 1024 * 1024;
const MAX_DIR_ENTRIES: usize = 200;
const MAX_NAME_CHARS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextKind {
    Instruction,
    Memory,
    Skill,
    Rule,
    Hook,
    McpServer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextScope {
    Project,
    Global,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextEntry {
    pub kind: ContextKind,
    pub scope: ContextScope,
    /// File name, skill name, hook event or MCP server name.
    pub name: String,
    /// The file that holds it.
    pub path: PathBuf,
}

/// Lists what exists under `workspace_root` and `home`; missing or malformed files are skipped.
pub fn discover_context(workspace_root: &Path, home: &Path) -> Vec<ContextEntry> {
    use ContextKind::{Instruction, Memory};
    use ContextScope::{Global, Project};

    let mut found = Vec::new();
    for name in [
        "AGENTS.md",
        "CLAUDE.md",
        "CLAUDE.local.md",
        ".claude/CLAUDE.md",
    ] {
        add_file(&mut found, Instruction, Project, workspace_root.join(name));
    }
    for name in [".claude/CLAUDE.md", ".codex/AGENTS.md"] {
        add_file(&mut found, Instruction, Global, home.join(name));
    }

    add_file(
        &mut found,
        Memory,
        Project,
        workspace_root.join("MEMORY.md"),
    );
    // Claude Code names a project's folder by its path with every other character as `-`.
    let slug: String = workspace_root
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let memory = home.join(".claude/projects").join(slug).join("memory");
    for path in markdown_files(&memory) {
        add_file(&mut found, Memory, Project, path);
    }

    for (scope, root) in [(Project, workspace_root), (Global, home)] {
        for agent in [".claude", ".agents"] {
            add_skills(&mut found, scope, &root.join(agent).join("skills"));
            for path in markdown_files(&root.join(agent).join("rules")) {
                add_file(&mut found, ContextKind::Rule, scope, path);
            }
        }
        for name in [
            ".claude/settings.json",
            ".claude/settings.local.json",
            ".codex/hooks.json",
        ] {
            add_hooks(&mut found, scope, root.join(name));
        }
    }

    add_mcp_servers(&mut found, workspace_root, home);
    found
}

fn add(
    found: &mut Vec<ContextEntry>,
    kind: ContextKind,
    scope: ContextScope,
    name: &str,
    path: &Path,
) {
    found.push(ContextEntry {
        kind,
        scope,
        name: name.chars().take(MAX_NAME_CHARS).collect(),
        path: path.to_path_buf(),
    });
}

fn add_file(found: &mut Vec<ContextEntry>, kind: ContextKind, scope: ContextScope, path: PathBuf) {
    if path.is_file() {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        add(found, kind, scope, &name, &path);
    }
}

fn sorted_paths(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries
        .take(MAX_DIR_ENTRIES)
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect();
    paths.sort();
    paths
}

fn markdown_files(dir: &Path) -> impl Iterator<Item = PathBuf> {
    sorted_paths(dir)
        .into_iter()
        .filter(|path| path.extension().is_some_and(|e| e == "md"))
}

fn add_skills(found: &mut Vec<ContextEntry>, scope: ContextScope, dir: &Path) {
    for skill in sorted_paths(dir) {
        let file = skill.join("SKILL.md");
        if file.is_file() {
            let name = skill.file_name().unwrap_or_default().to_string_lossy();
            add(found, ContextKind::Skill, scope, &name, &file);
        }
    }
}

fn read_bounded(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_CONFIG_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn read_json(path: &Path) -> Option<Value> {
    // Windows editors may prefix a byte order mark.
    serde_json::from_str(read_bounded(path)?.trim_start_matches('\u{feff}')).ok()
}

/// Adds one entry per key of an object; only the keys are read.
fn add_keys(
    found: &mut Vec<ContextEntry>,
    kind: ContextKind,
    scope: ContextScope,
    object: Option<&Value>,
    path: &Path,
) {
    for name in object.and_then(Value::as_object).into_iter().flatten() {
        add(found, kind, scope, name.0, path);
    }
}

fn add_hooks(found: &mut Vec<ContextEntry>, scope: ContextScope, path: PathBuf) {
    if let Some(config) = read_json(&path) {
        add_keys(found, ContextKind::Hook, scope, config.get("hooks"), &path);
    }
}

fn add_mcp_servers(found: &mut Vec<ContextEntry>, workspace_root: &Path, home: &Path) {
    use ContextKind::McpServer;
    use ContextScope::{Global, Project};

    let path = workspace_root.join(".mcp.json");
    if let Some(config) = read_json(&path) {
        add_keys(found, McpServer, Project, config.get("mcpServers"), &path);
    }

    let path = home.join(".claude.json");
    if let Some(config) = read_json(&path) {
        add_keys(found, McpServer, Global, config.get("mcpServers"), &path);
        let wanted = path_key(&workspace_root.to_string_lossy());
        let projects = config.get("projects").and_then(Value::as_object);
        for (key, project) in projects.into_iter().flatten() {
            if path_key(key) == wanted {
                add_keys(found, McpServer, Project, project.get("mcpServers"), &path);
            }
        }
    }

    for (scope, root) in [(Project, workspace_root), (Global, home)] {
        let path = root.join(".codex/config.toml");
        if let Some(config) = read_bounded(&path) {
            for name in codex_server_names(&config) {
                add(found, McpServer, scope, &name, &path);
            }
        }
    }
}

fn path_key(path: &str) -> String {
    let key = path.replace('\\', "/").trim_end_matches('/').to_string();
    if cfg!(windows) {
        key.to_lowercase()
    } else {
        key
    }
}

/// Server names from `[mcp_servers.NAME]` table headers; no other line is looked at.
// shortcut: no TOML parser here, so inline `mcp_servers = {..}` tables are not listed; use the
// `toml` crate if the workspace gains it.
fn codex_server_names(config: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in config.lines() {
        let Some(rest) = line.trim().strip_prefix("[mcp_servers.") else {
            continue;
        };
        let name = match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => rest[1..].split_once(quote),
            _ => rest
                .find(['.', ']'])
                .map(|end| (rest[..end].trim_end(), &rest[end..])),
        };
        let Some((name, tail)) = name else {
            continue;
        };
        if tail.contains(']') && !name.is_empty() && !names.iter().any(|known| known == name) {
            names.push(name.to_string());
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use ContextKind::{Hook, Instruction, McpServer, Memory, Rule, Skill};
    use ContextScope::{Global, Project};

    fn put(path: PathBuf, text: &str) {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).expect("create dir");
        }
        std::fs::write(path, text).expect("write file");
    }

    fn dirs() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let (ws, home) = (tmp.path().join("ws"), tmp.path().join("home"));
        std::fs::create_dir_all(&ws).expect("ws");
        std::fs::create_dir_all(&home).expect("home");
        (tmp, ws, home)
    }

    fn names(found: &[ContextEntry], kind: ContextKind, scope: ContextScope) -> Vec<&str> {
        found
            .iter()
            .filter(|e| e.kind == kind && e.scope == scope)
            .map(|e| e.name.as_str())
            .collect()
    }

    #[test]
    fn empty_folders_have_no_context() {
        let (_tmp, ws, home) = dirs();
        assert_eq!(discover_context(&ws, &home), Vec::new());
    }

    #[test]
    fn finds_instruction_memory_skill_rule_and_hook_files() {
        let (_tmp, ws, home) = dirs();
        put(ws.join("AGENTS.md"), "a");
        put(ws.join("CLAUDE.md"), "c");
        put(home.join(".codex/AGENTS.md"), "g");
        let slug: String = ws
            .to_string_lossy()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let memory = home.join(".claude/projects").join(slug).join("memory");
        put(memory.join("MEMORY.md"), "m");
        put(memory.join("notes.txt"), "not memory");
        put(ws.join(".agents/skills/ship/SKILL.md"), "s");
        put(ws.join(".agents/skills/empty/readme.md"), "no skill file");
        put(home.join(".agents/skills/plan/SKILL.md"), "s");
        put(ws.join(".agents/rules/style.md"), "r");
        put(
            ws.join(".claude/settings.json"),
            r#"{"hooks":{"PreToolUse":[{"command":"secret"}]}}"#,
        );

        let found = discover_context(&ws, &home);
        assert_eq!(
            names(&found, Instruction, Project),
            ["AGENTS.md", "CLAUDE.md"]
        );
        assert_eq!(names(&found, Instruction, Global), ["AGENTS.md"]);
        assert_eq!(names(&found, Memory, Project), ["MEMORY.md"]);
        assert_eq!(names(&found, Skill, Project), ["ship"]);
        assert_eq!(names(&found, Skill, Global), ["plan"]);
        assert_eq!(names(&found, Rule, Project), ["style.md"]);
        assert_eq!(names(&found, Hook, Project), ["PreToolUse"]);
        assert!(!format!("{found:?}").contains("secret"));
    }

    #[test]
    fn lists_mcp_server_names_by_scope_and_never_their_values() {
        let (_tmp, ws, home) = dirs();
        let server = r#"{"command":"SECRET","args":["SECRET"],"env":{"K":"SECRET"},"headers":{"A":"SECRET"}}"#;
        put(
            ws.join(".mcp.json"),
            &format!("\u{feff}{{\"mcpServers\":{{\"local\":{server}}}}}"),
        );
        let key = ws.to_string_lossy().replace('\\', "/");
        put(
            home.join(".claude.json"),
            &format!(
                r#"{{"mcpServers":{{"user":{server}}},"projects":{{"{key}":{{"mcpServers":{{"mine":{server}}}}},"/other":{{"mcpServers":{{"theirs":{server}}}}}}}}}"#
            ),
        );
        put(
            home.join(".codex/config.toml"),
            "api_key = \"SECRET\"\n[mcp_servers.one]\nargs = [\"SECRET\"]\n\
             [mcp_servers.one.env]\nK = \"SECRET\"\n[mcp_servers.\"two.dot\"] # c\n",
        );

        let found = discover_context(&ws, &home);
        assert_eq!(names(&found, McpServer, Project), ["local", "mine"]);
        assert_eq!(names(&found, McpServer, Global), ["user", "one", "two.dot"]);
        assert_eq!(found[0].path, ws.join(".mcp.json"));
        assert!(!format!("{found:?}").contains("SECRET"));
    }

    #[test]
    fn skips_malformed_and_oversized_files() {
        let (_tmp, ws, home) = dirs();
        put(ws.join(".mcp.json"), "{not json");
        put(ws.join(".claude/settings.json"), r#"{"hooks":[1]}"#);
        put(
            home.join(".codex/config.toml"),
            "[mcp_servers.\n[mcp_servers.\"open\n",
        );
        let big = std::fs::File::create(home.join(".claude.json")).expect("create");
        big.set_len(MAX_CONFIG_BYTES + 1).expect("grow");

        assert_eq!(discover_context(&ws, &home), Vec::new());
    }
}
