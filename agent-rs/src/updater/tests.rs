//! Port of `agent/tests/test_updater.py`, plus the binary installer.

use super::install::test_api::*;
use super::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

thread_local! {
    static LOGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn capture(level: &str, msg: &str) {
    LOGS.with(|l| l.borrow_mut().push(format!("[{level}] {msg}")));
}

fn logs() -> String {
    LOGS.with(|l| l.borrow().join("\n"))
}

// --- fakes -----------------------------------------------------------------

#[derive(Default)]
struct FakeDb {
    tables: RefCell<HashMap<String, Vec<Map<String, Value>>>>,
    missing: RefCell<HashSet<String>>,
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        o => o.to_string(),
    }
}

impl FakeDb {
    fn rows(&self, table: &str) -> Vec<Map<String, Value>> {
        self.tables.borrow().get(table).cloned().unwrap_or_default()
    }

    fn set(&self, table: &str, rows: Vec<Value>) {
        self.tables.borrow_mut().insert(
            table.into(),
            rows.into_iter()
                .map(|r| r.as_object().unwrap().clone())
                .collect(),
        );
    }

    fn matches(row: &Map<String, Value>, query: &[Filter]) -> bool {
        query.iter().all(|(k, v)| {
            if ["select", "order", "limit"].contains(k) {
                return true;
            }
            let want = v.strip_prefix("eq.").expect("only eq filters");
            row.get(*k).map(text).as_deref() == Some(want)
        })
    }
}

impl Db for FakeDb {
    fn select(&self, table: &str, query: &[Filter]) -> Result<Value, String> {
        if self.missing.borrow().contains(table) {
            return Err(format!("relation \"{table}\" does not exist"));
        }
        let limit = query
            .iter()
            .find(|(k, _)| *k == "limit")
            .map(|(_, v)| v.parse::<usize>().unwrap())
            .unwrap_or(usize::MAX);
        let rows: Vec<Value> = self
            .rows(table)
            .into_iter()
            .filter(|r| Self::matches(r, query))
            .take(limit)
            .map(Value::Object)
            .collect();
        Ok(Value::Array(rows))
    }

    fn update(&self, table: &str, patch: &Value, filters: &[Filter]) -> Result<Value, String> {
        if self.missing.borrow().contains(table) {
            return Err(format!("relation \"{table}\" does not exist"));
        }
        let mut tables = self.tables.borrow_mut();
        let rows = tables.entry(table.into()).or_default();
        let mut out = Vec::new();
        for r in rows.iter_mut().filter(|r| Self::matches(r, filters)) {
            for (k, v) in patch.as_object().unwrap() {
                r.insert(k.clone(), v.clone());
            }
            out.push(Value::Object(r.clone()));
        }
        Ok(Value::Array(out))
    }
}

#[derive(Default, Clone)]
struct FakeNet {
    sent: Rc<RefCell<Vec<(String, Value)>>>,
    fail_posts: bool,
    files: HashMap<String, Vec<u8>>,
    json: HashMap<String, Value>,
}

impl Net for FakeNet {
    fn post_json(&self, url: &str, body: &Value) -> Result<u16, String> {
        if self.fail_posts {
            return Err(format!("connect to {url} failed"));
        }
        self.sent.borrow_mut().push((url.into(), body.clone()));
        Ok(200)
    }
    fn get_bytes(&self, url: &str) -> Result<Vec<u8>, String> {
        self.files.get(url).cloned().ok_or("HTTP 404".into())
    }
    fn get_json(&self, url: &str) -> Result<Value, String> {
        self.json.get(url).cloned().ok_or("HTTP 404".into())
    }
}

/// What pip did in the Python tests: a return code, stderr, the version a
/// new process would see.
struct FakeInstaller {
    calls: RefCell<Vec<String>>,
    ok: bool,
    detail: String,
    installed: Option<String>,
}

impl FakeInstaller {
    fn new() -> FakeInstaller {
        FakeInstaller {
            calls: RefCell::new(vec![]),
            ok: true,
            detail: String::new(),
            installed: Some(next()),
        }
    }
}

impl Installer for FakeInstaller {
    fn method(&self) -> Method {
        Method::Pip
    }
    fn describe(&self) -> String {
        "fake".into()
    }
    fn install(&self, version: &str) -> Attempt {
        self.calls.borrow_mut().push(version.into());
        Attempt {
            ok: self.ok,
            detail: self.detail.clone(),
            installed: self.installed.clone(),
        }
    }
}

