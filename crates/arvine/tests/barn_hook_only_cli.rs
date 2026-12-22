//! The Barn is hook-only: no CLI verb may create, inspect or change an entry.
use arvine::cli::parse_args;

fn p(a: &[&str]) -> Result<arvine::cli::Command, String> {
    parse_args(&a.iter().map(|s| s.to_string()).collect::<Vec<String>>())
}

#[test]
fn no_barn_verb_is_a_command() {
    for a in [
        &["barn", "set", "k", "v"][..],
        &["barn", "ls"],
        &["barn", "ls", "--json"],
        &["barn", "rm", "k"],
        &["barn", "clear"],
    ] {
        assert!(p(a).is_err(), "{a:?}");
    }
}

#[test]
fn usage_text_has_no_barn_verbs() {
    let usage = p(&["bogus"]).unwrap_err();
    assert!(!usage.contains("barn"), "{usage}");
}
