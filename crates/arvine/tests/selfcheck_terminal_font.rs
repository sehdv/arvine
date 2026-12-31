//! The terminal's saved font and text size, and which fonts are offered.

use std::path::Path;

use arvine::terminal_font::{choices, TerminalFont, TerminalLook, TerminalSize};
use serde_json::{json, Value};

fn installed(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

/// A look where both fields differ from the default.
fn other() -> TerminalLook {
    TerminalLook {
        font: TerminalFont::FiraCode,
        size: TerminalSize::Larger,
    }
}

fn load_text(home: &Path, text: &str) -> TerminalLook {
    std::fs::write(home.join("terminal.json"), text).expect("write");
    TerminalLook::load(home)
}

#[test]
fn every_pair_survives_a_restart_and_leaves_ui_json_alone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("not-there-yet");
    let mut seen = Vec::new();
    for font in TerminalFont::ALL {
        for size in TerminalSize::ALL {
            let want = TerminalLook { font, size };
            want.save(&home).expect("save");
            assert_eq!(TerminalLook::load(&home), want);
            assert!(!seen.contains(&want), "{want:?} twice");
            seen.push(want);
        }
    }
    assert_eq!(seen.len(), 16);
    assert!(!home.join("ui.json").exists());
    std::fs::write(home.join("ui.json"), "kept").expect("write");
    other().save(&home).expect("save");
    let ui = std::fs::read_to_string(home.join("ui.json")).expect("read");
    assert_eq!(ui, "kept");
}

#[test]
fn the_default_is_the_look_of_today() {
    let look = TerminalLook::default();
    assert_eq!(look.font, TerminalFont::Consolas);
    assert_eq!(look.size, TerminalSize::Normal);
    assert_eq!(look.font.family(), "Consolas");
    assert_eq!(look.size.px(), 12.0);
    let families = TerminalFont::ALL.map(TerminalFont::family);
    let wanted = ["Consolas", "Cascadia Mono", "JetBrains Mono", "Fira Code"];
    assert_eq!(families, wanted);
    let sizes = TerminalSize::ALL.map(TerminalSize::px);
    assert_eq!(sizes, [11.0, 12.0, 14.0, 17.0]);
    let labels = TerminalSize::ALL.map(TerminalSize::label);
    for (i, label) in labels.iter().enumerate() {
        assert!(!label.is_empty() && !labels[..i].contains(label));
    }
}

#[test]
fn no_file_or_a_broken_file_gives_the_default() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(TerminalLook::load(dir.path()), TerminalLook::default());
    for text in ["", "{", "not json", "null", "[1,2]", "7", "{}"] {
        let got = load_text(dir.path(), text);
        assert_eq!(got, TerminalLook::default(), "{text:?}");
    }
}

#[test]
fn a_missing_or_bad_field_costs_only_itself() {
    let dir = tempfile::tempdir().expect("tempdir");
    let saved = serde_json::to_value(other()).expect("json");
    let default = TerminalLook::default();
    for (key, without) in [
        (
            "font",
            TerminalLook {
                font: default.font,
                ..other()
            },
        ),
        (
            "size",
            TerminalLook {
                size: default.size,
                ..other()
            },
        ),
    ] {
        let mut missing = saved.clone();
        missing.as_object_mut().expect("object").remove(key);
        assert_eq!(load_text(dir.path(), &missing.to_string()), without);
        let bad: [Value; 6] = [
            json!("Comic"),
            json!(""),
            json!(3),
            json!(null),
            json!([]),
            json!({}),
        ];
        for value in bad {
            let mut file = saved.clone();
            file[key] = value;
            file["unknown"] = json!(true);
            let got = load_text(dir.path(), &file.to_string());
            assert_eq!(got, without, "{file}");
        }
    }
}

#[test]
fn family_is_the_chosen_one_only_when_installed() {
    for font in TerminalFont::ALL {
        let look = TerminalLook { font, ..other() };
        let name = font.family();
        for there in [name.to_string(), name.to_uppercase(), name.to_lowercase()] {
            let list = installed(&["Arial", &there]);
            assert_eq!(look.family(&list), name);
        }
        let partial = format!("{name} Retina");
        let short = &name[..name.len() - 1];
        for list in [installed(&[]), installed(&["Arial", &partial, short])] {
            assert_eq!(look.family(&list), "Consolas");
        }
    }
}

#[test]
fn choices_offers_consolas_and_the_installed_ones_in_order() {
    use TerminalFont::{CascadiaMono, Consolas, FiraCode, JetBrainsMono};
    let cases: [(&[&str], &[TerminalFont]); 5] = [
        (&[], &[Consolas]),
        (&["Fira Code Retina", "Cascadia", "Arial"], &[Consolas]),
        (&["consolas", "CONSOLAS"], &[Consolas]),
        (
            &["FIRA CODE", "cascadia mono"],
            &[Consolas, CascadiaMono, FiraCode],
        ),
        (
            &[
                "Fira Code",
                "JetBrains Mono",
                "Cascadia Mono",
                "Consolas",
                "Fira Code",
            ],
            &[Consolas, CascadiaMono, JetBrainsMono, FiraCode],
        ),
    ];
    for (names, want) in cases {
        assert_eq!(choices(&installed(names)), want, "{names:?}");
    }
}

