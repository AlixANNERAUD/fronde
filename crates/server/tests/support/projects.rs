//! Exercise the owner's CLI, the linked worktree and the conversation that sees it.

use super::*;
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::{PermissionsExt as _, symlink};

struct Project {
    _dir: tempfile::TempDir,
    config: PathBuf,
    root: PathBuf,
    data: PathBuf,
}

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "user.name=Owner",
            "-c",
            "user.email=owner@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?} {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().into()
}

impl Project {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let config_dir = base.join("config");
        fs::create_dir(&config_dir).unwrap();
        let config = config_dir.join("fronde.toml");
        let data = base.join("data");
        let root = base.join("my project");
        fs::create_dir(&root).unwrap();
        fronde_fs::write(config_dir.join("token"), TOKEN).unwrap();
        fronde_fs::write(config_dir.join("password"), PASSWORD).unwrap();
        fs::write(
            &config,
            format!(
                "[server]\nlisten = '127.0.0.1:0'\ntoken = {{ file = 'token' }}\n\
                 [data]\ndir = {:?}\ntimezone = 'Europe/Paris'\n\
                 [memory]\ngit = false\n[secrets]\nbackend = 'file'\n\
                 [web]\npassword = {{ file = 'password' }}\n",
                data.display().to_string()
            ),
        )
        .unwrap();
        git(&root, &["init", "-b", "main"]);
        fs::write(root.join("story"), "first").unwrap();
        fs::write(root.join(".gitattributes"), "story filter=evil\n").unwrap();
        git(&root, &["add", "story", ".gitattributes"]);
        git(&root, &["commit", "-m", "one"]);
        git(&root, &["branch", "release"]);
        fs::write(root.join("story"), "second").unwrap();
        git(&root, &["commit", "-am", "two"]);
        fs::write(root.join("story"), "uncommitted").unwrap();
        Self {
            _dir: dir,
            config,
            root,
            data,
        }
    }

    fn cli(&self, args: &[&str], success: bool) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_fronde"))
            .args(["project", "--config"])
            .arg(&self.config)
            .args(args)
            .env("FRONDE_KEYCHAIN", "off")
            .env("GIT_DIR", self.data.join("not-the-repository"))
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(i32::from(!success)),
            "{args:?}: {out:?}"
        );
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }

    fn register(&self) {
        self.cli(
            &[
                "add",
                "blog",
                self.root.to_str().unwrap(),
                "--github",
                "alice/blog",
            ],
            true,
        );
    }

    fn with_task() -> Self {
        let project = Self::new();
        project.register();
        project.cli(&["task", "blog", "Task"], true);
        project
    }

    fn checkout(&self, thread: i64) -> PathBuf {
        self.data.join(format!("threads/{thread}/work/checkout"))
    }
}

#[tokio::test]
async fn the_owner_starts_a_real_conversation_on_a_pinned_base() {
    let p = Project::new();
    let base = git(&p.root, &["rev-parse", "release"]);
    git(
        &p.root,
        &[
            "remote",
            "add",
            "origin",
            "https://private-token@github.com/alice/blog",
        ],
    );
    let hook = p.root.join(".git/hooks/post-checkout");
    let touched = p.root.join("hook-ran");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", touched.display())).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
    p.register();
    assert!(p.cli(&["list"], true).contains("blog"));
    let out = p.cli(&["task", "blog", "First task", "--base", "release"], true);
    let checkout = p.checkout(2);
    let branch = git(&checkout, &["branch", "--show-current"]);
    assert!(branch.starts_with("fronde/2-") && out.contains(&branch));
    assert_eq!(git(&checkout, &["rev-parse", "HEAD"]), base);
    assert_eq!(fs::read_to_string(checkout.join("story")).unwrap(), "first");
    assert_eq!(
        fs::read_to_string(p.root.join("story")).unwrap(),
        "uncommitted"
    );
    assert_eq!(git(&p.root, &["branch", "--show-current"]), "main");
    assert!(!touched.exists());
    assert!(!out.contains("private-token"));

    let (connector, seen) = fake_connector();
    let config = fronde_hub::config::load(&p.config).unwrap();
    let addr = start_with(config, connector, &site(p._dir.path())).await;
    assert!(
        p.cli(&["task", "blog", "Another task"], false)
            .contains("Stop it first")
    );
    let path = "/ws/projects/2";
    assert_eq!(get(addr, path, None).await.status(), 401);
    let cookie = sign_in(addr).await;
    let foreign = client()
        .get(format!("http://{addr}{path}"))
        .header(COOKIE, &cookie)
        .header(ORIGIN, "https://other.invalid")
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), 403);
    assert_eq!(
        get(addr, "/ws/projects/1", Some(&cookie)).await.status(),
        404
    );
    let response = get(addr, path, Some(&cookie)).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    let shown: Value = response.json().await.unwrap();
    assert_eq!(
        shown,
        json!({
            "project": "blog", "branch": branch, "base": "release",
            "base_commit": base, "github": "alice/blog"
        })
    );
    assert_eq!(
        get(addr, "/ws/files/2/raw?path=checkout/story", Some(&cookie))
            .await
            .text()
            .await
            .unwrap(),
        "first"
    );
    let mut socket = open_chat(addr, &cookie).await;
    let id = ThreadId(2);
    let (_, _, threads) = hello_thread(&mut socket, id, 0, None).await;
    assert_eq!(listed(&threads, id).unwrap().title, "First task");
    assert!(seen.lock().unwrap().is_none());
    say(
        &mut socket,
        ClientMsg::Send {
            thread: Some(id),
            text: "Read checkout/story".into(),
            attachments: Vec::new(),
        },
    )
    .await;
    until_turn_ended(&mut socket).await;
    let spec = seen.lock().unwrap().clone().unwrap();
    assert_eq!(spec.cwd, checkout.parent().unwrap());
    assert!(spec.write.is_empty());
    assert_eq!(spec.read, vec![p.data.join("threads/2/attachments")]);
}

