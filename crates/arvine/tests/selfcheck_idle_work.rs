use arvine::refresh::came_back;

#[test]
fn only_the_way_back_from_minimised_counts() {
    let table = [
        // (was shown, shown, came back)
        (false, false, false),
        (false, true, true),
        (true, false, false),
        (true, true, false),
    ];
    for (was, shown, want) in table {
        assert_eq!(came_back(was, shown), want, "{was} -> {shown}");
    }
}