fn next() -> String {
    let p: Vec<u64> = parse_version(VERSION).unwrap();
    format!("{}.{}.{}", p[0], p[1], p[2] + 1)
}

fn request(extra: Value) -> Value {
    let mut row = json!({"id": 1, "machine_id": "m1", "target_version": next(), "status": "pending",
        "requested_via": "telegram", "requested_by": "u1", "telegram_chat_id": 42, "telegram_message_id": 7});
    for (k, v) in extra.as_object().unwrap() {
        row[k] = v.clone();
    }
    row
}

fn db() -> FakeDb {
    let d = FakeDb::default();
    d.set(
        "user_preferences",
        vec![json!({"user_id": "u1", "telegram": {"bot_token": "123:SECRET-BOT-TOKEN", "chat_id": 42}})],
    );
    d
}

fn first(db: &FakeDb) -> Map<String, Value> {
    db.rows("agent_updates")[0].clone()
}

// --- versions ----------------------------------------------------------------

#[test]
fn newer() {
    assert!(is_newer("99.0.0", VERSION));
    assert!(!is_newer(VERSION, VERSION));
    assert!(!is_newer("0.0.1", VERSION));
    assert!(is_newer("0.10.0", "0.9.9"), "numeric, not text, comparison");
    assert!(!is_newer("x.y.z", VERSION));
}

