//! `exec_in_folder`: the card, the approvals, the turns that may ask, and the command's
//! confinement through the real `fronde __confine` helper. The threads' agents are fake; the
//! commands are shells, and so is the confined process that stands for an agent beside them.

#![cfg(target_os = "linux")]

use fronde::thread_control::ThreadBridge;
use fronde_agent::acp::{AgentClient, AgentSpec};
use fronde_agent::assistant::{Assistant, Connector};
use fronde_agent::confine::{Confine, Support};
use fronde_agent::fake::{FakeScript, fake_agent, text_chunk};
use fronde_agent::log::Event;
use fronde_agent::redact::Held;
use fronde_agent::threads::{ThreadId, Threads, thread_dirs};
use fronde_db::DatabaseConnection;
use fronde_hub::Hub;
use fronde_hub::config::Config;
use fronde_hub::threads::ThreadControl;
use fronde_protocol::{Card, RequestId, Response};
use fronde_requests::Requests;
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, ClientConfig};
use rmcp::service::RunningService;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rustix::fs::{Mode, OFlags};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::os::fd::AsRawFd as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const WAIT: Duration = Duration::from_secs(60);
/// What a task of a sub-agent says, so that the fake agent knows it plays one.
const SUB_AGENT: &str = "sub-agent";
/// A secret that only the agent's environment holds.
const MARKER: &str = "marker-of-the-agents-environment";
/// A secret that the node holds.
const HELD: &str = "canary-held-value";

/// A secret that the node holds, longer than a line of a card.
fn long_held() -> String {
    format!("canary-long-{}", "a1b2c3d4".repeat(50))
}

type Client = RunningService<rmcp::RoleClient, ClientConfig>;

/// Whether this kernel can confine a command (Landlock ABI 6 or later). When it cannot, the
/// tests have nothing to check; with `FRONDE_REQUIRE_LANDLOCK=1` (CI on a kernel that has it),
/// that is a failure.
fn landlock() -> bool {
    let support = Support::probe();
    let ready = support.ready() && support.scopes();
    if !ready {
        assert!(
            std::env::var_os("FRONDE_REQUIRE_LANDLOCK").is_none(),
            "FRONDE_REQUIRE_LANDLOCK is set, but this kernel cannot confine a command \
             ({support:?})"
        );
        eprintln!("this kernel cannot confine a command ({support:?}): nothing to check");
    }
    ready
}

/// The configuration of a node in `root`.
fn configuration(root: &Path) -> Config {
    let data = root.join("data");
    let file = root.join("config/fronde.toml");
    std::fs::write(
        &file,
        format!(
            r#"
[server]
token = {{ env = "FRONDE_TEST_SERVER_TOKEN" }}
[data]
dir = "{}"
timezone = "Europe/Paris"
[memory]
git = false
[secrets]
backend = "file"
master_key = {{ file = "{}" }}
[agent]
read = ["{}"]
env = {{ EXEC_TEST_VARIABLE = "from the configuration", GNUPGHOME = "{}" }}
"#,
            data.display(),
            root.join("config/master.key").display(),
            root.join("readable").display(),
            root.join("keys").display(),
        ),
    )
    .unwrap();
    fronde_hub::config::load(&file).unwrap()
}

/// A node's hub with `exec_in_folder`, its threads' agents fake and holding each turn open until
/// `gate` is notified.
struct Bench {
    root: tempfile::TempDir,
    data: PathBuf,
    db: DatabaseConnection,
    addr: SocketAddr,
    threads: Arc<Threads>,
    requests: Arc<Requests>,
    tokens: Arc<Mutex<Vec<(ThreadId, String)>>>,
    gate: Arc<Notify>,
    /// How the agent is confined, and the main thread's agent starts.
    confine: Confine,
    spec: AgentSpec,
}

impl Bench {
    async fn new() -> Self {
        Self::with_workspace(None).await
    }

    /// With the main thread's working folder at `workspace` under the root, outside the data
    /// directory, rather than in it.
    async fn with_workspace(workspace: Option<&str>) -> Self {
        Self::with_folders(workspace, None).await
    }

