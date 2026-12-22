use arvine_feed::redact;

fn aws(prefix: &str) -> String {
    format!("{prefix}IOSFODNN7EXAMPLE")
}

/// (secret, command): the secret must not survive `redact`.
fn leak_cases() -> Vec<(String, String)> {
    let akia = aws("AKIA");
    let asia = aws("ASIA");
    let xox = ["xo", "xb-123456789012-abcdefghijkl"].concat();
    let gh = ["gh", "s_", "abcdefghijklmnopqrstuvwx"].concat();
    let raw: Vec<(&str, String)> = vec![
        // the 20 reported gaps
        (
            "hunter2pass",
            "curl https://user:hunter2pass@example.com/x".into(),
        ),
        (
            "pgpass123",
            "psql postgres://app:pgpass123@db:5432/x".into(),
        ),
        ("s3cr3tpw", "curl -u admin:s3cr3tpw https://x.test".into()),
        (
            "s3cr3tpw",
            "curl --user admin:s3cr3tpw https://x.test".into(),
        ),
        (
            "abc123def456",
            "curl -H 'Cookie: sessionid=abc123def456' https://x.test".into(),
        ),
        (
            "abc123def456",
            "Set-Cookie: sid=abc123def456; Path=/; HttpOnly".into(),
        ),
        ("abc123def456", "Cookie: sessionid=abc123def456".into()),
        ("sesVal778899", "session_id=sesVal778899 run".into()),
        ("credVal778899", "credential=credVal778899 run".into()),
        ("privVal778899", "private_key=privVal778899 run".into()),
        (&akia, format!("aws s3 ls --access {akia}")),
        (&asia, format!("echo {asia}")),
        (&xox, format!("curl -d token2 {xox}")),
        (&gh, format!("echo {gh}")),
        (
            "mypassword123",
            "docker login -u me -p mypassword123 reg.test".into(),
        ),
        ("SuperSecretPw", "mysql -pSuperSecretPw".into()),
        ("pw778899", "tool --pass pw778899".into()),
        ("pw778899", "tool --passphrase pw778899".into()),
        ("pw778899", "tool --pwd pw778899".into()),
        ("pw778899", "podman login -p pw778899 reg.test".into()),
        // variants
        (
            "pw778899",
            "mysqldump -u root -ppw778899 db > out.sql".into(),
        ),
        ("pw778899", "mariadb -h h -p\"pw778899\" db".into()),
        ("pw778899", "bash -c \"mysql -ppw778899 db\"".into()),
        ("pw778899", "docker --debug login -p pw778899".into()),
        (
            "pw778899",
            "ls && curl -u 'admin:pw778899' https://x.test".into(),
        ),
        (
            "pw778899",
            "cat f | curl --user \"admin:pw778899\" https://x.test".into(),
        ),
        (
            "pw778899",
            "echo hi\ncurl -u admin:pw778899 https://x.test\necho bye".into(),
        ),
        ("pw778899", "VAR=x curl https://u:pw778899@h.test/p".into()),
        ("pw778899", "$env:API_KEY='pw778899'; run".into()),
        (
            "pw778899",
            "Invoke-RestMethod -Header @{Authorization='Bearer pw778899'} https://x.test".into(),
        ),
        ("pw778899", r#"{"password":"pw778899"}"#.into()),
        (
            "pw778899",
            r#"bash -c "curl -H \"Cookie: sid=pw778899\" x""#.into(),
        ),
        (
            "pw778899",
            "git clone https://bot:pw778899@git.test/r.git".into(),
        ),
        ("pw778899", "ftp://admin:pw778899@ftp.test/file".into()),
        ("pw778899", "SESSION_TOKEN=pw778899 make".into()),
        (
            "pw778899",
            "wget --header='Cookie: a=b; c=pw778899' x".into(),
        ),
        ("pw778899", "tool --pass=pw778899".into()),
        ("pw778899", "echo done && docker login -p pw778899".into()),
        ("pw778899", "sudo mysql -ppw778899 -e 'select 1'".into()),
        (
            "pw778899",
            "psql 'postgresql://u:pw778899@h/db?sslmode=require'".into(),
        ),
    ];
    raw.into_iter().map(|(s, c)| (s.to_string(), c)).collect()
}

#[test]
fn secrets_in_adversarial_commands_never_survive() {
    let cases = leak_cases();
    assert!(cases.len() >= 40);
    for (secret, cmd) in cases {
        let out = redact(&cmd);
        assert!(
            !out.contains(&secret),
            "leaked {secret} in {cmd:?} -> {out:?}"
        );
        assert!(out.contains("[redacted]"), "{cmd:?} -> {out:?}");
    }
}

#[test]
fn hosts_schemes_and_programs_survive_redaction() {
    let out = redact("curl https://user:hunter2pass@example.com/x");
    assert!(
        out.contains("https://") && out.contains("@example.com/x"),
        "{out}"
    );
    let out = redact("mysql -pSuperSecretPw");
    assert!(out.starts_with("mysql -p"), "{out}");
}

#[test]
fn innocuous_commands_are_unchanged() {
    for cmd in [
        "mkdir -p a/b",
        "ssh -p 22 host",
        "ssh user@host",
        "cp -p a b",
        "ls -p",
        "docker run -p 8080:80 img",
        "docker login",
        "mysql -u root db",
        "curl https://example.com:8080/x",
        "curl http://host:80/a",
        "git clone git@github.com:user/repo.git",
        "curl https://example.com/a@b:c",
        "echo hello",
        "rm -rf build && cargo test -p arvine-feed",
        "tail -n 5 file.log",
        "tool --passthrough x",
        "curl -u",
    ] {
        assert_eq!(redact(cmd), cmd);
    }
}