#[test]
fn pip_command_takes_only_a_version() {
    for bad in [
        "0.4",
        "0.4.1; rm -rf /",
        "0.4.1 --index-url http://evil",
        "../x",
        "",
        "1.2.3.4",
        "12345.0.0",
        "1.2.3\n",
    ] {
        assert!(
            pip_command(Path::new("python"), bad, false).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn pip_command_is_exactly_this_package() {
    let cmd = pip_command(Path::new("python"), "1.2.3", false).unwrap();
    assert_eq!(
        cmd[1..],
        [
            "-m",
            "pip",
            "install",
            "--upgrade",
            "--disable-pip-version-check",
            "--no-input",
            "cc-telemetry==1.2.3"
        ]
    );
    let cmd = pip_command(Path::new("python"), "1.2.3", true).unwrap();
    assert_eq!(
        cmd.last().unwrap(),
        "--user",
        "a --user install is upgraded the same way"
    );
}

// --- requests ----------------------------------------------------------------

#[test]
fn installs_reports_and_replies() {
    let db = db();
    let net = FakeNet::default();
    let inst = FakeInstaller::new();
    db.set("agent_updates", vec![request(json!({}))]);
    assert!(handle_request(&db, &net, &inst, &first(&db), "desktop-main").unwrap());
    let row = first(&db);
    assert_eq!(row["status"], "done");
    assert!(truthy(row.get("finished_at")) && truthy(row.get("started_at")));
    assert!(row["message"].as_str().unwrap().contains(&next()));
    assert_eq!(*inst.calls.borrow(), vec![next()]);
    let sent = net.sent.borrow();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].1["text"].as_str().unwrap().contains("desktop-main"));
    assert!(sent[0].1["text"]
        .as_str()
        .unwrap()
        .starts_with("<b>desktop-main</b>: updated from"));
    assert_eq!(sent[0].1["chat_id"], 42);
    assert_eq!(sent[0].1["parse_mode"], "HTML");
    assert_eq!(sent[0].1["reply_parameters"]["message_id"], 7);
    assert_eq!(
        sent[0].1["reply_parameters"]["allow_sending_without_reply"],
        true
    );
    assert!(sent[0].0.ends_with("/sendMessage"));
}

#[test]
fn pip_failure_is_reported() {
    let db = db();
    let net = FakeNet::default();
    let mut inst = FakeInstaller::new();
    inst.ok = false;
    inst.detail =
        "Collecting cc-telemetry\nERROR: Could not find a version that satisfies the requirement"
            .into();
    db.set("agent_updates", vec![request(json!({}))]);
    assert!(!handle_request(&db, &net, &inst, &first(&db), "laptop").unwrap());
    let row = first(&db);
    assert_eq!(row["status"], "failed");
    assert!(row["message"]
        .as_str()
        .unwrap()
        .contains("Could not find a version"));
    let sent = net.sent.borrow();
    let t = sent[0].1["text"].as_str().unwrap();
    assert!(t.starts_with("<b>laptop</b>: update to ") && t.contains(" failed"));
    assert!(t.ends_with("Run `pip install --upgrade cc-telemetry` on that PC."));
}

#[test]
fn wrong_version_after_pip_is_a_failure() {
    let db = db();
    let net = FakeNet::default();
    let mut inst = FakeInstaller::new();
    inst.installed = Some(VERSION.into());
    db.set("agent_updates", vec![request(json!({}))]);
    assert!(!handle_request(&db, &net, &inst, &first(&db), "pc").unwrap());
    let row = first(&db);
    assert_eq!(row["status"], "failed");
    assert_eq!(
        row["message"],
        format!(
            "update to {} failed: pip finished, but version {VERSION} is installed.",
            next()
        )
    );
}

#[test]
fn not_newer_installs_nothing() {
    let db = db();
    let net = FakeNet::default();
    let inst = FakeInstaller::new();
    db.set(
        "agent_updates",
        vec![request(json!({"target_version": VERSION}))],
    );
    assert!(!handle_request(&db, &net, &inst, &first(&db), "pc").unwrap());
    assert!(inst.calls.borrow().is_empty());
    assert_eq!(first(&db)["status"], "done");
    assert_eq!(
        first(&db)["message"],
        format!("already on {VERSION}, nothing to do.")
    );
}

#[test]
fn garbage_version_installs_nothing() {
    let db = db();
    let net = FakeNet::default();
    let inst = FakeInstaller::new();
    db.set(
        "agent_updates",
        vec![request(json!({"target_version": "9.9.9 && calc.exe"}))],
    );
    assert!(!handle_request(&db, &net, &inst, &first(&db), "pc").unwrap());
    assert!(inst.calls.borrow().is_empty());
    assert_eq!(first(&db)["status"], "failed");
    assert_eq!(
        first(&db)["message"],
        "Ignored: '9.9.9 && calc.exe' is not a version number."
    );
    assert!(net.sent.borrow().is_empty());
}

#[test]
fn already_claimed_elsewhere_is_left_alone() {
    let db = db();
    let net = FakeNet::default();
    let inst = FakeInstaller::new();
    db.set("agent_updates", vec![request(json!({"status": "running"}))]);
    let stale = request(json!({})).as_object().unwrap().clone();
    assert!(!handle_request(&db, &net, &inst, &stale, "pc").unwrap());
    assert!(inst.calls.borrow().is_empty());
}

#[test]
fn dashboard_requests_dont_reply_on_telegram() {
    let db = db();
    let net = FakeNet::default();
    let inst = FakeInstaller::new();
    db.set(
        "agent_updates",
        vec![request(json!({"requested_via": "dashboard", "telegram_chat_id": null, "telegram_message_id": null}))],
    );
    assert!(handle_request(&db, &net, &inst, &first(&db), "pc").unwrap());
    assert!(net.sent.borrow().is_empty());
}

#[test]
fn reply_only_to_the_configured_chat() {
    let db = db();
    let net = FakeNet::default();
    let inst = FakeInstaller::new();
    db.set(
        "agent_updates",
        vec![request(json!({"telegram_chat_id": 999}))],
    );
    handle_request(&db, &net, &inst, &first(&db), "pc").unwrap();
    assert!(net.sent.borrow().is_empty());
}

#[test]
fn chat_ids_compare_as_numbers() {
    let db = db();
    db.set(
        "user_preferences",
        vec![json!({"user_id": "u1", "telegram": {"bot_token": "t", "chat_id": "42"}})],
    );
    let net = FakeNet::default();
    let inst = FakeInstaller::new();
    db.set("agent_updates", vec![request(json!({}))]);
    handle_request(&db, &net, &inst, &first(&db), "a<b&c").unwrap();
    let sent = net.sent.borrow();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].1["text"]
        .as_str()
        .unwrap()
        .contains("<b>a&lt;b&amp;c</b>"));
}