#[test]
fn a_new_task_skips_a_dirty_worktree_missing_from_the_database() {
    let p = Project::new();
    p.register();
    // An interrupted setup or a restored database can leave a worktree only Git knows.
    let old = p.checkout(2);
    git(
        &p.root,
        &[
            "worktree",
            "add",
            "-b",
            "fronde/2-old",
            old.to_str().unwrap(),
        ],
    );
    fs::write(old.join("story"), "unfinished").unwrap();
    fs::write(old.join("notes"), "keep me").unwrap();

    p.cli(&["task", "blog", "New task"], true);
    assert_eq!(git(&old, &["branch", "--show-current"]), "fronde/2-old");
    assert_eq!(fs::read_to_string(old.join("story")).unwrap(), "unfinished");
    assert_eq!(fs::read_to_string(old.join("notes")).unwrap(), "keep me");
    let listed = git(&p.root, &["worktree", "list", "--porcelain"]);
    assert!(listed.contains(old.to_str().unwrap()));
    assert!(!listed.contains("prunable"));
    assert_eq!(
        fs::read_to_string(p.checkout(3).join("story")).unwrap(),
        "second"
    );
    let tasks = p.cli(&["tasks"], true);
    assert!(tasks.contains("fronde/3-") && !tasks.contains("fronde/2-"));
}

#[tokio::test]
async fn a_bound_task_requires_the_sandbox_on_restart() {
    let p = Project::with_task();
    let mut config = fronde_hub::config::load(&p.config).unwrap();
    config.agent.sandbox = false;
    let (connector, _) = fake_connector();
    let error = fronde::start_with(config, connector, &site(p._dir.path()))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("sandbox"), "{error:#}");
}

#[tokio::test]
async fn a_bound_task_requires_sign_in_on_restart() {
    let p = Project::with_task();
    let mut config = fronde_hub::config::load(&p.config).unwrap();
    config.web = Some(toml::from_str("auth = 'none'").unwrap());
    let (connector, _) = fake_connector();
    let error = fronde::start_with(config, connector, &site(p._dir.path()))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("password"), "{error:#}");
}

#[tokio::test]
async fn a_bound_task_requires_sign_in_at_check_but_a_project_alone_does_not() {
    let p = Project::with_task();
    let mut config = fronde_hub::config::load(&p.config).unwrap();
    config.web = Some(toml::from_str("auth = 'none'").unwrap());
    let error = fronde::check::check(&config, &mut Vec::new())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("password"), "{error:#}");

    git(
        &p.root,
        &["worktree", "remove", p.checkout(2).to_str().unwrap()],
    );
    p.cli(&["detach", "2"], true);
    fronde::check::check(&config, &mut Vec::new())
        .await
        .unwrap();
    let (connector, _) = fake_connector();
    let addr = start_with(config, connector, &site(p._dir.path())).await;
    assert_eq!(get(addr, "/", None).await.status(), 200);
}

#[tokio::test]
async fn a_hub_without_chat_serves_no_bound_task_files() {
    let p = Project::with_task();
    let mut config = fronde_hub::config::load(&p.config).unwrap();
    config.web = None;
    config.agent.sandbox = false;
    let (connector, seen) = fake_connector();
    let addr = start_with(config, connector, &site(p._dir.path())).await;
    assert_eq!(get(addr, "/health", None).await.status(), 200);
    for path in ["/ws/projects/2", "/ws/files/2/raw?path=checkout/story"] {
        assert_eq!(get(addr, path, None).await.status(), 404);
    }
    assert!(seen.lock().unwrap().is_none());
}

