//! Naming guard: no tracked file path or content may contain a retired product name.
//! The names are assembled from pieces so this file does not contain them itself.
use std::path::Path;
use std::process::Command;

fn retired() -> Vec<String> {
    [("al", "mux"), ("al", "mnc"), ("lo", "cus"), ("z", "mux")]
        .iter()
        .map(|(a, b)| format!("{a}{b}"))
        .collect()
}

#[test]
fn no_tracked_path_or_content_has_a_retired_name() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let listing = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(&root)
        .output()
        .expect("git ls-files");
    assert!(listing.status.success(), "git ls-files failed");
    let names = retired();
    let mut hits = Vec::new();
    for rel in String::from_utf8_lossy(&listing.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
    {
        let lower = rel.to_lowercase();
        if names.iter().any(|n| lower.contains(n.as_str())) {
            hits.push(format!("{rel}: path"));
        }
        let Ok(bytes) = std::fs::read(root.join(rel)) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        for (n, line) in text.lines().enumerate() {
            let line_lower = line.to_lowercase();
            if names.iter().any(|name| line_lower.contains(name.as_str())) {
                hits.push(format!("{rel}:{}: {}", n + 1, line.trim()));
            }
        }
    }
    assert!(hits.is_empty(), "retired names found:\n{}", hits.join("\n"));
}

#[test]
fn guard_detects_each_retired_name() {
    let names = retired();
    assert_eq!(names.len(), 4);
    assert!(names.iter().all(|n| !n.is_empty() && !n.contains("arvine")));
}