#[test]
fn bot_token_never_logged() {
    let db = db();
    let net = FakeNet {
        fail_posts: true,
        ..Default::default()
    };
    let inst = FakeInstaller::new();
    db.set("agent_updates", vec![request(json!({}))]);
    handle_request(&db, &net, &inst, &first(&db), "pc").unwrap();
    let l = logs();
    assert!(l.contains("Could not reply on Telegram"));
    assert!(!l.contains("SECRET-BOT-TOKEN"));
}

#[test]
fn release_failure_hint_points_at_cc_telemetry_update() {
    assert_eq!(
        Method::Release.manual_hint(),
        "Run `cc-telemetry update` on that PC."
    );
    assert_eq!(Method::Release.tool(), "the download");
}

// --- polling -----------------------------------------------------------------

#[test]
fn only_this_machines_pending_requests() {
    let db = db();
    db.set(
        "agent_updates",
        vec![
            request(json!({"id": 1, "machine_id": "other"})),
            request(json!({"id": 2, "status": "done"})),
            request(json!({"id": 3})),
        ],
    );
    assert_eq!(pending_request(&db, "m1").unwrap()["id"], 3);
}

#[test]
fn old_database_without_the_table() {
    let db = db();
    db.missing.borrow_mut().insert("agent_updates".into());
    assert!(pending_request(&db, "m1").is_none());
}