    /// [`Bench::with_workspace`], with the main thread's home at `home` under the root too.
    async fn with_folders(workspace: Option<&str>, home: Option<&str>) -> Self {
        let root = tempfile::tempdir().unwrap();
        for directory in [
            "config",
            "readable",
            "project",
            "outside",
            "owner/.claude",
            "owner/.config/gh",
            "keys",
        ] {
            std::fs::create_dir_all(root.path().join(directory)).unwrap();
        }
        std::fs::write(root.path().join("project/in"), "content\n").unwrap();
        std::fs::write(root.path().join("outside/secret"), "outside-secret").unwrap();
        std::fs::write(root.path().join("readable/note"), "agent-read-secret").unwrap();
        let data = root.path().join("data");
        let config = configuration(root.path());
        let helper = Path::new(env!("CARGO_BIN_EXE_fronde"));
        let confine = fronde::agent_confine(&config, helper).unwrap();
        let db = fronde_db::open(&data).await.unwrap();
        let gate = Arc::new(Notify::new());
        let tokens: Arc<Mutex<Vec<(ThreadId, String)>>> = Arc::default();
        let connector: Connector = Arc::new({
            let (tokens, gate) = (tokens.clone(), gate.clone());
            move |spec: &AgentSpec, resume, events| {
                tokens
                    .lock()
                    .unwrap()
                    .push((spec.thread, spec.hub_token.expose_secret().to_owned()));
                let script = FakeScript {
                    updates: vec![text_chunk("Je regarde."), text_chunk(" Voilà.")],
                    pause: Some((1, gate.clone())),
                    ..FakeScript::default()
                };
                let spec = spec.clone();
                Box::pin(async move {
                    let (transport, _) = fake_agent(script);
                    AgentClient::connect(transport, &spec, resume, events).await
                })
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut main = thread_dirs(&data, ThreadId::MAIN);
        if let Some(workspace) = workspace {
            main.work = root.path().join(workspace);
            std::fs::create_dir_all(&main.work).unwrap();
        }
        if let Some(home) = home {
            main.home = root.path().join(home);
            std::fs::create_dir_all(&main.home).unwrap();
        }
        let spec = AgentSpec {
            thread: ThreadId::MAIN,
            provider: &fronde_agent::provider::Provider::CLAUDE,
            command: vec!["claude-agent-acp".into()],
            env: config.agent.env.clone().into_iter().collect(),
            cwd: main.work,
            read_only_workspace: false,
            home: main.home,
            hub_url: format!("http://{addr}/mcp"),
            hub_token: SecretString::from(String::new()),
            oauth_token: None,
            secret_env: Vec::new(),
            system_prompt: String::new(),
            usage: None,
            account: Some("claude".into()),
            write: Vec::new(),
            read: Vec::new(),
            held: Held {
                configured: vec![HELD.into(), long_held().into()].into(),
                store: None,
            },
        };
        let threads = Threads::open(db.clone(), &data, spec.clone(), connector)
            .await
            .unwrap();
        let requests = Requests::open(db.clone(), threads.clone()).await.unwrap();
        threads.set_requests(&requests).await;
        // A home of the test's own: what Fronde refuses depends on what the home holds.
        let owner = root.path().join("owner");
        let runner =
            fronde::exec::folder_runner_for(&config, helper, &confine, threads.clone(), || {
                vec![owner]
            })
            .unwrap()
            .expect("the agent is confined");
        let control: Arc<dyn ThreadControl> = Arc::new(ThreadBridge(threads.clone()));
        let hub = Hub::start(
            config,
            db.clone(),
            vec![],
            Some(requests.clone()),
            Some(control),
            None,
        )
        .await
        .unwrap();
        hub.offer_exec(runner).unwrap();
        let app = fronde::router(
            Arc::new(hub),
            SecretString::from(TOKEN),
            Some(threads.clone()),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            root,
            data,
            db,
            addr,
            threads,
            requests,
            tokens,
            gate,
            confine,
            spec,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.path().canonicalize().unwrap().join(name)
    }

    /// The main thread's working folder.
    fn work(&self) -> PathBuf {
        thread_dirs(&self.data, ThreadId::MAIN)
            .work
            .canonicalize()
            .unwrap()
    }

    async fn assistant(&self, id: ThreadId) -> Arc<Assistant> {
        self.threads.assistant(id).await.unwrap().unwrap()
    }

    fn token_of(&self, id: ThreadId) -> Option<String> {
        self.tokens
            .lock()
            .unwrap()
            .iter()
            .rfind(|(thread, _)| *thread == id)
            .map(|(_, token)| token.clone())
    }

    /// The token of thread `id`'s agent, once it starts.
    async fn started(&self, id: ThreadId) -> String {
        timeout(WAIT, async {
            loop {
                if let Some(token) = self.token_of(id) {
                    return token;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the agent never started")
    }

    /// A message of the owner's to the main thread: its turn is held, and its agent's client.
    async fn turn(&self) -> Client {
        self.assistant(ThreadId::MAIN)
            .await
            .send("Salut".into())
            .await;
        let token = self.started(ThreadId::MAIN).await;
        self.client(&token).await
    }

    async fn client(&self, token: &str) -> Client {
        let transport = StreamableHttpClientTransport::from_config(
            StreamableHttpClientTransportConfig::with_uri(format!("http://{}/mcp", self.addr))
                .auth_header(token),
        );
        timeout(WAIT, ClientConfig::default().serve(transport))
            .await
            .unwrap()
            .unwrap()
    }

    /// The cards shown in the main thread, in order.
    async fn cards(&self) -> Vec<(RequestId, Card)> {
        self.assistant(ThreadId::MAIN)
            .await
            .log()
            .since(0)
            .into_iter()
            .filter_map(|entry| match entry.event {
                Event::Request { id, card, .. } => Some((id, card)),
                _ => None,
            })
            .collect()
    }

    /// The card number `index`, counted from 0, once it is shown.
    async fn card(&self, index: usize) -> (RequestId, Card) {
        timeout(WAIT, async {
            loop {
                if let Some(card) = self.cards().await.into_iter().nth(index) {
                    return card;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("no card was shown")
    }

    async fn answer(&self, id: RequestId, choice: &str) {
        let response = Response::Permission {
            choice: choice.into(),
        };
        self.requests.answer(id, response, "alix").await.unwrap();
    }

    /// Runs `script` in `folder`, answering the card with `choice` when one is due.
    async fn run(
        &self,
        client: &Client,
        folder: &Path,
        script: &str,
        write: bool,
        choice: Option<&str>,
    ) -> Value {
        let before = self.cards().await.len();
        let call = call_in_background(client, arguments(folder, script, write));
        if let Some(choice) = choice {
            let (id, _) = self.card(before).await;
            self.answer(id, choice).await;
        }
        let result = timeout(WAIT, call).await.unwrap().unwrap();
        assert_eq!(
            self.cards().await.len(),
            before + usize::from(choice.is_some()),
            "{result}"
        );
        result
    }
}

fn arguments(folder: &Path, script: &str, write: bool) -> Value {
    json!({"folder": folder, "program": "sh", "args": ["-c", script], "write": write})
}

fn call_in_background(client: &Client, arguments: Value) -> tokio::task::JoinHandle<Value> {
    let peer = client.peer().clone();
    tokio::spawn(async move {
        let params = CallToolRequestParams::new("exec_in_folder")
            .with_arguments(arguments.as_object().unwrap().clone());
        let result = peer.call_tool(params).await.unwrap();
        match &result.content[0] {
            rmcp::model::ContentBlock::Text(text) => serde_json::from_str(&text.text).unwrap(),
            other => panic!("{other:?}"),
        }
    })
}

async fn call(client: &Client, arguments: Value) -> Value {
    timeout(WAIT, call_in_background(client, arguments))
        .await
        .unwrap()
        .unwrap()
}

fn error(result: &Value) -> &str {
    result["error"]
        .as_str()
        .unwrap_or_else(|| panic!("not refused: {result}"))
}

fn stdout(result: &Value) -> &str {
    result["result"]["stdout"]
        .as_str()
        .unwrap_or_else(|| panic!("no output: {result}"))
}

/// The process number `file` holds, once a command wrote it.
async fn process_in(file: &Path) -> String {
    timeout(WAIT, async {
        loop {
            if let Ok(pid) = std::fs::read_to_string(file)
                && pid.ends_with('\n')
            {
                return pid.trim().to_owned();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the command never wrote {}", file.display()))
}

/// Waits for the process whose number `file` holds to be gone.
async fn gone(file: &Path) {
    let pid = process_in(file).await;
    timeout(WAIT, async {
        // A zombie has no command line left.
        while std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|line| !line.is_empty()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the command was not stopped");
}

#[tokio::test]
async fn each_choice_of_the_card_lasts_as_it_says() {
    if !landlock() {
        return;
    }
    let bench = Bench::new().await;
    let client = bench.turn().await;
    let project = bench.path("project");

    // "Cette fois": the next call asks again.
    let result = bench
        .run(&client, &project, "cat in", false, Some("once"))
        .await;
    assert_eq!(result["result"]["exit_code"], 0, "{result}");
    assert_eq!(stdout(&result), "content\n");
    let (_, card) = bench.card(0).await;
    let Card::Permission { body, options, .. } = card else {
        panic!("{card:?}");
    };
    let body = body.unwrap();
    for shown in [
        "Conversation : Fronde (n° 1)",
        &format!("Dossier : {}", project.display()),
        "Accès : lecture seule",
        "sh -c 'cat in'",
    ] {
        assert!(body.contains(shown), "{shown}: {body}");
    }
    let labels: Vec<_> = options.into_iter().filter_map(|o| o.label).collect();
    assert_eq!(
        labels,
        [
            "Cette fois",
            "Pour cette conversation",
            "Toujours pour ce dossier",
            "Refuser"
        ]
    );

    // "Refuser": nothing runs.
    let result = bench
        .run(&client, &project, "echo ran", false, Some("refuse"))
        .await;
    assert!(error(&result).contains("refused"), "{result}");

    // "Pour cette conversation": reading goes on without a card, writing asks again.
    bench
        .run(&client, &project, "true", false, Some("conversation"))
        .await;
    let result = bench.run(&client, &project, "cat in", false, None).await;
    assert_eq!(stdout(&result), "content\n");
    bench
        .run(&client, &project, "true", true, Some("conversation"))
        .await;
    bench.run(&client, &project, "true", true, None).await;
    bench.run(&client, &project, "true", false, None).await;
    let key = project.to_str().unwrap();
    let stored = fronde_db::exec_approvals::find(&bench.db, key)
        .await
        .unwrap();
    assert!(stored.is_none(), "{stored:?}");

    // "Toujours pour ce dossier": kept in the database, for reading or for writing.
    let outside = bench.path("outside");
    let key = outside.to_str().unwrap();
    bench
        .run(&client, &outside, "true", false, Some("always"))
        .await;
    let stored = fronde_db::exec_approvals::find(&bench.db, key)
        .await
        .unwrap();
    assert!(!stored.unwrap().write);
    bench.run(&client, &outside, "true", false, None).await;
    bench
        .run(&client, &outside, "true", true, Some("always"))
        .await;
    let stored = fronde_db::exec_approvals::find(&bench.db, key)
        .await
        .unwrap();
    assert!(stored.unwrap().write);
    bench.run(&client, &outside, "true", true, None).await;
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn the_command_reaches_its_folder_and_the_working_folder_only() {
    if !landlock() {
        return;
    }
    let bench = Bench::new().await;
    let client = bench.turn().await;
    let project = bench.path("project");
    let work = bench.work();
    let home = thread_dirs(&bench.data, ThreadId::MAIN).home;
    std::fs::write(home.join("settings"), "home-secret").unwrap();
    let script = format!(
        "export LC_ALL=C; cat in; cat {outside}/secret {readable}/note {home}/settings; \
         echo new > made; cp in {work}/result; \
         [ \"$HOME\" = \"$TMPDIR\" ] && echo cache > \"$HOME/cache\" && echo a home to write; \
         printf '%s\\n' \"$EXEC_TEST_VARIABLE\" \"$HOME\" \"${{FRONDE_HUB_TOKEN-no token}}\"",
        outside = bench.path("outside").display(),
        readable = bench.path("readable").display(),
        home = home.display(),
        work = work.display(),
    );

    let result = bench
        .run(&client, &project, &script, false, Some("once"))
        .await;
    let lines: Vec<&str> = stdout(&result).lines().collect();
    let [content, writable, variable, temporary, token] = lines[..] else {
        panic!("{result}");
    };
    assert_eq!(
        [content, writable, variable, token],
        [
            "content",
            "a home to write",
            "from the configuration",
            "no token"
        ]
    );
    // `HOME` is the command's temporary directory, in the agent's `tmp`.
    let temporaries = home.canonicalize().unwrap().join("tmp/exec-");
    assert!(
        temporary.starts_with(temporaries.to_str().unwrap()),
        "{temporary}"
    );
    let denied = result["result"]["stderr"].as_str().unwrap();
    assert_eq!(
        denied.matches("Permission denied").count(),
        4,
        "three reads outside and one write in a read-only folder: {denied}"
    );
    assert!(!project.join("made").exists());
    assert_eq!(
        std::fs::read_to_string(work.join("result")).unwrap(),
        "content\n"
    );
    // Its temporary directory goes with it.
    assert_eq!(std::fs::read_dir(home.join("tmp")).unwrap().count(), 0);

    let result = bench
        .run(&client, &project, "echo new > made", true, Some("once"))
        .await;
    assert_eq!(result["result"]["exit_code"], 0, "{result}");
    assert_eq!(
        std::fs::read_to_string(project.join("made")).unwrap(),
        "new\n"
    );
    bench.gate.notify_waiters();
}

/// What an approved program must not reach: another process's environment and memory (the
/// agent's holds its tokens), the hub's port, and a descriptor Fronde left open. The process
/// beside it stands for the agent: started through the helper with the agent's rules.
#[tokio::test]
async fn a_command_reaches_no_other_process_hub_or_open_descriptor() {
    if !landlock() {
        return;
    }
    let bench = Bench::new().await;
    let client = bench.turn().await;
    let project = bench.path("project");
    let work = bench.work();
    // Not close-on-exec: every process the test starts inherits it, but for the helper's.
    let open =
        rustix::fs::open(bench.path("outside/secret"), OFlags::RDONLY, Mode::empty()).unwrap();
    let descriptor = open.as_raw_fd();
    let inherited = format!("[ -L /proc/self/fd/{descriptor} ]");
    let control = tokio::process::Command::new("sh")
        .args(["-c", &inherited])
        .status()
        .await
        .unwrap();
    assert!(control.success(), "the descriptor is not inherited at all");
    let connect = format!("bash -c 'exec 3<>/dev/tcp/127.0.0.1/{}'", bench.addr.port());

    let mut spec = bench.spec.clone();
    spec.command = vec![
        "sh".into(),
        "-c".into(),
        format!(
            "{inherited} && echo > descriptor; {connect} && echo > hub; echo $$ > pid; \
             read line"
        ),
    ];
    let secrets = vec![("FRONDE_HUB_TOKEN".to_owned(), MARKER.to_owned())];
    let helper = bench.confine.command_with(&spec, secrets).unwrap();
    let _agent = tokio::process::Command::new(&helper.program)
        .args(&helper.args)
        .envs(helper.env.iter().map(|(name, value)| (name, value)))
        // It waits on this pipe, as the shell: an `exec` would empty its `environ` for a moment.
        .stdin(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let agent = process_in(&work.join("pid")).await;
    // The agent reaches the hub, and gets no descriptor either.
    assert!(work.join("hub").exists(), "the agent cannot reach the hub");
    assert!(!work.join("descriptor").exists());
    // What the command tries to read is there to be read.
    let environment = std::fs::read(format!("/proc/{agent}/environ")).unwrap();
    assert!(String::from_utf8_lossy(&environment).contains(MARKER));

    let node = std::process::id();
    let script = format!(
        "export LC_ALL=C; cat /proc/{agent}/environ; head -c 1 /proc/{agent}/mem; \
         cat /proc/{node}/environ; {inherited} && echo descriptor open; \
         {connect} && echo hub reached; \
         cat /proc/self/environ | tr '\\0' '\\n' | grep -c '^EXEC_TEST_VARIABLE='; \
         [ ! -e /proc/self/fd/3 ] && ls /proc/self/fd"
    );
    let result = bench
        .run(&client, &project, &script, false, Some("once"))
        .await;
    // Only its own environment, and the standard descriptors: 3 is not open in the shell, and
    // `ls` opens it to list the directory.
    assert_eq!(stdout(&result), "1\n0\n1\n2\n3\n", "{result}");
    let denied = result["result"]["stderr"].as_str().unwrap();
    for refused in [
        format!("/proc/{agent}/environ: Permission denied"),
        format!("'/proc/{agent}/mem' for reading: Permission denied"),
        format!("/proc/{node}/environ: Permission denied"),
        "connect: Permission denied".to_owned(),
    ] {
        assert!(denied.contains(&refused), "{refused}: {denied}");
    }
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn a_refused_folder_shows_no_card() {
    if !landlock() {
        return;
    }
    let bench = Bench::new().await;
    let client = bench.turn().await;
    let link = bench.path("project/link");
    std::os::unix::fs::symlink(&bench.data, &link).unwrap();
    for (folder, why) in [
        (bench.data.clone(), "no command may reach"),
        (bench.work(), "run the program yourself"),
        (bench.path("config"), "no command may reach"),
        (link, "no command may reach"),
        // It holds the data and the configuration.
        (bench.root.path().to_path_buf(), "home"),
        (PathBuf::from("/"), "home"),
        (PathBuf::from("/proc"), "no command may reach"),
        (bench.path("owner/.claude"), "hidden folder"),
        (bench.path("owner/.config/gh"), "hidden folder"),
        // `[agent] env` names it.
        (bench.path("keys"), "no command may reach"),
        (bench.path("absent"), "cannot find"),
        (PathBuf::from("project"), "absolute"),
    ] {
        let result = call(&client, arguments(&folder, "true", false)).await;
        assert!(error(&result).contains(why), "{folder:?}: {result}");
    }
    // Where programs are run from is read, never written.
    let result = call(&client, arguments(Path::new("/usr"), "true", true)).await;
    assert!(error(&result).contains("programs are run from"), "{result}");
    assert!(bench.cards().await.is_empty());
    bench.gate.notify_waiters();
}

/// A command line is shown, kept and read by other processes: no secret of the node goes in one.
#[tokio::test]
async fn a_command_with_a_held_secret_does_not_run() {
    if !landlock() {
        return;
    }
    let bench = Bench::new().await;
    let client = bench.turn().await;
    let project = bench.path("project");
    let folder = project.join(HELD);
    std::fs::create_dir(&folder).unwrap();
    let long = long_held();
    assert!(long.len() > 300, "the card would cut it into lines");
    let refused = |result: &Value| {
        let refusal = error(result);
        assert!(refusal.contains("holds a secret"), "{result}");
        assert!(!refusal.contains("canary"), "{result}");
    };

    for held in [
        arguments(&folder, "true", false),
        arguments(&project, &format!("echo {HELD} > ran"), true),
        json!({"folder": project, "program": HELD}),
        json!({"folder": project, "program": "echo", "args": ["--token", long.as_str()]}),
    ] {
        refused(&call(&client, held).await);
    }
    assert!(bench.cards().await.is_empty());

    // An approved folder runs without a card, and refuses the same.
    bench
        .run(&client, &project, "true", true, Some("conversation"))
        .await;
    refused(
        &call(
            &client,
            arguments(&project, &format!("echo {HELD} > ran"), true),
        )
        .await,
    );
    assert!(!project.join("ran").exists());
    bench.gate.notify_waiters();
}

/// As the agent of a review, which may read its workspace and not write it.
#[tokio::test]
async fn a_command_writes_no_read_only_workspace() {
    if !landlock() {
        return;
    }
    let bench = Bench::with_workspace(Some("parent/work")).await;
    let project = bench.path("project");
    let parent = bench.path("parent");
    let work = parent.join("work");
    std::fs::create_dir(work.join("inside")).unwrap();
    std::fs::write(work.join("read"), "workspace\n").unwrap();
    let run = async |read_only_workspace: bool, folder: &Path, write: bool| {
        let mut spec = bench.spec.clone();
        spec.read_only_workspace = read_only_workspace;
        let command = fronde_agent::exec::Command {
            program: "sh".into(),
            args: vec![
                "-c".into(),
                format!("cd {} && cat read && echo > made", work.display()),
            ],
            folder: folder.to_path_buf(),
            write,
            timeout: WAIT,
        };
        fronde_agent::exec::run(&bench.confine, &spec, &command, CancellationToken::new()).await
    };
    // A folder beside the workspace, and one that holds it, read only.
    for folder in [&project, &parent] {
        let output = run(true, folder, false).await.unwrap();
        assert_eq!(output.stdout, "workspace\n", "{output:?}");
        assert!(!work.join("made").exists(), "{output:?}");
    }
    let main_home = bench.spec.home.canonicalize().unwrap();
    for (read_only_workspace, folder, write, why) in [
        // The write grant would reach the workspace.
        (true, parent.clone(), true, "which you may only read"),
        (true, work.clone(), false, "run the program yourself"),
        (false, work.join("inside"), true, "run the program yourself"),
        // The command's temporary directory would be writable in a read-only folder.
        (false, main_home, false, "which overlaps"),
    ] {
        let error = run(read_only_workspace, &folder, write).await.unwrap_err();
        let error = format!("{error:#}");
        assert!(error.contains(why), "{}: {error}", folder.display());
    }
    assert!(!work.join("made").exists());
    let output = run(false, &project, false).await.unwrap();
    assert_eq!(output.stdout, "workspace\n", "{output:?}");
    assert!(work.join("made").exists(), "{output:?}");
}

/// A folder that holds the thread's working folder: the card says that this one keeps its access.
#[tokio::test]
async fn the_card_of_a_parent_folder_names_the_working_folders_access() {
    if !landlock() {
        return;
    }
    let bench = Bench::with_workspace(Some("parent/work")).await;
    let client = bench.turn().await;
    let parent = bench.path("parent");
    let script = "echo > work/made && echo kept; echo > made || echo refused";
    let result = bench
        .run(&client, &parent, script, false, Some("once"))
        .await;
    assert_eq!(stdout(&result), "kept\nrefused\n", "{result}");
    let (_, card) = bench.card(0).await;
    let Card::Permission { body, .. } = card else {
        panic!("{card:?}");
    };
    let body = body.unwrap();
    for shown in [
        "Accès : lecture seule",
        "Le dossier de la conversation garde son accès : lecture et écriture",
    ] {
        assert!(body.lines().any(|line| line == shown), "{shown}: {body}");
    }
    bench.gate.notify_waiters();
}

/// The home of this user in `/etc/passwd`, which the test reads on its own.
fn listed_home() -> Option<PathBuf> {
    let user = rustix::process::getuid().as_raw().to_string();
    let accounts = std::fs::read_to_string("/etc/passwd").ok()?;
    accounts
        .lines()
        .map(|line| line.split(':').collect::<Vec<_>>())
        .find(|fields| fields.get(2) == Some(&user.as_str()))
        .and_then(|fields| fields.get(5).map(PathBuf::from))
}

/// The wiring of the node: its runner takes both homes, from the environment and from the
/// password database, and refuses without the account's. In a process of its own, whose `HOME`
/// is not the account's.
#[tokio::test]
async fn the_node_takes_both_homes_of_the_owner() {
    const CHILD: &str = "FRONDE_TEST_OTHER_HOME";
    if !landlock() {
        return;
    }
    if std::env::var_os(CHILD).is_none() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join(".claude")).unwrap();
        let output = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "the_node_takes_both_homes_of_the_owner"])
            .env("HOME", home.path())
            .env(CHILD, "1")
            .kill_on_drop(true)
            .output();
        let output = timeout(WAIT, output).await.unwrap().unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && text.contains("1 passed"),
            "{text}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let homes = fronde_agent::confine::owner_homes();
    let helper = Path::new(env!("CARGO_BIN_EXE_fronde"));
    if let Some(account) = listed_home() {
        assert_eq!(homes, [home.clone(), account]);
    }
    // A user that is not in the password database, as in some containers: the node refuses.
    if homes.is_empty() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("readable")).unwrap();
        std::fs::create_dir(root.path().join("config")).unwrap();
        let error = fronde::agent_confine(&configuration(root.path()), helper).unwrap_err();
        assert!(
            format!("{error:#}").contains("password database"),
            "{error:#}"
        );
        return;
    }
    assert_eq!(homes[0], home);
    let bench = Bench::new().await;
    let config = fronde_hub::config::load(&bench.path("config/fronde.toml")).unwrap();
    let runner =
        fronde::exec::folder_runner(&config, helper, &bench.confine, bench.threads.clone())
            .unwrap()
            .expect("the agent is confined");
    // Refused before anything in either home is listed.
    let account = homes
        .get(1)
        .map(|home| (home.clone(), "holds the owner's home"));
    for (folder, why) in [
        (home.join(".claude"), "hidden folder"),
        (home.clone(), "holds the owner's home"),
    ]
    .into_iter()
    .chain(account)
    {
        let error = runner
            .folder(ThreadId::MAIN, &folder, false)
            .await
            .unwrap_err();
        assert!(error.contains(why), "{}: {error}", folder.display());
    }
}

/// A path that no longer is the approved folder: a link now, or gone.
#[tokio::test]
async fn a_changed_folder_runs_nothing() {
    if !landlock() {
        return;
    }
    let bench = Bench::new().await;
    let project = bench.path("project");
    let link = bench.path("link");
    std::os::unix::fs::symlink(&project, &link).unwrap();
    for folder in [link, bench.path("gone")] {
        let command = fronde_agent::exec::Command {
            program: "true".into(),
            args: Vec::new(),
            folder: folder.clone(),
            write: false,
            timeout: WAIT,
        };
        let stop = CancellationToken::new();
        let error = fronde_agent::exec::run(&bench.confine, &bench.spec, &command, stop)
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "{} changed after the node checked it; give the folder's full path again",
                folder.display()
            )
        );
    }
}

/// A working folder that holds a credential folder: the refusal does not send the agent there.
#[tokio::test]
async fn a_credential_folder_in_the_working_folder_stays_refused() {
    if !landlock() {
        return;
    }
    let bench = Bench::with_workspace(Some("owner")).await;
    let client = bench.turn().await;
    let result = call(
        &client,
        arguments(&bench.path("owner/.claude"), "true", false),
    )
    .await;
    assert!(error(&result).contains("hidden folder"), "{result}");
    assert!(bench.cards().await.is_empty());
    bench.gate.notify_waiters();
}

/// With the data directory behind a link of the home, a working folder is still one the agent is
/// told to use itself, and a link in it to a credential folder is refused as that folder.
#[tokio::test]
async fn a_linked_data_directory_keeps_the_working_folder_refusal() {
    if !landlock() {
        return;
    }
    let bench = Bench::new().await;
    let client = bench.turn().await;
    let share = bench.path("owner/.local/share");
    std::fs::create_dir_all(&share).unwrap();
    std::os::unix::fs::symlink(&bench.data, share.join("fronde")).unwrap();
    std::fs::create_dir(bench.path("owner/.ssh")).unwrap();
    let work = bench.work();
    std::os::unix::fs::symlink(bench.path("owner/.ssh"), work.join("to-ssh")).unwrap();
    for (folder, why) in [
        (work.clone(), "run the program yourself"),
        (work.join("to-ssh"), "hidden folder"),
        (bench.data.clone(), "no command may reach"),
    ] {
        let result = call(&client, arguments(&folder, "true", false)).await;
        assert!(error(&result).contains(why), "{folder:?}: {result}");
    }
    assert!(bench.cards().await.is_empty());
    bench.gate.notify_waiters();
}

/// A folder whose grants would overlap is refused before the card.
#[tokio::test]
async fn a_folder_around_the_temporary_directory_shows_no_card() {
    if !landlock() {
        return;
    }
    let bench = Bench::with_folders(None, Some("parent/home")).await;
    let client = bench.turn().await;
    let result = call(&client, arguments(&bench.path("parent"), "true", false)).await;
    assert!(error(&result).contains("which overlaps"), "{result}");
    assert!(bench.cards().await.is_empty());
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn only_a_turn_of_the_owners_message_may_ask() {
    if !landlock() {
        return;
    }
    let bench = Bench::new().await;
    let client = bench.turn().await;
    let project = bench.path("project");
    fronde_db::exec_approvals::add(&bench.db, project.to_str().unwrap(), false)
        .await
        .unwrap();
    let run = arguments(&project, "echo ran", false);
    assert_eq!(stdout(&call(&client, run.clone()).await), "ran\n");

    // A sub-agent runs nothing, even in an approved folder.
    let params = CallToolRequestParams::new("threads_start")
        .with_arguments(json!({"task": SUB_AGENT}).as_object().unwrap().clone());
    client.call_tool(params).await.unwrap();
    let child = timeout(WAIT, async {
        loop {
            let found = bench
                .tokens
                .lock()
                .unwrap()
                .iter()
                .find_map(|(thread, _)| (*thread != ThreadId::MAIN).then_some(*thread));
            if let Some(child) = found {
                return child;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the sub-agent never started");
    let child = bench.client(&bench.started(child).await).await;
    let result = call(&child, run.clone()).await;
    assert!(error(&result).contains("sub-agent"), "{result}");

    // Once the sub-agent ends, its result wakes the main thread in a turn of wake origin.
    let main = bench.assistant(ThreadId::MAIN).await;
    timeout(WAIT, async {
        loop {
            bench.gate.notify_waiters();
            let entries = main.log().since(0);
            if entries
                .iter()
                .any(|entry| matches!(entry.event, Event::Woken { .. }))
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the main thread was never woken");
    let result = call(&client, run.clone()).await;
    assert!(
        error(&result).contains("owner's message started"),
        "{result}"
    );

    // No turn runs: refused too.
    timeout(WAIT, async {
        while main.current_turn().await.is_some() {
            bench.gate.notify_waiters();
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the turn never ended");
    let result = call(&client, run).await;
    assert!(
        error(&result).contains("owner's message started"),
        "{result}"
    );
}

#[tokio::test]
async fn a_timeout_the_end_of_the_turn_and_a_cancel_stop_the_command() {
    if !landlock() {
        return;
    }
    let bench = Bench::new().await;
    let client = bench.turn().await;
    let project = bench.path("project");
    fronde_db::exec_approvals::add(&bench.db, project.to_str().unwrap(), true)
        .await
        .unwrap();
    // A child of the shell, which only the kill of the whole group reaches.
    let script = |file: &str| format!("sleep 600 & echo $! > {file}; wait");

    let mut run = arguments(&project, &script("timed"), true);
    // Long enough for the shell to start on a loaded machine.
    run["timeout_ms"] = 10_000.into();
    let result = call(&client, run).await;
    assert_eq!(result["result"]["timed_out"], true, "{result}");
    gone(&project.join("timed")).await;

    // Dropping the call sends `notifications/cancelled`.
    let running = call_in_background(&client, arguments(&project, &script("cancelled"), true));
    process_in(&project.join("cancelled")).await;
    running.abort();
    gone(&project.join("cancelled")).await;

    // The owner stops the turn.
    let running = call_in_background(&client, arguments(&project, &script("stopped"), true));
    process_in(&project.join("stopped")).await;
    bench.assistant(ThreadId::MAIN).await.cancel().await;
    let result = timeout(WAIT, running).await.unwrap().unwrap();
    assert_eq!(result["result"]["stopped"], true, "{result}");
    gone(&project.join("stopped")).await;
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn the_command_line_gives_the_output_and_the_status() {
    if !landlock() {
        return;
    }
    let bench = Bench::new().await;
    bench.turn().await;
    let token = bench.started(ThreadId::MAIN).await;
    let project = bench.path("project");
    fronde_db::exec_approvals::add(&bench.db, project.to_str().unwrap(), false)
        .await
        .unwrap();
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_fronde"));
    command
        .args(["exec", "--in", ".", "--", "sh", "-c"])
        // The long output, then both streams and a status.
        .arg("head -c 100000 /dev/zero | tr '\\0' a; echo; echo end; echo oops >&2; exit 3")
        .current_dir(&project)
        .env("FRONDE_URL", format!("http://{}", bench.addr))
        .env("FRONDE_HUB_TOKEN", token)
        .env_remove("FRONDE_LOG")
        .kill_on_drop(true);
    let output = timeout(WAIT, command.output()).await.unwrap().unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(3), "{error}");
    assert_eq!(error, "oops\n");
    let out = String::from_utf8(output.stdout).unwrap();
    assert!(
        out.starts_with("aaaa") && out.ends_with("aaa\nend\n"),
        "{}",
        out.len()
    );
    assert!(out.contains(" bytes cut here]"), "{}", out.len());
    assert!(out.len() < 40_000, "{}", out.len());
    bench.gate.notify_waiters();
}
