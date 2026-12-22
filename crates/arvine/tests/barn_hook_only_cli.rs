//! The Barn is hook-only: no CLI verb may create or change an entry.
use arvine::cli::{parse_args, Command};

fn p(a: &[&str]) -> Result<Command, String> {
    parse_args(&a.iter().map(|s| s.to_string()).collect::<Vec<String>>())
}

#[test]
fn barn_set_is_no_longer_a_command() {
    assert!(p(&["barn", "set", "k", "v"]).is_err());
    assert!(p(&["barn", "set", "--pin", "k", "v"]).is_err());
}

#[test]
fn barn_inspection_verbs_still_parse() {
    assert!(matches!(
        p(&["barn", "ls"]),
        Ok(Command::BarnLs { json: false, .. })
    ));
    assert!(matches!(
        p(&["barn", "ls", "--json"]),
        Ok(Command::BarnLs { json: true, .. })
    ));
    assert!(matches!(
        p(&["barn", "rm", "k"]),
        Ok(Command::BarnRm { .. })
    ));
    assert!(matches!(
        p(&["barn", "clear"]),
        Ok(Command::BarnClear { .. })
    ));
}

#[test]
fn barn_ls_rejects_unknown_flags_like_pin() {
    assert!(p(&["barn", "ls", "--pin"]).is_err());
}

#[test]
fn usage_text_has_no_barn_set() {
    let usage = p(&["bogus"]).unwrap_err();
    assert!(!usage.contains("barn set"), "{usage}");
    assert!(usage.contains("barn ls"), "{usage}");
}