#[test]
fn turned_off() {
    let c = Config::parse(r#"{"machine_id": "m1", "features": {"remote_update": false}}"#).unwrap();
    let r = check_and_update_with(
        &c,
        || panic!("must not connect"),
        &FakeNet::default(),
        || panic!("must not build an installer"),
    );
    assert!(!r);
}

#[test]
fn no_request_builds_no_installer() {
    let c = Config::parse(r#"{"machine_id": "m1"}"#).unwrap();
    let r = check_and_update_with(
        &c,
        || Ok(Box::new(db()) as Box<dyn Db>),
        &FakeNet::default(),
        || panic!("no request, so no installer (it may start Python)"),
    );
    assert!(!r);
}

#[test]
fn check_and_update_applies_the_request() {
    let c = Config::parse(r#"{"machine_id": "m1", "machine_name": "desk"}"#).unwrap();
    let shared = Rc::new(db());
    shared.set("agent_updates", vec![request(json!({}))]);
    struct Shared(Rc<FakeDb>);
    impl Db for Shared {
        fn select(&self, t: &str, q: &[Filter]) -> Result<Value, String> {
            self.0.select(t, q)
        }
        fn update(&self, t: &str, p: &Value, f: &[Filter]) -> Result<Value, String> {
            self.0.update(t, p, f)
        }
    }
    let s2 = shared.clone();
    let net = FakeNet::default();
    let r = check_and_update_with(
        &c,
        move || Ok(Box::new(Shared(s2)) as Box<dyn Db>),
        &net,
        || Box::new(FakeInstaller::new()),
    );
    assert!(r);
    assert_eq!(first(&shared)["status"], "done");
    assert!(net.sent.borrow()[0].1["text"]
        .as_str()
        .unwrap()
        .contains("desk"));
}

#[test]
fn report_version_tolerates_old_schema() {
    let db = db();
    db.missing.borrow_mut().insert("machines".into());
    report_version_to(&db, "m1"); // no panic
    db.missing.borrow_mut().clear();
    db.set("machines", vec![json!({"id": "m1"})]);
    report_version_to(&db, "m1");
    assert_eq!(db.rows("machines")[0]["agent_version"], VERSION);
}

#[test]
fn latest_release() {
    let mut net = FakeNet::default();
    net.json.insert(latest_url(), json!({"tag_name": "v1.2.3"}));
    assert_eq!(latest_version(&net).unwrap(), "1.2.3");
    net.json
        .insert(latest_url(), json!({"tag_name": "nightly"}));
    assert!(latest_version(&net).is_err());
}

// --- the binary installer ----------------------------------------------------

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let p = std::env::temp_dir().join(format!(
            "cc-telemetry-test-{tag}-{}",
            crate::util::hex(&crate::util::random_bytes::<6>())
        ));
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const EXE: &str = std::env::consts::EXE_SUFFIX;
const T: &str = "x86_64-test-target";

fn release(version: &str, files: &[(&str, &[u8])], tamper: Option<&str>) -> FakeNet {
    let mut net = FakeNet::default();
    let mut sums = String::new();
    for (name, bytes) in files {
        sums.push_str(&format!("{}  {name}\n", crate::util::sha256_hex(bytes)));
        let mut b = bytes.to_vec();
        if tamper == Some(*name) {
            b.push(b'!');
        }
        net.files.insert(release_url(version, name), b);
    }
    let sig = super::signing::test_key::sign_hex(sums.as_bytes());
    net.files
        .insert(release_url(version, "SHA256SUMS.sig"), sig.into_bytes());
    net.files
        .insert(release_url(version, "SHA256SUMS"), sums.into_bytes());
    net
}

fn installer(dir: &Path, net: FakeNet, reports: Option<&'static str>) -> ReleaseInstaller {
    ReleaseInstaller {
        dir: dir.to_path_buf(),
        targets: vec!["other-target".into(), T.into()],
        net: Box::new(net),
        version_of: Box::new(move |p: &Path| {
            // The fake binaries hold their version as text.
            match reports {
                Some(v) => Some(v.to_string()),
                None => std::fs::read_to_string(p).ok(),
            }
        }),
        keys: vec![super::signing::test_key::public()],
    }
}

fn main_asset() -> String {
    format!("cc-telemetry-{T}{EXE}")
}
fn w_asset() -> String {
    format!("cc-telemetryw-{T}.exe")
}
fn main_local(dir: &Path) -> PathBuf {
    dir.join(format!("cc-telemetry{EXE}"))
}

#[test]
fn sha256sums_formats() {
    let h = "a".repeat(64);
    let text = format!(
        "{h}  cc-telemetry-x\n{}  *./cc-telemetry-y.exe\nnot a line\n",
        "B".repeat(64)
    );
    let s = parse_sha256sums(&text);
    assert_eq!(s[0], ("cc-telemetry-x".to_string(), h));
    assert_eq!(s[1], ("cc-telemetry-y.exe".to_string(), "b".repeat(64)));
    assert_eq!(s.len(), 2);
}

#[test]
fn target_triples_name_this_system() {
    let t = target_triples();
    assert!(!t.is_empty());
    assert!(t[0].starts_with(std::env::consts::ARCH));
    if cfg!(all(windows, target_env = "msvc")) {
        assert_eq!(t[0], format!("{}-pc-windows-msvc", std::env::consts::ARCH));
    }
}

#[test]
fn release_install_swaps_the_binaries() {
    let d = TempDir::new("swap");
    std::fs::write(main_local(&d.0), "0.0.1").unwrap();
    if cfg!(windows) {
        std::fs::write(d.0.join("cc-telemetryw.exe"), "0.0.1").unwrap();
    }
    let (m, w) = (main_asset(), w_asset());
    let net = release("9.8.7", &[(&m, b"9.8.7"), (&w, b"9.8.7w")], None);
    let a = installer(&d.0, net, None).install("9.8.7");
    assert!(a.ok, "{}", a.detail);
    assert_eq!(a.installed.as_deref(), Some("9.8.7"));
    assert_eq!(std::fs::read_to_string(main_local(&d.0)).unwrap(), "9.8.7");
    if cfg!(windows) {
        assert_eq!(
            std::fs::read_to_string(d.0.join("cc-telemetryw.exe")).unwrap(),
            "9.8.7w"
        );
    }
    // Not running, so the old files are gone already; nothing staged is left.
    let left: Vec<String> = std::fs::read_dir(&d.0)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        left.iter()
            .all(|n| !n.contains(".new") && !n.contains(".old")),
        "{left:?}"
    );
}

#[test]
fn release_install_refuses_a_bad_checksum() {
    let d = TempDir::new("sum");
    std::fs::write(main_local(&d.0), "0.0.1").unwrap();
    let m = main_asset();
    let net = release("9.8.7", &[(&m, b"9.8.7")], Some(&m));
    let a = installer(&d.0, net, None).install("9.8.7");
    assert!(!a.ok);
    assert!(
        a.detail.contains("does not match SHA256SUMS"),
        "{}",
        a.detail
    );
    assert_eq!(std::fs::read_to_string(main_local(&d.0)).unwrap(), "0.0.1");
    assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 1);
}

/// A release whose SHA256SUMS lists the files correctly but isn't signed
/// with the release key (missing, replaced, or signed by someone else) is
/// refused before anything is downloaded or changed.
#[test]
fn release_install_needs_a_signed_sha256sums() {
    let m = main_asset();
    let sums_url = release_url("9.8.7", "SHA256SUMS");
    let sig_url = release_url("9.8.7", "SHA256SUMS.sig");
    // (what, change to the release: given the files and the two URLs)
    type Change = fn(&mut FakeNet, &str, &str);
    let cases: Vec<(&str, Change)> = vec![
        ("no signature", |n, _, sig| {
            n.files.remove(sig);
        }),
        ("another list", |n, sums, _| {
            let mut s = n.files[sums].clone();
            s.extend_from_slice(
                format!(
                    "{}  extra
",
                    "0".repeat(64)
                )
                .as_bytes(),
            );
            n.files.insert(sums.to_string(), s);
        }),
        ("someone else's key", |n, sums, sig| {
            let other = ring::signature::Ed25519KeyPair::from_seed_unchecked(&[9u8; 32]).unwrap();
            let s = crate::util::hex(other.sign(&n.files[sums]).as_ref());
            n.files.insert(sig.to_string(), s.into_bytes());
        }),
    ];
    for (what, change) in cases {
        let d = TempDir::new("sig");
        std::fs::write(main_local(&d.0), "0.0.1").unwrap();
        let mut net = release("9.8.7", &[(&m, b"9.8.7")], None);
        change(&mut net, &sums_url, &sig_url);
        let a = installer(&d.0, net, None).install("9.8.7");
        assert!(!a.ok, "{what}: {}", a.detail);
        assert!(
            a.detail.contains("signature") || a.detail.contains("not signed"),
            "{what}: {}",
            a.detail
        );
        assert_eq!(
            std::fs::read_to_string(main_local(&d.0)).unwrap(),
            "0.0.1",
            "{what}"
        );
        assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 1, "{what}");
    }
}

