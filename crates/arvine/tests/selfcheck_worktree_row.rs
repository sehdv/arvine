//! One plain worktree row, shared by the short and the full list. Source checks; hover, layout and
//! clicks need the running app. Each check has a negative control from the code it replaced.

/// The file without comments, tests and whitespace.
fn read(rel: &str) -> String {
    let path = format!("{}/{}", env!("CARGO_MANIFEST_DIR"), rel);
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    src.split("#[cfg(test)]")
        .next()
        .unwrap_or_default()
        .lines()
        .map(|l| l.split("//").next().unwrap_or_default())
        .collect::<String>()
        .split_whitespace()
        .collect()
}

fn drawer() -> String {
    let src = read("src/gui/worktrees_view.rs");
    let (_, body) = src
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

fn before(src: &str, first: &str, second: &str) -> bool {
    matches!((src.find(first), src.find(second)), (Some(a), Some(b)) if a < b)
}

fn plain(d: &str) -> bool {
    [
        "border_1",
        "Radius::pill",
        ".bg(t.bg_card())",
        "BOLD",
        "border_focus",
    ]
    .iter()
    .all(|x| !d.contains(x))
}

fn only_the_message_sets_a_text_size_of_xs(d: &str) -> bool {
    d.matches(".text_xs()").count() == 1
        && element(d, ".child(status.clone())").contains(".text_xs()")
}

fn buttons_show_on_row_hover(d: &str) -> bool {
    let hidden = element(d, ".invisible()");
    d.contains(".group(\"wt-item\")")
        && hidden.contains(".invisible().group_hover(\"wt-item\",|s|s.visible())")
        && hidden.contains("\"wt-reveal\"")
        && hidden.contains("\"wt-rm\"")
        && !hidden.contains(".child(label)")
}

fn main_has_no_remove_button(d: &str) -> bool {
    d.contains(".when(!is_main,|el|{el.child(div().id((\"wt-rm\",idx))")
}

fn button_clicks_stay_on_the_button(d: &str) -> bool {
    d.matches("cx.stop_propagation()").count() == 2 && d.contains("open_or_switch_worktree(")
}

fn only_the_name_shrinks(d: &str) -> bool {
    let name = element(d, ".child(label)");
    name.contains(".min_w(px(0.))")
        && name.contains(".truncate()")
        && !name.contains("flex_shrink_0")
        && d.contains("lettag=|text:String,color:Rgba|{div().flex_shrink_0()")
        && d.contains("icons::icon(icons::BRANCH,12.,t.icon()).flex_shrink_0()")
}

fn tooltip_is_on_the_text_part(d: &str) -> bool {
    let text = element(d, "\"wt-text\"");
    text.contains(".tooltip(tip(t,tooltip))")
        && text.contains(".child(label)")
        && d.matches(".tooltip(").count() == 3
        && before(d, "\"wt-text\"", ".tooltip(")
}

fn tags_and_counts_have_their_colours(d: &str) -> bool {
    [
        "tag(\"main\".into(),t.text_muted())",
        "tag(\"open\".into(),t.diff_add())",
        "tag(\"prunable\".into(),t.warm_orange(0xff))",
        "'+'=>t.diff_add()",
        "'-'=>t.diff_del()",
        "_=>t.text_secondary()",
        "tag(\"statusunavailable\".into(),t.text_muted())",
    ]
    .iter()
    .all(|x| d.contains(x))
        && !d.contains("statusunavailable:")
}

fn limit_comes_before_status_and_agents(d: &str) -> bool {
    before(d, ".take(limit)", "worktree_statuses(")
        && before(d, ".take(limit)", "agents_in(")
        && before(d, "letmain_path", ".take(limit)")
}

fn no_empty_card(d: &str) -> bool {
    !d.contains("foundinthisdirectory")
}

fn overview_uses_the_shared_row(o: &str) -> bool {
    !o.contains("ov-wt-item")
        && o.matches("render_worktrees_drawer(").count() == 1
        && o.contains("letlimit=ifwt_open{usize::MAX}else{3};")
        && o.contains("render_worktrees_drawer(active_ws,limit,cx)")
}

fn empty_line_shows_in_both_states(o: &str) -> bool {
    o.contains(".when(worktrees.is_empty(),|el|{") && !o.contains("!wt_open&&worktrees.is_empty()")
}

fn an_open_worktree_has_no_other_mark(d: &str) -> bool {
    d.matches("is_open").count() == 2
        && d.matches(".bg(").count() == 3
        && d.matches(".hover(|s|s.bg(").count() == 3
}

fn the_row_reads_left_to_right(d: &str) -> bool {
    [
        "icons::BRANCH",
        ".child(label)",
        "tag(\"main\"",
        "tag(\"open\"",
        "tag(\"prunable\"",
        ".children(counts)",
        ".invisible()",
        "(\"wt-reveal\",idx)",
        "(\"wt-rm\",idx)",
    ]
    .windows(2)
    .all(|w| before(d, w[0], w[1]))
}

fn the_row_has_the_short_lists_shape(d: &str) -> bool {
    d.contains(
        ".id((\"wt-row\",idx)).group(\"wt-item\").px(Space::xs()).py(px(3.)).rounded(Radius::sm())",
    ) && d.contains(".flex_col().gap(Space::xs())")
        && d.matches("text_size(").count() == 1
        && d.contains(".text_size(px(10.))")
        && !d.contains("font_weight")
}

fn the_tooltip_gets_path_agents_and_error(d: &str) -> bool {
    d.contains("row_tooltip(&wt.path.to_string_lossy(),agents.get_mut(idx)")
        && d.contains("status.as_ref().and_then(|s|s.as_ref().err())")
}

fn counts_wait_for_the_status(d: &str) -> bool {
    d.contains("Some(Ok(s))=>status_parts(s)")
        && d.contains("None=>Vec::new()")
        && d.contains(".children(counts)")
}

fn the_message_is_plain_and_above_the_rows(d: &str) -> bool {
    !element(d, ".child(status.clone())").contains("border")
        && before(d, ".child(status.clone())", ".children(worktrees")
}

fn the_whole_row_opens_the_worktree(d: &str) -> bool {
    before(d, "this.open_or_switch_worktree(", "\"wt-text\"")
}

type Check = (&'static str, fn(&str) -> bool, &'static str);

/// Name, predicate and a piece of the replaced code that it must reject.
const ROW: [Check; 17] = [
    (
        "open mark",
        an_open_worktree_has_no_other_mark,
        ".bg(ifis_open{t.bg_card_active()}else{t.bg_card()}).hover(|s|s.bg(x))",
    ),
    (
        "order",
        the_row_reads_left_to_right,
        ".child(label)).child(\"main\")).child(path_str)",
    ),
    (
        "shape",
        the_row_has_the_short_lists_shape,
        ".id((\"wt-row\",idx)).p(Space::sm()).rounded(Radius::md())",
    ),
    (
        "tooltip content",
        the_tooltip_gets_path_agents_and_error,
        "format!(\"statusunavailable:{err}\")",
    ),
    (
        "counts",
        counts_wait_for_the_status,
        "Ok(s)=>status_text(s),",
    ),
    (
        "message",
        the_message_is_plain_and_above_the_rows,
        "div().border_1().child(status.clone())).children(worktrees)",
    ),
    (
        "row click",
        the_whole_row_opens_the_worktree,
        "div().id((\"wt-text\",idx))",
    ),
    (
        "plain",
        plain,
        ".rounded(Radius::md()).border_1().border_color(t.border())",
    ),
    (
        "text size",
        only_the_message_sets_a_text_size_of_xs,
        "div().w_full().text_xs().when_some(x,|el,status|{el.child(div().child(status.clone()))})",
    ),
    (
        "hover",
        buttons_show_on_row_hover,
        "div().id((\"wt-reveal\",idx)).group(\"wt-reveal\").child(x))",
    ),
    (
        "main",
        main_has_no_remove_button,
        "div().id((\"wt-rm\",idx))",
    ),
    (
        "clicks",
        button_clicks_stay_on_the_button,
        "cx.stop_propagation();open_or_switch_worktree(",
    ),
    (
        "shrink",
        only_the_name_shrinks,
        "div().min_w(px(0.)).truncate().font_weight(w).child(label))",
    ),
    (
        "tooltip",
        tooltip_is_on_the_text_part,
        "div().child(label)).child(div().tooltip(tip(t,x)))",
    ),
    (
        "colours",
        tags_and_counts_have_their_colours,
        "Err(err)=>format!(\"statusunavailable:{err}\"),",
    ),
    (
        "limit",
        limit_comes_before_status_and_agents,
        "letstatuses=self.worktree_statuses(&worktrees,cx);agents_in(&mgr,&w.path)",
    ),
    (
        "empty card",
        no_empty_card,
        ".child(\"Nogitworktreesfoundinthisdirectory.\")",
    ),
];

fn an_empty_list_takes_no_space(o: &str) -> bool {
    o.contains(".when(!worktrees.is_empty()||self.worktree_status.is_some(),")
}

const OVERVIEW: [Check; 3] = [
    (
        "no gap",
        an_empty_list_takes_no_space,
        ".when(wt_open,|el|{el.child(self.render_worktrees_drawer(active_ws,cx))})",
    ),
    (
        "shared row",
        overview_uses_the_shared_row,
        ".id((\"ov-wt-item\",i)).child(self.render_worktrees_drawer(active_ws,cx))",
    ),
    (
        "empty line",
        empty_line_shows_in_both_states,
        ".when(!wt_open&&worktrees.is_empty(),|el|{",
    ),
];

fn run(src: &str, checks: &[Check]) {
    let failed: Vec<&str> = checks
        .iter()
        .filter(|(_, ok, _)| !ok(src))
        .map(|c| c.0)
        .collect();
    assert!(failed.is_empty(), "failed: {failed:?}");
    for (name, ok, old) in checks {
        assert!(!ok(old), "{name} accepts the replaced code");
    }
}

#[test]
fn the_worktree_row_is_plain_and_single_line() {
    run(&drawer(), &ROW);
}

#[test]
fn the_overview_draws_both_lists_with_the_shared_row() {
    run(&read("src/gui/overview.rs"), &OVERVIEW);
}
