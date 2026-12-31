use super::*;

#[test]
fn without_a_footer_the_room_of_the_inner_corner_lies_below_the_lines() {
    // The corner inside the card's border of one pixel.
    assert_eq!(corner_room(false), Radius::lg() - px(1.));
    // The footer is room already.
    assert_eq!(corner_room(true), px(0.));
}
