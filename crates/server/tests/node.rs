//! A node run inside a process, as the desktop application runs it: it starts on a free port,
//! answers and stops.

use std::path::Path;

const PASSWORD: &str = "a long enough passphrase";

/// A node with a chat, whose agent finds no program and runs in no systemd scope.
fn config(dir: &Path) -> fronde_hub::config::Config {
    let private = |name: &str, content: &str| {
        let file = dir.join(name);
        fronde_hub::private::write(&file, content).unwrap();
        file.display().to_string()
    };
    let token = private("token", "0123456789abcdef0123456789abcdef");
    let password = private("password", PASSWORD);
    let programs = dir.join("programs");
    std::fs::create_dir_all(&programs).unwrap();
    let text = format!(
        "[server]\nlisten = \"127.0.0.1:0\"\ntoken = {{ file = {token:?} }}\n\
         [data]\ndir = {:?}\ntimezone = \"Europe/Paris\"\n[memory]\ngit = false\n\
         [secrets]\nbackend = \"file\"\nmaster_key = {{ file = {:?} }}\n\
         [web]\npassword = {{ file = {password:?} }}\n\
         [agent]\nenv = {{ PATH = {:?} }}\n\
         [agent.limits]\nmemory = \"none\"\ntotal_memory = \"none\"\ncpus = \"none\"\ntasks = \"none\"\n",
        dir.join("data").display().to_string(),
        dir.join("master.key").display().to_string(),
        programs.display().to_string(),
    );
    toml::from_str(&text).unwrap()
}

async fn start(dir: &Path) -> fronde::node::Node {
    let site = dir.join("site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("index.html"), "<!doctype html>").unwrap();
    let helper = Path::new(env!("CARGO_BIN_EXE_fronde"));
    fronde::start_node(config(dir), helper, &site)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_node_answers_on_a_free_port_and_stops() {
    let dir = tempfile::tempdir().unwrap();
    let node = start(dir.path()).await;
    let address = node.address();
    assert!(
        address.ip().is_loopback() && address.port() != 0,
        "{address}"
    );
    assert!(node.requests().is_some());

    let session = node.session().expect("the chat asks for a sign-in");
    let (name, value) = session.cookie();
    let cookie = format!("{name}={}", secrecy::ExposeSecret::expose_secret(&value));
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .pool_max_idle_per_host(0)
        .build()
        .unwrap();
    let page = format!("http://{address}/");
    // Everyone else still signs in.
    let stranger = client.get(&page).send().await.unwrap();
    assert_eq!(stranger.status(), 303);
    assert_eq!(stranger.headers()["location"], "/sign-in");
    let owner = client.get(&page).header("cookie", cookie).send().await;
    assert_eq!(owner.unwrap().status(), 200);

    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let running = tokio::spawn(node.run_until(async {
        let _ = stopped.await;
    }));
    fronde::healthcheck(address).await.unwrap();
    stop.send(()).unwrap();
    running.await.unwrap();
    assert!(fronde::healthcheck(address).await.is_err());
    // The data directory is free again: another node starts on it.
    start(dir.path()).await.run_until(async {}).await;
}
