//! A default that is a composite literal or goes on to the next line stays hidden.
use arvine_feed::redact;

#[test]
fn the_whole_expression_of_a_default_is_hidden() {
    for input in [
        "password: String = Creds { pass: s3cret }",
        "password: String = pkg.Creds {\n    Pass: s3cret,\n}",
        "password: String = Vec::<u8> { s3cret }",
        "password: String = env\n    || s3cret",
        "password: String = env\n    ?? s3cret",
        "password: String = env\n    + s3cret",
        "password: String = env\n    .or(s3cret)",
        "password: String = env\n    && s3cret",
        "password: String = env\n    , s3cret",
    ] {
        let out = redact(input);
        assert!(!out.contains("s3cret"), "{input:?} -> {out:?}");
    }
}
