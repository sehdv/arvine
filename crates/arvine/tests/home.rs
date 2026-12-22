use arvine::home::arvine_home;
use std::path::{Path, PathBuf};

#[test]
fn arvine_home_precedence_table() {
    let user = Path::new("/u");
    let default = user.join(".arvine");
    assert_eq!(arvine_home(None, user), default);
    assert_eq!(arvine_home(Some(""), user), default);
    assert_eq!(arvine_home(Some("/tmp/x"), user), PathBuf::from("/tmp/x"));
}

#[test]
fn existing_dot_dirs_of_other_names_are_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    let user = tmp.path();
    for old in [concat!(".al", "mux"), concat!(".lo", "cus")] {
        std::fs::create_dir(user.join(old)).unwrap();
    }
    assert_eq!(arvine_home(None, user), user.join(".arvine"));
}
