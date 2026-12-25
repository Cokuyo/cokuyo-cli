//! The commands against a real server, which is not in this repository. They run
//! only when they are asked for:
//!
//! ```sh
//! COKUYO_SERVER=/path/to/cokuyo-server cargo test --test real_server -- --ignored
//! ```

mod common;

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::Person;

const PASSWORD: &str = "grey pump by the river\n";
const NEW: &str = "seven valves and a crane\n";
const SPEED: &str = "/north/pump1/speed";
const PATIENCE: Duration = Duration::from_secs(30);

/// A server with its own files and ports. It is killed when this is dropped.
struct Plant {
    folder: PathBuf,
    port: u16,
    management: u16,
    /// The fingerprint of its key, as `init` shows it.
    key: String,
    running: Option<Child>,
}

impl Plant {
    fn new(name: &str) -> Self {
        let name = format!("cokuyo-cli-plant-{}-{name}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).expect("a folder");
        // Both are taken at once, so that they are not the same.
        let ports = [(); 2].map(|()| TcpListener::bind("127.0.0.1:0").expect("a free port"));
        let [port, management] =
            ports.map(|listener| listener.local_addr().expect("an address").port());
        let mut plant = Self {
            folder,
            port,
            management,
            key: String::new(),
            running: None,
        };
        let mut init = plant.command();
        init.args(["init", "server", "--plant-name", "Planta Norte"])
            .args([
                "--admin-email",
                "ana@example.com",
                "--admin-password-file",
                "-",
            ])
            .args(["--names", "plant.example", "--port", &port.to_string()])
            .arg("--data-folder")
            .arg(plant.folder.join("data"));
        let mut init = init
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("started");
        let mut stdin = init.stdin.take().expect("piped");
        stdin.write_all(PASSWORD.as_bytes()).expect("written");
        drop(stdin);
        let said = init.wait_with_output().expect("ended").stdout;
        let said = String::from_utf8(said).expect("text");
        let after = said.split("It must be this one:").nth(1).expect("the key");
        after
            .trim()
            .lines()
            .next()
            .expect("the key")
            .clone_into(&mut plant.key);
        plant.start();
        plant
    }

    fn command(&self) -> Command {
        let server = std::env::var_os("COKUYO_SERVER").expect("COKUYO_SERVER has the program");
        let mut command = Command::new(server);
        command
            .arg("--settings")
            .arg(self.folder.join("settings.yaml"))
            .env_remove("COKUYO_SERVER")
            .env(
                "COKUYO_TELEMETRY_MANAGEMENT_ADDRESS",
                format!("127.0.0.1:{}", self.management),
            );
        command
    }

    fn start(&mut self) {
        let mut run = self.command();
        run.arg("run").stdout(Stdio::null()).stderr(Stdio::null());
        self.running = Some(run.spawn().expect("started"));
        let since = Instant::now();
        while TcpStream::connect(("127.0.0.1", self.port)).is_err() {
            assert!(since.elapsed() < PATIENCE, "it was never open");
            sleep(Duration::from_millis(20));
        }
    }

    fn kill(&mut self) {
        if let Some(mut running) = self.running.take() {
            let _ = running.kill();
            let _ = running.wait();
        }
    }

    fn address(&self) -> String {
        format!("https://localhost:{}", self.port)
    }
}

impl Drop for Plant {
    fn drop(&mut self) {
        self.kill();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[test]
#[ignore = "it needs a server, in COKUYO_SERVER"]
fn a_plant_is_worked_with_from_a_terminal() {
    let mut plant = Plant::new("terminal");
    let ana = Person::new("ana");
    let address = plant.address();
    let login = [
        "login",
        &address,
        "--email",
        "ana@example.com",
        "--name",
        "plant",
    ];
    let login = [&login[..], &["--password-stdin", "--no-keychain"]].concat();
    let login_of_ana = login.clone();
    ana.run_with(&login, PASSWORD).fails(&plant.key);
    let other = plant.key.replacen(&plant.key[..2], "00", 1);
    let with_key = |key| [&login[..], &["--key", key]].concat();
    ana.run_with(&with_key(&other), PASSWORD)
        .fails("has another key");
    ana.run_with(&with_key(&plant.key), PASSWORD)
        .says("Logged in to Planta Norte");
    // From now on it knows the key.
    ana.run_with(&login, PASSWORD)
        .says("Logged in to Planta Norte");

    let yaml = "\
north:
  pump[1:2]:
    speed: {type: float, unit: rpm, max: 3000}
  mode: {type: text, options: [auto, manual]}
  boxes: {type: int}
";
    let apply = ["namespace", "apply", "-"];
    ana.run_with(&apply, yaml)
        .gives("Created or changed 3 folders and 4 variables.");
    ana.run_with(&apply, yaml)
        .gives("Nothing changed: the tree is already so.");
    ana.run(&["namespace", "show", "/north"]).gives(
        "NAME    TYPE                UNIT  DESCRIPTION\n\
         boxes   int\nmode    text: auto, manual\npump1/\npump2/",
    );
    ana.run(&["namespace", "show", SPEED])
        .says("float up to 3000");
    ana.run(&["namespace", "rename", "/north/pump2", "pump9"])
        .gives("Renamed.");
    ana.run(&["namespace", "move", "/north/pump9", "/"])
        .gives("Moved.");
    ana.run(&["namespace", "remove", "/pump9", "-y"])
        .gives("Removed.");
    ana.run(&["namespace", "show", "/pump9"])
        .fails("/pump9: there is no such folder");
    let exported = ana.run(&["namespace", "export"]);
    ana.run_with(&apply, &exported.out)
        .gives("Nothing changed: the tree is already so.");

    ana.run(&[
        "values",
        "write",
        SPEED,
        "1200",
        "/north/mode",
        "auto",
        "/north/boxes",
        "-5",
    ])
    .gives("3 values written.");
    let read = ana.run(&["values", "read", SPEED, "/north/boxes", "-o", "json"]);
    let read: serde_json::Value = serde_json::from_str(&read.out).expect("JSON");
    let data = |position: usize| &read["variables"][position]["current"]["value"]["data"];
    assert_eq!(data(0)["floatValue"], 1200.0);
    assert_eq!(data(1)["intValue"], "-5");

    // The history follows a little later.
    let since = Instant::now();
    let today = ["history", SPEED, "--from", "2020-01-01"];
    while !ana.run(&today).out.contains("  1200  ") {
        assert!(since.elapsed() < PATIENCE, "it is not in the history");
        sleep(Duration::from_millis(100));
    }
    ana.run(&[&today[..], &["--every", "1y"]].concat())
        .says("AVERAGE");
    ana.run(&[&today[..], &["--format", "csv"]].concat())
        .says(",1200");
    let file = ana.folder.join("speed.parquet");
    let name = file.to_str().expect("text");
    ana.run(&[&today[..], &["--file", name]].concat())
        .says("Written to");
    let saved = std::fs::read(&file).expect("read");
    assert!(saved.starts_with(b"PAR1") && saved.ends_with(b"PAR1"));
    ana.run(&["history", "status"]).says("Every value since");

    let writes = ["audit", SPEED, "--kind", "write"];
    while !ana.run(&writes).out.contains(" -> 1200") {
        assert!(since.elapsed() < PATIENCE, "it is not in the audit trail");
        sleep(Duration::from_millis(100));
    }
    ana.run(&["events", "--kind", "tenant_started"])
        .says("tenant_started");
    ana.run(&["audit", "--format", "csv"]).says(",1200.0,");
    ana.run(&["audit", "verify"]).says("Nobody changed it.");

    ana.run(&["values", "write", SPEED, "9000"])
        .fails("outside the limits");
    ana.run(&["values", "write", "/north/mode", "fast"])
        .fails("/north/mode");

    let set = ["tenant", "settings", "set", "writes.per_second", "1000"];
    ana.run(&set).says("writes.per_second  1000");
    ana.run(&[
        "roles",
        "create",
        "pumps",
        "--allow",
        "view,write:/north/pump1",
    ])
    .says("is created");
    ana.run(&["roles", "list"]).says("view,write:/north/pump1");
    let create = ["users", "create", "luis@example.com", "--name", "Luis"];
    let create = [&create[..], &["--role", "pumps", "--password-stdin"]].concat();
    ana.run_with(&create, PASSWORD)
        .says("luis@example.com can log in");

    let luis = Person::new("luis");
    let login = [
        "login",
        &address,
        "--email",
        "luis@example.com",
        "--key",
        &plant.key,
    ];
    let login = [&login[..], &["--password-stdin", "--no-keychain"]].concat();
    luis.run_with(&login, &format!("{PASSWORD}{NEW}"))
        .says("as Luis");
    luis.run(&["whoami"]).says("view,write:/north/pump1");
    luis.run(&["values", "write", SPEED, "1300"])
        .gives("Written.");
    luis.run(&["values", "write", "/north/boxes", "1"])
        .fails("/north/boxes: there is no permission for it");
    ana.run(&["users", "deactivate", "luis@example.com"])
        .says("no longer");
    luis.run(&["whoami"]).fails("has ended; use `cokuyo login");

    ana.run(&[
        "service-accounts",
        "create",
        "Recipes",
        "--role",
        "operator",
    ])
    .says("Recipes is created");
    let token = ana.run(&["tokens", "create", "Recipes", "--expires-in", "1d"]);
    let mut program = Person::new("program");
    program.variables = vec![
        ("COKUYO_ADDRESS", address.clone()),
        ("COKUYO_TOKEN", token.out.trim().to_owned()),
        ("COKUYO_KEY", plant.key.clone()),
    ];
    program.run(&["whoami"]).says("Recipes");

    // What is watched goes on when the server comes back.
    let mut watch = program
        .command(&["values", "watch", "--every", SPEED])
        .spawn()
        .expect("started");
    let lines = BufReader::new(watch.stdout.take().expect("piped")).lines();
    let mut lines = lines.map(|line| line.expect("read"));
    let mut next = || lines.next().expect("it goes on");
    assert!(next().ends_with("speed  1300"));
    for speed in ["1301", "1302"] {
        ana.run(&["values", "write", SPEED, speed])
            .gives("Written.");
        assert!(next().ends_with(speed));
    }
    plant.kill();
    ana.run(&["values", "write", SPEED, "1"])
        .fails("there is no connection");
    plant.start();
    let since = Instant::now();
    while ana.run(&["values", "write", SPEED, "1303"]).code != Some(0) {
        assert!(since.elapsed() < PATIENCE, "it never came back");
        sleep(Duration::from_millis(100));
    }
    assert!(next().ends_with("1303"));
    watch.kill().expect("killed");
    watch.wait().expect("ended");

    let tokens = ana.run(&["tokens", "list", "Recipes", "-o", "json"]);
    let tokens: serde_json::Value = serde_json::from_str(&tokens.out).expect("JSON");
    let id = tokens["tokens"][0]["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    ana.run(&["tokens", "revoke", &id, "--yes"])
        .says("is revoked");
    program.run(&["whoami"]).fails("");

    // As if the server had another key since the first login.
    let contexts = ana.folder.join("contexts.json");
    let known = std::fs::read_to_string(&contexts).expect("read");
    std::fs::write(&contexts, known.replace(&plant.key, &other)).expect("written");
    ana.run(&["whoami"])
        .fails("has changed, and somebody may be");
    ana.run_with(&login_of_ana, PASSWORD)
        .fails("has changed, and somebody may be");
    std::fs::write(&contexts, known).expect("written");
    ana.run(&["logout"]).says("Logged out.");
    ana.run(&["context", "remove", "plant"]).says("is removed");
}

const HALL: &str = "\
profiles:
  Percent:
    - {plugin: linear-scale, settings: {raw_low: 0, raw_high: 100, low: 0, high: 1}}
integrations:
  Water:
    plugin: totalizer
    settings: {per: minute}
    points:
      - {variable: /hall/flow, columns: {is: rate}}
      - {variable: /hall/total, columns: {is: total}}
  Oven:
    plugin: external
    points:
      - {variable: /hall/oven/*, access: read-write}
      - {variable: /hall/flow, access: read}
";

#[test]
#[ignore = "it needs a server, in COKUYO_SERVER"]
fn integrations_are_defined_in_a_file() {
    let plant = Plant::new("integrations");
    let ana = Person::new("ana-integrations");
    let address = plant.address();
    let login = ["login", &address, "--email", "ana@example.com"];
    let more = ["--key", &plant.key, "--password-stdin", "--no-keychain"];
    ana.run_with(&[&login[..], &more[..]].concat(), PASSWORD)
        .says("Logged in");
    let tree = "hall:\n  flow: {type: float}\n  oven:\n    heat: {type: float}\n";
    ana.run_with(&["namespace", "apply", "-"], tree)
        .says("Created");

    ana.run(&["integrations", "plugins"]).says("totalizer");
    ana.run(&["integrations", "plugins", "totalizer"])
        .says("second, minute, hour, day");
    let apply = ["integrations", "apply", "-"];
    let applied = ana.run_with(&apply, HALL);
    applied.says("The profile Percent is created.");
    applied.says("Water is created.");
    let token = applied.out.split("not shown again: ").nth(1);
    let token = token
        .unwrap_or_else(|| panic!("{applied:?}"))
        .lines()
        .next()
        .expect("a token");
    assert!(token.starts_with("cky_"), "{applied:?}");
    ana.run_with(&apply, HALL)
        .gives("The profile Percent is already so.\nOven is already so.\nWater is already so.");
    let exported = ana.run(&["integrations", "export"]);
    exported.says("access: read-write");
    ana.run_with(&apply, &exported.out)
        .gives("The profile Percent is already so.\nOven is already so.\nWater is already so.");
    let wrong = HALL
        .replace("Percent", "Other")
        .replace("is: total", "is: rate");
    let wrong = ana.run_with(&apply, &wrong);
    assert_eq!(wrong.code, Some(1), "{wrong:?}");
    let why = "/hall/total: columns.is: another point is a rate";
    assert!(wrong.err.contains(why), "{wrong:?}");
    ana.run(&["profiles", "remove", "Other", "--yes"])
        .gives("The profile Other is removed.");
    let changed = HALL.replace("per: minute", "per: hour");
    ana.run_with(&apply, &changed).says("Water is changed.");

    ana.run(&["integrations", "list"]).says("totalizer");
    let water = ana.run(&["integrations", "show", "Water"]);
    water.says("per hour");
    water.says("/hall/total  output");
    ana.run(&["integrations", "show", "Oven"])
        .says("/hall/oven/*  read and write");
    ana.run(&["integrations", "reset-memory", "Water", "-y"])
        .gives("Water starts again.");
    ana.run(&["integrations", "reset-memory", "Oven", "-y"])
        .fails("");

    ana.run(&["integrations", "create-token", "Oven"])
        .fails("add --yes");
    let another = ana.run(&["integrations", "create-token", "Oven", "--yes"]);
    assert!(another.out.starts_with("cky_"), "{another:?}");
    assert_ne!(another.out.trim(), token);
    ana.run(&["integrations", "revoke-token", "Oven", "--yes"])
        .gives("The token of Oven is revoked.");
    ana.run(&["integrations", "show", "Oven"])
        .says("Token   none");
    ana.run(&["integrations", "disable", "Oven"])
        .gives("It is disabled.");
    ana.run(&["integrations", "list"]).says("disabled");
    ana.run_with(&apply, &changed).says("Oven is already so.");
    ana.run(&["integrations", "enable", "Oven"])
        .gives("It is enabled.");
    ana.run(&["integrations", "rename", "Oven", "Furnace"])
        .gives("Renamed.");
    ana.run(&["integrations", "remove", "Furnace", "--yes"])
        .gives("The integration Furnace is removed.");
    ana.run(&["integrations", "show", "Furnace"])
        .fails("there is no integration Furnace");
}