#[test]
fn no_task_owns_an_existing_checkout_and_no_command_discards_user_files() {
    let p = Project::new();
    p.register();
    p.cli(&["task", "blog", "One"], true);
    p.cli(&["task", "blog", "Two"], true);
    let first = p.checkout(2);
    let second = p.checkout(3);
    let branch = git(&first, &["branch", "--show-current"]);
    assert_ne!(git(&second, &["branch", "--show-current"]), branch);
    assert_eq!(fs::read_to_string(second.join("story")).unwrap(), "second");
    fs::write(first.join("new"), "keep me").unwrap();
    p.cli(&["detach", "2"], false);
    p.cli(&["remove", "blog"], false);
    assert_eq!(fs::read_to_string(first.join("new")).unwrap(), "keep me");
    p.cli(&["detach", "3"], false);
    let listed = p.cli(&["tasks"], true);
    assert!(listed.contains(&branch));
    git(&p.root, &["worktree", "remove", second.to_str().unwrap()]);
    p.cli(&["detach", "3"], true);
    assert!(!p.cli(&["tasks"], true).contains("fronde/3-"));
    assert!(p.root.join(".git").is_dir());
    assert!(first.join("new").is_file());
}

#[test]
fn unsafe_inputs_config_and_moved_repositories_fail_closed() {
    let p = Project::new();
    let path = p.root.to_str().unwrap();
    for invalid in [
        "alice/../blog",
        "alice/blog?token",
        "https://x/y",
        "alice/.",
    ] {
        p.cli(&["add", "blog", path, "--github", invalid], false);
    }
    p.cli(&["add", "blog", p.data.to_str().unwrap()], false);
    p.register();
    p.cli(&["add", "blog", path], false);
    p.cli(&["add", "alias", path], false);
    for base in ["--help", "../main", "HEAD:story", "missing", "HEAD~1"] {
        p.cli(
            &["task", "blog", "No task", &format!("--base={base}")],
            false,
        );
    }
    let marker = p.root.join("config-ran");
    let cmd = format!("touch '{}'", marker.display());
    git(&p.root, &["config", "filter.evil.smudge", &cmd]);
    p.cli(&["task", "blog", "No filter"], false);
    assert!(!marker.exists());
    git(&p.root, &["config", "--unset", "filter.evil.smudge"]);
    git(&p.root, &["config", "include.path", "untrusted"]);
    p.cli(&["task", "blog", "No include"], false);
    assert!(!p.checkout(2).exists());
    git(&p.root, &["config", "--unset", "include.path"]);
    let saved = p.root.with_file_name("original");
    fs::rename(&p.root, &saved).unwrap();
    symlink(&saved, &p.root).unwrap();
    p.cli(&["task", "blog", "No links"], false);
    p.cli(&["remove", "blog"], true);
    assert!(saved.join(".git").is_dir());
}

#[test]
fn detach_waits_for_git_and_keeps_the_branch_and_the_main_checkout() {
    let p = Project::new();
    p.register();
    let commit = git(&p.root, &["rev-parse", "HEAD"]);
    p.cli(&["task", "blog", "Commit task", "--base", &commit], true);
    let checkout = p.checkout(2);
    let branch = git(&checkout, &["branch", "--show-current"]);
    let moved = checkout.with_file_name("moved");
    fs::rename(&checkout, &moved).unwrap();
    // Disappearance alone is not consent to forget a registered worktree.
    p.cli(&["detach", "2"], false);
    symlink(&p.root, &checkout).unwrap();
    p.cli(&["detach", "2"], false);
    fs::remove_file(&checkout).unwrap();
    fs::rename(&moved, &checkout).unwrap();
    git(&p.root, &["worktree", "remove", checkout.to_str().unwrap()]);
    p.cli(&["detach", "2"], true);
    p.cli(&["remove", "blog"], true);
    assert_eq!(git(&p.root, &["rev-parse", &branch]), commit);
    assert_eq!(
        fs::read_to_string(p.root.join("story")).unwrap(),
        "uncommitted"
    );
}

#[test]
fn a_new_repository_at_the_same_path_does_not_inherit_the_project() {
    let p = Project::new();
    p.register();
    let moved = p.root.with_file_name("other");
    fs::rename(&p.root, &moved).unwrap();
    fs::create_dir(&p.root).unwrap();
    git(&p.root, &["init", "-b", "main"]);
    git(&p.root, &["commit", "--allow-empty", "-m", "unrelated"]);
    p.cli(&["task", "blog", "Not the same repo"], false);
    assert!(!p.checkout(2).exists());
}

#[test]
fn no_repository_access_without_the_sandbox_or_through_a_linked_git_directory() {
    let p = Project::new();
    let meta = p.root.join(".git");
    let other = p.root.with_file_name("elsewhere");
    fs::rename(&meta, &other).unwrap();
    symlink(&other, &meta).unwrap();
    let add = ["add", "blog", p.root.to_str().unwrap()];
    p.cli(&add, false);
    fs::remove_file(&meta).unwrap();
    fs::rename(&other, &meta).unwrap();
    let original = fs::read_to_string(&p.config).unwrap();
    fs::write(&p.config, format!("{original}\n[agent]\nsandbox = false\n")).unwrap();
    p.cli(&add, false);
}
