//! The worktree row has two lines: the name with its marks and counts, then the path. Source
//! checks; layout needs the running app.

/// The drawer without comments, tests and whitespace.
fn drawer() -> String {
    let path = format!("{}/src/gui/worktrees_view.rs", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    let code: String = src
        .split("#[cfg(test)]")
        .next()
        .unwrap_or_default()
        .lines()
        .map(|l| l.split("//").next().unwrap_or_default())
        .collect::<String>()
        .split_whitespace()
        .collect();
    let (_, body) = code
        .split_once("fnrender_worktrees_drawer(")
        .expect("drawer");
    body.to_string()
}

/// The element whose builder chain holds `marker`: from its `div()` to the end of that chain.
fn element<'a>(src: &'a str, marker: &str) -> &'a str {
    let Some(at) = src.find(marker) else {
        return "";
    };
    let start = src[..at].rfind("div()").unwrap_or(at);
    let mut depth = 0;
    for (i, c) in src[start..].char_indices() {
        match c {
            '(' | '{' => depth += 1,
            ')' | '}' if depth == 0 => return &src[start..start + i],
            ')' | '}' => depth -= 1,
            ',' if depth == 0 => return &src[start..start + i],
            _ => {}
        }
    }
    &src[start..]
}

/// Each of `parts` is in `src`, in this order.
fn in_order(src: &str, parts: &[&str]) -> bool {
    let mut rest = src;
    parts.iter().all(|p| match rest.split_once(p) {
        Some((_, after)) => {
            rest = after;
            true
        }
        None => false,
    })
}

/// What is wrong with the two lines; empty when nothing is.
fn faults(d: &str) -> Vec<&'static str> {
    let text = element(d, "\"wt-text\"");
    let first = element(d, "icons::BRANCH");
    let second = element(d, ".child(path_str)");
    let name = element(d, ".child(label)");
    let checks = [
        (
            "column",
            text.contains(".flex_col().gap(px(2.)).overflow_hidden()"),
        ),
        (
            "text part",
            text.contains(".flex_1().min_w(px(0.))")
                && text.contains(".tooltip(tip(t,tooltip))")
                && !first.is_empty()
                && !second.is_empty()
                && in_order(text, &[first, second]),
        ),
        (
            "line 1",
            first.starts_with(
                "div().flex().flex_row().items_center().gap(Space::xs()).overflow_hidden()",
            ) && in_order(
                first,
                &[
                    "icons::BRANCH",
                    ".child(label)",
                    "tag(\"main\"",
                    "tag(\"open\"",
                    "tag(\"prunable\"",
                    ".children(counts)",
                ],
            ) && !first.contains("path_str"),
        ),
        (
            "line 2",
            second
                == "div().overflow_hidden().whitespace_nowrap().text_ellipsis_start()\
                    .text_size(px(10.)).text_color(t.text_muted()).child(path_str)"
                && d.contains("letpath_str=wt.path.to_string_lossy().to_string();"),
        ),
        (
            "only the name is bold and shrinks",
            d.matches("font_weight").count() == 1
                && name.contains(".min_w(px(0.)).truncate().font_weight(gpui::FontWeight::BOLD)"),
        ),
        (
            "plain row, buttons centred",
            d.contains(".rounded(Radius::sm()).flex().flex_row().items_center()")
                && ["border_1", "Radius::pill", ".bg(t.bg_card())"]
                    .iter()
                    .all(|x| !d.contains(x)),
        ),
    ];
    checks.iter().filter(|c| !c.1).map(|c| c.0).collect()
}

#[test]
fn the_worktree_row_has_two_lines() {
    assert_eq!(faults(&drawer()), Vec::<&str>::new());
    // The single-line row this replaced.
    let old = "div().id((\"wt-text\",idx)).flex_1().min_w(px(0.)).flex().flex_row()\
               .child(icons::icon(icons::BRANCH)).child(div().child(label)).children(counts)";
    let found = faults(old);
    for name in [
        "column",
        "line 1",
        "line 2",
        "only the name is bold and shrinks",
    ] {
        assert!(found.contains(&name), "{name} accepts the replaced code");
    }
}
