use fronde_mobile::Navigation;
use url::Url;

const DIRECT: &str = "https://desk.example/";
const CENTRAL: &str = "https://home.example:8443/central/";
const FIRST: &str = "0b1e6a3c-9f1d-4c55-8d2a-1f2e3d4c5b6a";
const SECOND: &str = "7f6c3b1a-52a4-4d0e-9a51-0c2b8f3d6e11";

fn url(address: &str) -> Url {
    Url::parse(address).unwrap()
}

fn allow(policy: &mut Navigation, address: &str) {
    let destination = url(address);
    assert!(policy.navigate(&destination), "{address}");
    assert!(policy.accepts_load(&destination), "{address}");
}

fn reject(policy: &mut Navigation, address: &str) {
    let destination = url(address);
    assert!(!policy.navigate(&destination), "{address}");
    assert!(!policy.accepts_load(&destination), "{address}");
}

#[test]
fn a_load_never_selects_a_host() {
    let mut policy = Navigation::default();
    assert!(!policy.accepts_load(&url(DIRECT)));
    for bad in [
        "http://desk.example/",
        "https://localhost/",
        "https://ipc.localhost/",
        "https://127.0.0.1/",
        "https://[::1]/",
        "https://desk.example./",
        "https://desk..example/",
        "https://node/",
        "https://desk.example:0/",
        "https://name:password@desk.example/",
        "https://desk.example/#",
        "https://desk.example/?",
        "https://desk.example/central/enter?token=fixture",
        "https://desk.example/sign-in",
        "data:text/html,test",
        "file:///test",
    ] {
        reject(&mut policy, bad);
    }
    allow(&mut policy, DIRECT);
    allow(&mut Navigation::default(), "https://192.168.10.3:8443/");
}

#[test]
fn sign_in_and_threads_stay_on_the_chosen_node() {
    let mut policy = Navigation::default();
    allow(&mut policy, DIRECT);
    for route in ["/sign-in?error=1", "/auth/sign-in", "/t/34", "/settings"] {
        allow(&mut policy, &format!("https://DESK.example:443{route}"));
    }
    for bad in [
        "http://desk.example/",
        "https://desk.example:8443/",
        "https://desk.example.other.example/",
        "https://other.example@desk.example/",
        "https://desk.example@other.example/",
        "blob:https://desk.example/test",
        "javascript:alert(1)",
        "mailto:me@example.org",
        "tauri://localhost/",
        "https://tauri.localhost/",
        CENTRAL,
    ] {
        reject(&mut policy, bad);
    }
    allow(&mut policy, "https://desk.example/central/");
    reject(
        &mut policy,
        &format!("https://{FIRST}.desk.example/central/enter?token=fixture"),
    );
    allow(&mut policy, DIRECT);
}

#[test]
fn a_central_may_also_serve_the_chat_on_its_own_origin() {
    let mut policy = Navigation::default();
    allow(&mut policy, CENTRAL);
    for route in ["/central/sign-in", "/central/open", "/", "/t/5"] {
        allow(&mut policy, &format!("https://home.example:8443{route}"));
    }
}

#[test]
fn only_an_explicit_central_can_enter_one_machine_at_a_time() {
    let mut policy = Navigation::default();
    allow(&mut policy, CENTRAL);
    let enter = "/central/enter?token=fixture";
    let first = format!("https://{FIRST}.home.example:8443");
    let second = format!("https://{SECOND}.home.example:8443");
    for bad in [
        format!("{first}/"),
        format!("{first}/central/enter"),
        format!("{first}/central/enter?other=1"),
        format!("{first}/central/enter?token="),
        format!("{first}{enter}&extra=1"),
        format!("{first}{enter}#unexpected"),
        format!("https://{FIRST}.home.example{enter}"),
        format!("http://{FIRST}.home.example:8443{enter}"),
        format!("https://{FIRST}.evilhome.example:8443{enter}"),
        format!("https://{FIRST}.home.example.other.example:8443{enter}"),
        format!("https://{FIRST}.a.home.example:8443{enter}"),
        format!("https://other.home.example:8443{enter}"),
        format!(
            "https://{}.home.example:8443{enter}",
            FIRST.replace('-', "")
        ),
    ] {
        reject(&mut policy, &bad);
    }
    // A callback that merely reports a load cannot open a new machine.
    assert!(!policy.accepts_load(&url(&format!("{first}{enter}"))));
    allow(&mut policy, &format!("{first}{enter}"));
    allow(&mut policy, &format!("{first}/t/3"));
    reject(&mut policy, &format!("{second}{enter}"));
    allow(&mut policy, CENTRAL);
    reject(&mut policy, &format!("{first}/t/3"));
    allow(&mut policy, &format!("{second}{enter}"));
    allow(&mut policy, &format!("{second}/"));
}

#[test]
fn the_bundled_page_can_start_but_cannot_be_used_to_reset_the_choice() {
    let mut policy = Navigation::default();
    let local = if cfg!(target_os = "android") {
        "https://tauri.localhost/"
    } else {
        "tauri://localhost/"
    };
    allow(&mut policy, local);
    reject(&mut policy, &format!("{local}?next={DIRECT}"));
    allow(&mut policy, DIRECT);
    reject(&mut policy, local);
    allow(&mut policy, &format!("{local}blocked.html"));
    reject(&mut policy, CENTRAL);
}