/// Every subset of the four names, in both orders, among names that only look alike.
#[test]
fn family_and_choices_agree_on_every_set_of_installed_fonts() {
    let noise = [
        "",
        " ",
        "Fira",
        "Fira  Code",
        "FiraCode",
        " Fira Code",
        "Fira Code ",
        "@Fira Code",
        "Cascadia Code",
        "CascadiaMono",
        "Cascadia Mono PL",
        "JetBrains Mono NL",
        "JetBrainsMono Nerd Font",
        "Consol\u{430}s",
        "F\u{131}ra Code",
    ];
    let mut runs = 0;
    for bits in 0..16u32 {
        for reversed in [false, true] {
            let mut names = installed(&noise);
            let there: Vec<TerminalFont> = TerminalFont::ALL
                .into_iter()
                .enumerate()
                .filter(|(i, _)| bits & (1 << i) != 0)
                .map(|(_, font)| font)
                .collect();
            for font in &there {
                // Mixed case, neither all upper nor all lower.
                let name = font.family().chars().enumerate().map(|(i, c)| {
                    if i % 2 == 0 {
                        c.to_ascii_lowercase()
                    } else {
                        c.to_ascii_uppercase()
                    }
                });
                names.push(name.collect());
            }
            if reversed {
                names.reverse();
            }
            let offered = choices(&names);
            let want: Vec<TerminalFont> = TerminalFont::ALL
                .into_iter()
                .filter(|f| *f == TerminalFont::Consolas || there.contains(f))
                .collect();
            assert_eq!(offered, want, "{names:?}");
            for font in TerminalFont::ALL {
                for size in TerminalSize::ALL {
                    let look = TerminalLook { font, size };
                    let shown = if want.contains(&font) {
                        font.family()
                    } else {
                        "Consolas"
                    };
                    assert_eq!(look.family(&names), shown, "{look:?} {names:?}");
                    runs += 1;
                }
            }
        }
    }
    assert_eq!(runs, 16 * 2 * 16);
}

/// What an editor or a crash can leave behind, built from a saved file.
#[test]
fn an_edited_or_damaged_file_never_costs_more_than_it_must() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("z\u{fc}rich home");
    other().save(&home).expect("save");
    let path = home.join("terminal.json");
    let saved = std::fs::read_to_string(&path).expect("read");

    // Other line endings and spacing are the same file.
    let crlf = saved.replace('\n', "\r\n");
    let spaced = format!("\n\t {saved} \n\n");
    for text in [crlf, spaced] {
        assert_eq!(load_text(&home, &text), other(), "{text:?}");
    }

    // A file cut off anywhere gives the default.
    let whole = saved.trim_end();
    let mut cuts = 0;
    for end in 0..whole.len() {
        let got = load_text(&home, &whole[..end]);
        assert_eq!(got, TerminalLook::default(), "cut at {end}");
        cuts += 1;
    }
    assert!(cuts > 10);

    // A bad value costs only itself, whichever key comes first.
    let map: serde_json::Map<String, Value> = serde_json::from_str(&saved).expect("json");
    let font = &map["font"];
    let size = &map["size"];
    let huge = "x".repeat(100_000);
    let no_size = TerminalLook {
        size: TerminalSize::Normal,
        ..other()
    };
    let no_font = TerminalLook {
        font: TerminalFont::Consolas,
        ..other()
    };
    for (text, want) in [
        (format!(r#"{{"font":{font},"size":"{huge}"}}"#), no_size),
        (format!(r#"{{"size":"{huge}","font":{font}}}"#), no_size),
        (format!(r#"{{"font":1e300,"size":{size}}}"#), no_font),
        (format!(r#"{{"size":{size},"font":-1}}"#), no_font),
        (
            format!(r#"{{"Font":{font},"SIZE":{size}}}"#),
            TerminalLook::default(),
        ),
        (format!(r#"[{font},{size}]"#), TerminalLook::default()),
    ] {
        assert_eq!(load_text(&home, &text), want, "{:.80}", text);
    }

    std::fs::write(&path, [0xff, 0xfe, b'{', 0]).expect("write");
    assert_eq!(TerminalLook::load(&home), TerminalLook::default());
}

#[test]
fn a_failing_save_is_an_error_and_loading_never_writes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("home");
    assert_eq!(TerminalLook::load(&home), TerminalLook::default());
    assert!(!home.exists());

    // The home folder is a file.
    std::fs::write(&home, "a file").expect("write");
    assert!(other().save(&home).is_err());
    assert_eq!(TerminalLook::load(&home), TerminalLook::default());
    assert_eq!(std::fs::read_to_string(&home).expect("read"), "a file");

    // terminal.json is a folder.
    let home = dir.path().join("second");
    std::fs::create_dir_all(home.join("terminal.json")).expect("dir");
    assert!(other().save(&home).is_err());
    assert_eq!(TerminalLook::load(&home), TerminalLook::default());

    // Saving twice gives the same bytes, and loading leaves a bad file as it is.
    let home = dir.path().join("third");
    other().save(&home).expect("save");
    let first = std::fs::read(home.join("terminal.json")).expect("read");
    other().save(&home).expect("save");
    let second = std::fs::read(home.join("terminal.json")).expect("read");
    assert_eq!(first, second);
    load_text(&home, "broken");
    let kept = std::fs::read_to_string(home.join("terminal.json")).expect("read");
    assert_eq!(kept, "broken");
}