#[test]
fn release_install_checks_the_new_version() {
    let d = TempDir::new("ver");
    std::fs::write(main_local(&d.0), "0.0.1").unwrap();
    let m = main_asset();
    let net = release("9.8.7", &[(&m, b"whatever")], None);
    let a = installer(&d.0, net, Some("1.0.0")).install("9.8.7");
    assert!(!a.ok);
    assert!(a.detail.contains("reports version 1.0.0"), "{}", a.detail);
    assert_eq!(std::fs::read_to_string(main_local(&d.0)).unwrap(), "0.0.1");
    assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 1);
}

#[test]
fn release_install_without_an_asset_for_this_target() {
    let d = TempDir::new("noasset");
    let net = release(
        "9.8.7",
        &[("cc-telemetry-mips-unknown-linux-musl", b"x")],
        None,
    );
    let a = installer(&d.0, net, None).install("9.8.7");
    assert!(!a.ok);
    assert!(
        a.detail.contains("has no binary for other-target"),
        "{}",
        a.detail
    );
    let net = FakeNet::default();
    let a = installer(&d.0, net, None).install("9.8.7");
    assert!(a
        .detail
        .contains("Could not download SHA256SUMS of v9.8.7: HTTP 404"));
}

#[test]
fn release_install_takes_only_a_version() {
    let d = TempDir::new("bad");
    let a = installer(&d.0, FakeNet::default(), None).install("1.2.3/../../x");
    assert!(!a.ok && a.detail.starts_with("not a version"));
}

#[cfg(windows)]
#[test]
fn windowless_twin_required_when_installed() {
    let d = TempDir::new("w");
    std::fs::write(main_local(&d.0), "0.0.1").unwrap();
    std::fs::write(d.0.join("cc-telemetryw.exe"), "0.0.1").unwrap();
    let m = main_asset();
    let net = release("9.8.7", &[(&m, b"9.8.7")], None);
    let a = installer(&d.0, net, None).install("9.8.7");
    assert!(
        !a.ok && a.detail.contains("no entry for cc-telemetryw-"),
        "{}",
        a.detail
    );
    assert_eq!(std::fs::read_to_string(main_local(&d.0)).unwrap(), "0.0.1");
}

