use super::*;
use crate::redact::Held;
use crate::redact::Needles;

fn clean() -> Needles {
    let mut needles = Needles::default();
    needles.collect(
        &[],
        &Held {
            configured: vec!["a-read-token".into()].into(),
            ..Held::default()
        },
    );
    needles
}

#[test]
fn a_whole_file_is_checked_before_the_first_hunk_is_cut() {
    for (name, value) in [
        ("ok.rs", "a-read-token"),
        ("ok.rs", "let token = \"outside-password\";"),
        ("lib.rs", "-----BEGIN OPENSSH PRIVATE KEY-----"),
        ("a-read-token.rs", "fine"),
        (".env", "hidden"),
        ("dir/credentials.json", "hidden"),
        ("api-key.txt", "hidden"),
        ("token.txt", "hidden"),
        ("service-account.json", "hidden"),
        ("tls-key.txt", "a private value"),
        ("kubeconfig.yaml", "a cluster configuration"),
        ("auth-backup.json", "an authentication backup"),
        ("oauth.json", "an authentication record"),
        ("session-cookies.txt", "a private value"),
        ("ghp_dummycredential1234.rs", "hidden"),
        ("user.json", r#"{"client_secret": "fresh-value"}"#),
        ("config.yaml", "client-key-data: FAKE_BASE64_KEY_DATA"),
        ("config.txt", "Authorization : Bearer fake-example-value"),
        ("config.txt", "AWS_SECRET_ACCESS_KEY = fixture-access-key"),
        (
            "notes.txt",
            "FGK-fixture-value\nxoxb-not-a-real-slack-key-123",
        ),
        ("local.txt", "https://alice:password@example.org"),
        ("dir/.ssh/id_rsa", "hidden"),
        ("a/../outside.rs", "outside"),
        ("/outside.rs", "outside"),
        ("my\u{202e}source.rs", "hidden"),
        ("lib.rs", "a\u{0}binary"),
    ] {
        let mut patch = Patch::default();
        patch.add(name, None, Some(value), &[&clean()]);
        assert!(patch.files.is_empty(), "{name}");
        assert!(patch.partial);
    }
}

#[test]
fn a_credential_file_never_needs_a_recognisable_value_to_be_omitted() {
    for path in [
        "passwd.txt",
        "etc/PassWd.yaml",
        "backup/pass-wd/value.json",
        "passphrase.txt",
    ] {
        assert!(!source(path), "{path}");
    }
}

#[test]
fn userinfo_in_a_connection_uri_excludes_both_sides_of_the_file() {
    for dsn in [
        "postgres://reader:fixture@db.example.test/app",
        "postgresql://reader:fake%40value@db.example.test/app",
        "POSTGRESQL+asyncpg://reader:fixture@db.example.test/app",
        "redis://:fixture@cache.example.test/1",
    ] {
        let text = format!("database: '{dsn}'\n");
        let mut patch = Patch::default();
        patch.add("dev.yaml", None, Some(&text), &[]);
        patch.add("old.yaml", Some(&text), None, &[]);
        patch.add("local.yml", Some(&text), Some("database: local"), &[]);
        assert!(patch.files.is_empty(), "{dsn}");
        assert!(patch.partial);
    }
    let mut patch = Patch::default();
    patch.add(
        "dev.yaml",
        None,
        Some("database: postgres://db.example.test:5432/app\nrepo: ssh://git@example.test/repo\n"),
        &[],
    );
    assert_eq!(patch.files.len(), 1);
    assert!(!patch.partial);
}

#[test]
fn large_differences_are_not_persisted_in_part_or_allowed_to_fill_the_database() {
    let mut patch = Patch::default();
    let huge = "s".repeat(MAX_FILE + 1);
    let many_lines = "x\n".repeat(MAX_LINES + 1);
    patch.add("big.rs", None, Some(&huge), &[&clean()]);
    patch.add("long.txt", None, Some(&many_lines), &[&clean()]);
    assert!(patch.files.is_empty());
    assert!(patch.partial);
    let escaped = "\"".repeat(4_000);
    for index in 0..MAX_FILES * 2 {
        patch.add(&format!("{index}.rs"), None, Some(&escaped), &[&clean()]);
    }
    assert!(patch.files.len() <= MAX_FILES);
    let changes = patch.turn(1);
    assert!(serde_json::to_vec(&changes).unwrap().len() <= MAX_BYTES);
}

#[test]
fn separate_hunks_and_an_empty_file_are_distinct_changes() {
    let mut patch = Patch::default();
    let middle = "unchanged\n".repeat(20);
    let old = format!("first\n{middle}last");
    let new = format!("new\n{middle}end");
    patch.add("a.rs", Some(&old), Some(&new), &[&clean()]);
    patch.add("empty.txt", None, Some(""), &[&clean()]);
    patch.add("same.rs", Some(&old), Some(&old), &[&clean()]);
    patch.add("oauth.rs", None, Some("use auth::Client;"), &[&clean()]);
    assert_eq!(patch.files.len(), 3);
    assert_eq!(patch.files[0].additions, 2);
    assert_eq!(patch.files[0].deletions, 2);
    assert_eq!(patch.files[0].patch.matches("@@ -").count(), 2);
    assert_eq!(patch.files[1].change, ChangeKind::Added);
    assert!(patch.files[1].patch.is_empty());
    assert_eq!(patch.files[2].path, "oauth.rs");
    assert!(!patch.partial);
}

#[tokio::test]
async fn a_queued_wake_can_finish_after_a_newer_proposal_review() {
    let dir = tempfile::tempdir().unwrap();
    let db = fronde_db::open(dir.path()).await.unwrap();
    let key = scope(ThreadId(2), "first");
    // ChildEnded can be logged during a prompt, with its wake queued behind ProposalReview.
    for seq in [1, 6, 3] {
        save(&db, &key, Patch::default().turn(seq)).await.unwrap();
    }
    let turns = index(&db, &key).await.unwrap();
    assert_eq!(
        turns.iter().map(|turn| turn.seq).collect::<Vec<_>>(),
        [3, 6, 1]
    );
}

#[tokio::test]
async fn eviction_remembers_seen_turns_without_discarding_an_unseen_older_wake() {
    let dir = tempfile::tempdir().unwrap();
    let db = fronde_db::open(dir.path()).await.unwrap();
    let key = scope(ThreadId(2), "first");
    for seq in [1, 100].into_iter().chain(2..=22) {
        save(&db, &key, Patch::default().turn(seq)).await.unwrap();
    }
    let recent: Vec<_> = (3..=22).rev().collect();
    let persisted = async || {
        index(&db, &key)
            .await
            .unwrap()
            .into_iter()
            .map(|turn| turn.seq)
            .collect::<Vec<_>>()
    };
    assert_eq!(persisted().await, recent);
    for expired in [1, 100, 2] {
        save(&db, &key, Patch::default().turn(expired))
            .await
            .unwrap();
    }
    assert_eq!(persisted().await, recent);
    // Not numerically newer than #100, but never saved before.
    save(&db, &key, Patch::default().turn(23)).await.unwrap();
    assert_eq!(persisted().await, (4..=23).rev().collect::<Vec<_>>());
}

#[tokio::test]
async fn snapshots_are_write_once_bounded_and_scoped_to_the_stream() {
    let dir = tempfile::tempdir().unwrap();
    let db = fronde_db::open(dir.path()).await.unwrap();
    let key = scope(ThreadId(2), "first");
    for seq in 1..=KEEP as u64 + 1 {
        save(&db, &key, Patch::default().turn(seq)).await.unwrap();
    }
    assert_eq!(kv::get(&db, &key, "1").await.unwrap(), Some(Vec::new()));
    save(&db, &key, Patch::default().turn(1)).await.unwrap();
    assert_eq!(kv::get(&db, &key, "1").await.unwrap(), Some(Vec::new()));
    let latest = (KEEP + 1).to_string();
    let first = kv::get(&db, &key, &latest).await.unwrap().unwrap();
    let mut other = Patch::default();
    other.add("a.rs", None, Some("new"), &[&clean()]);
    save(&db, &key, other.turn(KEEP as u64 + 1)).await.unwrap();
    assert_eq!(kv::get(&db, &key, &latest).await.unwrap().unwrap(), first);
    assert_eq!(
        kv::values(&db, &key)
            .await
            .unwrap()
            .iter()
            .filter(|value| !value.is_empty())
            .count(),
        KEEP + 1
    );
    assert!(
        kv::values(&db, &scope(ThreadId(3), "first"))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        kv::values(&db, &scope(ThreadId(2), "new"))
            .await
            .unwrap()
            .is_empty()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn the_checkout_and_every_parent_must_be_real_directories() {
    use std::fs;
    use std::os::unix::fs::{MetadataExt, symlink};
    let data = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir_all(outside.path().join("2/work/checkout")).unwrap();
    symlink(outside.path(), data.path().join("threads")).unwrap();
    let meta = fs::metadata(outside.path().join("2/work/checkout")).unwrap();
    let binding = Binding {
        thread: ThreadId(2),
        checkout_dev: meta.dev(),
        checkout_ino: meta.ino(),
    };
    assert!(snapshot::take(data.path(), &binding, None).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn changing_an_ignore_file_cannot_reveal_or_falsely_delete_a_file() {
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    let data = tempfile::tempdir().unwrap();
    let checkout = data.path().join("threads/2/work/checkout");
    fs::create_dir_all(checkout.join("src")).unwrap();
    let meta = fs::metadata(&checkout).unwrap();
    let binding = Binding {
        thread: ThreadId(2),
        checkout_dev: meta.dev(),
        checkout_ino: meta.ino(),
    };
    fs::write(checkout.join("src/private.rs"), "local data").unwrap();
    fs::write(checkout.join("src/public.rs"), "public data").unwrap();
    fs::write(checkout.join("src/.gitignore"), "private.rs\n").unwrap();
    let before = snapshot::take(data.path(), &binding, None).unwrap();
    fs::write(checkout.join("src/.gitignore"), "public.rs\n").unwrap();
    let after = snapshot::take(data.path(), &binding, None).unwrap();
    let patch = before.compare(after, &[&clean()]);
    assert!(patch.files.is_empty());
    assert!(patch.partial);
}

#[test]
fn a_utf8_bom_does_not_hide_the_first_exclusion_of_any_ignore_file() {
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    let data = tempfile::tempdir().unwrap();
    let checkout = data.path().join("threads/2/work/checkout");
    fs::create_dir_all(checkout.join("src")).unwrap();
    let meta = fs::metadata(&checkout).unwrap();
    let binding = Binding {
        thread: ThreadId(2),
        checkout_dev: meta.dev(),
        checkout_ino: meta.ino(),
    };
    fs::write(checkout.join(".gitignore"), "\u{feff}/scratch.rs\n").unwrap();
    fs::write(checkout.join("src/.gitignore"), "\u{feff}/draft.txt\n").unwrap();
    let before = snapshot::take(data.path(), &binding, None).unwrap();
    for (name, value) in [
        ("scratch.rs", "outside the review"),
        ("src/draft.txt", "outside the review too"),
        ("src/lib.rs", "// intentional change"),
    ] {
        fs::write(checkout.join(name), value).unwrap();
    }
    let after = snapshot::take(data.path(), &binding, None).unwrap();
    let patch = before.compare(after, &[&clean()]);
    assert_eq!(
        patch
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        ["src/lib.rs"]
    );
    assert!(!patch.partial);
}
