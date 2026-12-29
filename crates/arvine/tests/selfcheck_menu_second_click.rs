//! Random runs of presses and keys on the app menu, checked against a simple model.
use arvine::menu_state::{menu_after, MenuEvent};

#[derive(Clone, Copy, Debug)]
enum Act {
    Trigger,
    Elsewhere,
    Escape,
    Item,
}

/// The menu after `act`, going through the listeners as the window does.
fn run(open: bool, act: Act) -> bool {
    match act {
        Act::Escape => menu_after(open, MenuEvent::Escape),
        // A row stops its press; a closed menu has no rows.
        Act::Item if open => menu_after(open, MenuEvent::ItemActivated),
        Act::Item => open,
        Act::Trigger => {
            // The capture step records, the open menu's layer closes, the trigger toggles.
            let at_press = open;
            let after_layer = if open {
                menu_after(open, MenuEvent::OutsideClick)
            } else {
                open
            };
            assert!(!after_layer);
            menu_after(at_press, MenuEvent::TriggerClick)
        }
        Act::Elsewhere if open => menu_after(open, MenuEvent::OutsideClick),
        Act::Elsewhere => open,
    }
}

#[test]
fn random_runs_match_the_model() {
    const ACTS: [Act; 4] = [Act::Trigger, Act::Elsewhere, Act::Escape, Act::Item];
    // How often each act met a closed and an open menu.
    let mut met = [[0u32; 4]; 2];
    for seed in 1..=500u64 {
        let mut state = seed;
        let (mut open, mut model) = (false, false);
        let mut history = Vec::new();
        for _ in 0..40 {
            // xorshift: repeatable runs without a dependency.
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let act = ACTS[(state % 4) as usize];
            met[usize::from(open)][(state % 4) as usize] += 1;
            history.push(act);
            open = run(open, act);
            model = matches!(act, Act::Trigger) && !model;
            assert_eq!(open, model, "seed {seed}: {history:?}");
        }
    }
    assert!(met.iter().flatten().all(|&n| n > 500), "{met:?}");
}
