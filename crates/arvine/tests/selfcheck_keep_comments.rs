use std::path::PathBuf;

use arvine::comment_store::{load, save, Holder, Saved};
use arvine::edit_review::EditReview;
use arvine::line_comments::Side;

#[test]
fn keep_comments_waiting_edits_and_a_review_survive_a_real_home() {
    let dir = tempfile::tempdir().unwrap();
    let saved = |holder, file: &str, side, line| Saved {
        holder,
        repo: PathBuf::from("repo"),
        file: file.into(),
        side,
        line,
        text: format!("on {file} {line}"),
        quoted: "let x = 1;".into(),
        saved_at: 0,
    };
    let edits = [
        saved(Holder::Edit, "a.rs", Side::New, 3),
        saved(Holder::Edit, "b.rs", Side::Old, 9),
    ];
    let review = saved(Holder::Review, "a.rs", Side::New, 3);
    let mut first = EditReview::new(false, false);
    first.take_back(edits.to_vec());
    let mut all = first.unsent();
    all.push(review.clone());
    assert_eq!(save(dir.path(), &all), Ok(0));

    let loaded = load(dir.path());
    assert_eq!(loaded.problem, None);
    let mut second = EditReview::new(false, false);
    second.take_back(loaded.comments.clone());
    let back = second.unsent();
    assert_eq!(
        back.len(),
        2,
        "the review's comment is not the Edits screen's"
    );
    for (got, want) in back.iter().zip(&edits) {
        assert!(got.saved_at > 0);
        let got = Saved {
            saved_at: 0,
            ..got.clone()
        };
        assert_eq!(&got, want);
    }
    assert!(loaded.comments.iter().any(|c| c.holder == Holder::Review));
}
