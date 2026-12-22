use arvine::logo::APP_MARK;

#[test]
fn app_mark_is_literal_ar() {
    assert_eq!(APP_MARK, "Ar");
    assert_eq!(APP_MARK.len(), 2);
    assert!(APP_MARK.is_ascii());
}
