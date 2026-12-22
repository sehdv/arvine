use arvine::cli::{parse_args, run_ipc_command, Command};
use arvine::shell_init::{snippet, SHELLS};

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn every_shell_has_an_osc7_snippet_with_percent_encoding() {
    for sh in SHELLS {
        let s = snippet(sh).expect(sh);
        assert!(s.contains("]7;file://"), "{sh} must emit OSC 7");
        assert!(
            s.contains("%02X") || s.contains("EscapeDataString") || s.contains("--style=url"),
            "{sh} must percent-encode the path"
        );
    }
    assert!(snippet("bash").expect("b").contains("PROMPT_COMMAND"));
    assert!(snippet("zsh").expect("z").contains("precmd"));
    assert!(snippet("fish").expect("f").contains("fish_prompt"));
    assert!(snippet("powershell")
        .expect("p")
        .contains("function global:prompt"));
}

#[test]
fn powershell_uses_three_slashes_for_drive_paths() {
    let s = snippet("powershell").expect("p");
    assert!(s.contains("'/' -replace") && s.contains("\"/$p\""));
}

#[test]
fn parse_accepts_known_and_rejects_unknown_listing_supported() {
    assert_eq!(
        parse_args(&args(&["shell-init", "zsh"])),
        Ok(Command::ShellInit {
            shell: "zsh".into()
        })
    );
    let err = parse_args(&args(&["shell-init", "tcsh"])).expect_err("unknown");
    for sh in SHELLS {
        assert!(err.contains(sh), "{err}");
    }
    assert!(parse_args(&args(&["shell-init"])).is_err());
    assert!(parse_args(&args(&["shell-init", "bash", "x"])).is_err());
}

#[tokio::test]
async fn run_prints_snippet_without_touching_home() {
    let home = tempfile::tempdir().expect("tmp");
    let out = run_ipc_command(
        home.path(),
        &Command::ShellInit {
            shell: "bash".into(),
        },
    )
    .await
    .expect("run");
    assert_eq!(out, snippet("bash").expect("b"));
    assert_eq!(std::fs::read_dir(home.path()).expect("dir").count(), 0);
}