#[cfg(windows)]
#[test]
fn running_exe_is_renamed_aside_and_cleaned_up_later() {
    // A real running exe: Windows lets it be renamed, not deleted or overwritten.
    let sys = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap();
    let d = TempDir::new("busy");
    let dest = main_local(&d.0);
    std::fs::copy(sys.join("System32").join("ping.exe"), &dest).unwrap();
    let mut child = std::process::Command::new(&dest)
        .args(["-n", "30", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        std::fs::remove_file(&dest).is_err(),
        "a running exe cannot be deleted"
    );
    let new = new_path(&dest);
    std::fs::write(&new, "new").unwrap();
    swap_all(&[(new.clone(), dest.clone())]).unwrap();
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), "new");
    assert!(old_path(&dest).exists(), "still running, so left for later");
    assert!(!cleanup_old_binaries(&d.0), "cannot delete it yet");
    let _ = child.kill();
    let _ = child.wait();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(cleanup_old_binaries(&d.0));
    assert!(!old_path(&dest).exists());
    assert!(!new.exists());
}

#[test]
fn cleanup_removes_leftovers_only() {
    let d = TempDir::new("clean");
    for n in [
        "cc-telemetry.exe.old",
        "cc-telemetryw.exe.old-123",
        "cc-telemetry.old",
        "cc-telemetry.new.exe", // fresh: an update may be writing it
        "other.exe.old",
        "cc-telemetry.exe",
    ] {
        std::fs::write(d.0.join(n), "x").unwrap();
    }
    assert!(cleanup_old_binaries(&d.0));
    let mut left: Vec<String> = std::fs::read_dir(&d.0)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(
        left,
        ["cc-telemetry.exe", "cc-telemetry.new.exe", "other.exe.old"]
    );
}

#[test]
fn version_output() {
    assert_eq!(
        parse_version_output("cc-telemetry, version 1.2.3\n").as_deref(),
        Some("1.2.3")
    );
    assert_eq!(parse_version_output("garbage"), None);
}

// --- telling a wheel install from a standalone one -------------------------

#[test]
fn standalone_binary_is_not_a_pip_install() {
    let d = TempDir::new("standalone");
    let exe = d.0.join("bin").join(format!("cc-telemetry{EXE}"));
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(
        d.0.join("bin").join(if cfg!(windows) {
            "python.exe"
        } else {
            "python3"
        }),
        "",
    )
    .unwrap();
    // A python next to it, but no cc-telemetry wheel: never probed.
    let probed = RefCell::new(0);
    let probe = |_: &Path| {
        *probed.borrow_mut() += 1;
        Some(("1.0.0".to_string(), false))
    };
    assert!(detect_pip(&exe, None, &probe).is_none());
    assert_eq!(*probed.borrow(), 0);
}

#[test]
fn wheel_in_a_venv_is_upgraded_with_its_python() {
    let d = TempDir::new("venv");
    let (scripts, site) = if cfg!(windows) {
        (d.0.join("Scripts"), d.0.join("Lib").join("site-packages"))
    } else {
        (
            d.0.join("bin"),
            d.0.join("lib").join("python3.12").join("site-packages"),
        )
    };
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::create_dir_all(site.join("cc_telemetry-0.5.0.dist-info")).unwrap();
    let python = scripts.join(if cfg!(windows) {
        "python.exe"
    } else {
        "python3"
    });
    std::fs::write(&python, "").unwrap();
    let exe = scripts.join(format!("cc-telemetry{EXE}"));
    let want = python.clone();
    let probe = move |p: &Path| (p == want).then(|| ("0.5.0".to_string(), false));
    let p = detect_pip(&exe, None, &probe).expect("a pip install");
    assert_eq!(p.python, python);
    assert!(!p.user);
    assert_eq!(p.scripts.as_deref(), Some(scripts.as_path()));
    assert_eq!(p.method(), Method::Pip);
    assert!(python_candidates(&scripts, &site).contains(&python));
}

#[test]
fn shim_python_wins_and_keeps_user_installs_user() {
    let d = TempDir::new("shim");
    let exe = d.0.join(format!("cc-telemetry{EXE}"));
    let py = d.0.join("python-from-shim");
    let probe = |_: &Path| Some(("0.5.0".to_string(), true));
    let p = detect_pip(&exe, Some(py.clone()), &probe).unwrap();
    assert_eq!(p.python, py);
    assert!(p.user);
    // A shim Python without the wheel does not count.
    let none = |_: &Path| None;
    assert!(detect_pip(&exe, Some(py), &none).is_none());
}
