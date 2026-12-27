//! Port of agent/tests/test_plan_usage.py and the signature / shared-reading
//! cases of agent/tests/test_limits_watch.py. Fake HTTP only: nothing here
//! talks to Anthropic or touches the real Claude login.

use super::*;
use serde_json::json;
use std::sync::{Arc, Mutex};

pub(crate) fn temp_dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("cc-telemetry-test-{}", crate::util::uuid4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Trimmed from a real response; codename fields left out on purpose.
pub(crate) fn sample() -> Value {
    json!({
        "five_hour": {"utilization": 52.0, "utilization_precise": 51.6, "resets_at": "2026-12-04T03:50:00.536494+00:00"},
        "seven_day": {"utilization": 88.0, "utilization_precise": 87.6, "resets_at": "2026-12-05T18:00:00.536517+00:00"},
        "seven_day_opus": null,
        "tangelo": null,
        "extra_usage": {"is_enabled": false, "monthly_limit": null, "used_credits": null, "utilization": null, "currency": null},
        "limits": [
            {"kind": "session", "group": "session", "percent": 52, "severity": "normal",
             "resets_at": "2026-12-04T03:50:00.536494+00:00", "scope": null, "is_active": false, "percent_precise": 51.6},
            {"kind": "weekly_all", "group": "weekly", "percent": 88, "severity": "warning",
             "resets_at": "2026-12-05T18:00:00.536517+00:00", "scope": null, "is_active": true, "percent_precise": 87.6},
            {"kind": "weekly_scoped", "group": "weekly", "percent": 64, "severity": "normal",
             "resets_at": "2026-12-05T18:00:00.536672+00:00",
             "scope": {"model": {"id": null, "display_name": "Fable"}, "surface": null},
             "is_active": false, "percent_precise": 63.2},
        ],
        "seven_day_breakdown": {
            "as_of": "2026-12-04T02:41:19.564517+00:00",
            "window_started_at": "2026-11-28T18:00:00.536517+00:00",
            "rows": [
                {"key": "claude_code", "display_name": "Claude Code", "percent": 85, "percent_of_limit": 75},
                {"key": "chat", "display_name": "Chats", "percent": 0, "percent_of_limit": 0},
                {"key": "cowork", "display_name": "Cowork", "percent": 15, "percent_of_limit": 13},
            ],
        },
    })
}

// Shapes of the real profile/account responses, with made-up personal data.
fn profile() -> Value {
    json!({
        "account": {"uuid": "acc-uuid-1", "full_name": "TestUser Name", "email": "testuser@example.com",
                    "has_claude_max": true, "has_claude_pro": false},
        "organization": {"uuid": "org-max", "name": "testuser@example.com's Organization",
                         "organization_type": "claude_max", "billing_type": "stripe_subscription",
                         "rate_limit_tier": "default_claude_max_5x", "has_extra_usage_enabled": false,
                         "subscription_status": "active", "subscription_created_at": "2026-08-07T10:04:41.612163Z"},
    })
}

fn account() -> Value {
    json!({
        "email_address": "testuser@example.com",
        "memberships": [
            {"organization": {"uuid": "org-api", "billing_issue": {"kind": "card_declined"}, "subscription_pause": null}},
            {"organization": {"uuid": "org-max", "billing_issue": null, "subscription_pause": null}},
        ],
    })
}

pub(crate) const ACCESS: &str = "sk-ant-oat01-ACCESS-SECRET";
pub(crate) const REFRESH: &str = "sk-ant-ort01-REFRESH-SECRET";

type Call = (String, Vec<(&'static str, String)>, Option<Value>);

pub(crate) struct FakeHttp {
    calls: Vec<Call>,
    usage_status: u16,
    token_reply: (u16, Value),
    profile_reply: (u16, Value),
    account_reply: (u16, Value),
    down: bool,
}

impl FakeHttp {
    fn new() -> FakeHttp {
        FakeHttp {
            calls: Vec::new(),
            usage_status: 200,
            token_reply: (
                200,
                json!({"access_token": "NEW-ACCESS", "refresh_token": "NEW-REFRESH", "expires_in": 28800}),
            ),
            profile_reply: (200, profile()),
            account_reply: (200, account()),
            down: false,
        }
    }

    fn reply(&mut self, req: &HttpRequest) -> Result<(u16, Value), Fail> {
        if self.down {
            return Err(Fail::Reach("could not reach Anthropic (URLError)".into()));
        }
        self.calls
            .push((req.url.clone(), req.headers.clone(), req.body.clone()));
        Ok(match req.url.as_str() {
            TOKEN_URL => self.token_reply.clone(),
            PROFILE_URL => self.profile_reply.clone(),
            ACCOUNT_URL => self.account_reply.clone(),
            u => {
                assert_eq!(u, USAGE_URL);
                let body = if self.usage_status == 200 {
                    sample()
                } else {
                    json!({"error": "x"})
                };
                (self.usage_status, body)
            }
        })
    }
}

pub(crate) struct World {
    pub dir: PathBuf,
    pub http: Arc<Mutex<FakeHttp>>,
    pub logs: Arc<Mutex<Vec<String>>>,
    pub p: PlanUsage,
}

impl World {
    pub fn new() -> World {
        let dir = temp_dir();
        std::fs::create_dir_all(dir.join(".claude")).unwrap();
        let http = Arc::new(Mutex::new(FakeHttp::new()));
        let logs = Arc::new(Mutex::new(Vec::new()));
        let (h, l) = (http.clone(), logs.clone());
        let p = PlanUsage {
            credentials: dir.join(".claude").join(".credentials.json"),
            refresh_lock: dir.join(".oauth_refresh.lock"),
            subscription_cache: dir.join("subscription.json"),
            read_lock: dir.join(".plan_usage_read.lock"),
            last_reading: dir.join("plan_usage_last.json"),
            refused_login: dir.join("login_refused.json"),
            http: Box::new(move |req| h.lock().unwrap().reply(req)),
            keychain: Box::new(|| None),
            log: Box::new(move |level, msg| l.lock().unwrap().push(format!("[{level}] {msg}"))),
            last_status: AtomicI32::new(-1),
        };
        World { dir, http, logs, p }
    }

    pub fn write_login(&self, expires_in_ms: i64) {
        let exp = (now_s() * 1000.0) as i64 + expires_in_ms;
        std::fs::write(
            &self.p.credentials,
            json!({
                "claudeAiOauth": {
                    "accessToken": ACCESS, "refreshToken": REFRESH,
                    "expiresAt": exp,
                    "scopes": ["user:inference", "user:profile"],
                    "subscriptionType": "max", "rateLimitTier": "default_claude_max_5x",
                },
                "otherField": {"keep": true},
            })
            .to_string(),
        )
        .unwrap();
    }

    fn urls(&self) -> Vec<String> {
        self.http
            .lock()
            .unwrap()
            .calls
            .iter()
            .map(|c| c.0.clone())
            .collect()
    }

    fn count(&self, url: &str) -> usize {
        self.urls().iter().filter(|u| *u == url).count()
    }

    fn http(&self) -> std::sync::MutexGuard<'_, FakeHttp> {
        self.http.lock().unwrap()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn hours_ago(h: i64) -> PyDateTime {
    PyDateTime::utc(chrono::Utc::now().naive_utc() - chrono::Duration::hours(h))
}

// ---------------------------------------------------------------- parse

#[test]
fn parse_keeps_what_the_app_shows() {
    let r = parse_usage(&sample(), None).unwrap();
    assert_eq!(r["window_5h_percent"], json!(51.6));
    assert_eq!(r["window_1w_percent"], json!(87.6));
    assert_eq!(r["source"], "claude");
    assert!(r["five_hour_resets_at"]
        .as_str()
        .unwrap()
        .starts_with("2026-12-04T03:50:00"));
    assert!(r["seven_day_resets_at"]
        .as_str()
        .unwrap()
        .starts_with("2026-12-05T18:00:00"));
    let limits = r["details"]["limits"].as_array().unwrap();
    let got: Vec<(Value, Value, Value)> = limits
        .iter()
        .map(|x| (x["kind"].clone(), x["percent"].clone(), x["model"].clone()))
        .collect();
    assert_eq!(
        got,
        vec![
            (json!("session"), json!(51.6), Value::Null),
            (json!("weekly_all"), json!(87.6), Value::Null),
            (json!("weekly_scoped"), json!(63.2), json!("Fable")),
        ]
    );
    assert_eq!(limits[1]["severity"], "warning");
    let names: Vec<&str> = r["details"]["breakdown"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Claude Code", "Chats", "Cowork"]);
    assert_eq!(r["details"]["extra_usage"]["enabled"], json!(false));
}

#[test]
fn parse_drops_unknown_fields() {
    assert!(!dumps(&parse_usage(&sample(), None).unwrap(), false, false).contains("tangelo"));
}

#[test]
fn parse_garbage_is_none() {
    assert!(parse_usage(&Value::Null, None).is_none());
    assert!(parse_usage(&json!({"five_hour": null, "seven_day": null}), None).is_none());
}

#[test]
fn parse_output_is_pythons() {
    // json.dumps(parse_usage(SAMPLE, now=datetime(2026, 12, 4, 2, 41, 19, 999, timezone.utc)))
    // from the Python agent.
    let now = PyDateTime::utc(
        chrono::NaiveDate::from_ymd_opt(2026, 12, 4)
            .unwrap()
            .and_hms_micro_opt(2, 41, 19, 999)
            .unwrap(),
    );
    let r = parse_usage(&sample(), Some(now)).unwrap();
    assert_eq!(
        dumps(&r, false, false),
        include_str!("testdata/parse_usage.json").trim_end()
    );
}

// ---------------------------------------------------------------- read

#[test]
fn valid_login_reads_usage() {
    let w = World::new();
    w.write_login(3_600_000);
    let r = w.p.read(SHARE_S).unwrap();
    assert_eq!(r["window_1w_percent"], json!(87.6));
    let http = w.http();
    let (url, headers, _) = &http.calls[0];
    assert_eq!(url, USAGE_URL);
    let auth = headers.iter().find(|h| h.0 == "Authorization").unwrap();
    assert_eq!(auth.1, format!("Bearer {ACCESS}"));
    assert!(
        headers.contains(&("anthropic-beta", "oauth-2025-04-20".into()))
            && headers.contains(&("User-Agent", "cc-telemetry".into()))
            && headers.contains(&("Accept", "application/json".into()))
    );
    assert!(
        http.calls.iter().all(|c| c.0 != TOKEN_URL),
        "no renewal while valid"
    );
}

#[test]
fn no_login_is_none_without_network() {
    let w = World::new();
    assert!(w.p.read(SHARE_S).is_none());
    assert!(w.http().calls.is_empty());
}

#[test]
fn keychain_login_is_used_but_never_renewed() {
    let mut w = World::new();
    let exp = (now_s() * 1000.0) as i64 - 600_000;
    w.p.keychain = Box::new(move || {
        Some(
            json!({"claudeAiOauth": {"accessToken": ACCESS, "refreshToken": REFRESH, "expiresAt": exp}}),
        )
    });
    assert!(
        w.p.read(SHARE_S).is_none(),
        "expired Keychain login: read-only for us"
    );
    assert!(w.http().calls.is_empty());
    w.p.keychain = Box::new(|| Some(json!({"claudeAiOauth": {"accessToken": ACCESS}})));
    assert!(w.p.read(0.0).is_some());
}

#[test]
fn about_to_expire_is_left_to_claude_code() {
    let w = World::new();
    w.write_login(-30_000); // expired 30 s ago: inside the grace period
    w.p.read(SHARE_S);
    assert!(w.urls().iter().all(|u| u != TOKEN_URL));
}

#[test]
fn expired_login_is_renewed_and_saved() {
    let w = World::new();
    w.write_login(-10 * 60_000);
    assert!(w.p.read(SHARE_S).is_some());
    {
        let http = w.http();
        let (url, _, body) = &http.calls[0];
        assert_eq!(url, TOKEN_URL);
        assert_eq!(
            body.as_ref().unwrap(),
            &json!({"grant_type": "refresh_token", "refresh_token": REFRESH,
                    "client_id": CLIENT_ID, "scope": "user:inference user:profile"})
        );
        let auth = http.calls[1]
            .1
            .iter()
            .find(|h| h.0 == "Authorization")
            .unwrap();
        assert_eq!(auth.1, "Bearer NEW-ACCESS");
    }
    let text = std::fs::read_to_string(&w.p.credentials).unwrap();
    let saved: Value = serde_json::from_str(&text).unwrap();
    let o = &saved["claudeAiOauth"];
    assert_eq!(o["accessToken"], "NEW-ACCESS");
    assert_eq!(o["refreshToken"], "NEW-REFRESH");
    assert!(o["expiresAt"].as_f64().unwrap() > now_s() * 1000.0 + 7.0 * 3600.0 * 1000.0);
    assert_eq!(o["subscriptionType"], "max");
    assert_eq!(
        saved["otherField"],
        json!({"keep": true}),
        "other fields untouched"
    );
    // Written as Python's json.dumps, keys in their old order.
    assert!(text.starts_with("{\"claudeAiOauth\": {\"accessToken\": \"NEW-ACCESS\", \"refreshToken\": \"NEW-REFRESH\", \"expiresAt\": "));
    assert!(!w.p.refresh_lock.exists());
}

#[test]
fn failed_renewal_leaves_the_file_alone() {
    let w = World::new();
    w.write_login(-10 * 60_000);
    let before = std::fs::read_to_string(&w.p.credentials).unwrap();
    w.http().token_reply = (400, json!({"error": "invalid_grant"}));
    assert!(w.p.read(SHARE_S).is_none());
    assert_eq!(std::fs::read_to_string(&w.p.credentials).unwrap(), before);
    assert!(!w.p.refresh_lock.exists());
}

fn renewals(w: &World) -> usize {
    w.urls().iter().filter(|u| *u == TOKEN_URL).count()
}

#[test]
fn a_refused_login_is_not_sent_again() {
    let w = World::new();
    w.write_login(-10 * 60_000);
    w.http().token_reply = (400, json!({"error": "invalid_grant"}));
    assert_eq!(w.p.login_refused_at(), None);
    for _ in 0..5 {
        assert!(w.p.read(SHARE_S).is_none());
    }
    assert_eq!(renewals(&w), 1, "asked once");
    assert_eq!(
        w.logs.lock().unwrap().len(),
        1,
        "and said once: {:?}",
        w.logs
    );
    let at = w.p.login_refused_at().expect("known to be refused");
    assert!((now_s() - at).abs() < 60.0);

    // A day later it is tried once more; the date it was first refused stays.
    let mut note: Value =
        serde_json::from_str(&std::fs::read_to_string(&w.p.refused_login).unwrap()).unwrap();
    note["at"] = json!(at - REFUSED_RETRY_S - 5.0);
    note["tried_at"] = json!(at - REFUSED_RETRY_S - 5.0);
    std::fs::write(&w.p.refused_login, note.to_string()).unwrap();
    w.p.read(SHARE_S);
    w.p.read(SHARE_S);
    assert_eq!(renewals(&w), 2);
    assert!((w.p.login_refused_at().unwrap() - (at - REFUSED_RETRY_S - 5.0)).abs() < 1.0);
}

#[test]
fn a_new_login_works_at_once() {
    let w = World::new();
    w.write_login(-10 * 60_000);
    w.http().token_reply = (400, json!({"error": "invalid_grant"}));
    w.p.read(SHARE_S);
    assert!(w.p.login_refused_at().is_some());

    // `claude auth login`: new tokens in the same file.
    let swap = |from: &str, to: &str| {
        let text = std::fs::read_to_string(&w.p.credentials).unwrap();
        assert!(text.contains(from));
        std::fs::write(&w.p.credentials, text.replace(from, to)).unwrap();
    };
    swap(REFRESH, "ANOTHER-REFRESH");
    assert_eq!(w.p.login_refused_at(), None);
    // Even an expired one is renewed: only the refused login is held back.
    w.http().token_reply = (200, json!({"access_token": "A2", "expires_in": 28800}));
    assert!(w.p.read(SHARE_S).is_some());
    assert_eq!(renewals(&w), 2);
}

#[test]
fn trouble_on_anthropics_side_is_not_a_refusal() {
    for status in [429, 500, 503] {
        let w = World::new();
        w.write_login(-10 * 60_000);
        w.http().token_reply = (status, json!(null));
        w.p.read(SHARE_S);
        w.p.read(SHARE_S);
        assert_eq!(renewals(&w), 2, "HTTP {status}: tried again");
        assert_eq!(w.p.login_refused_at(), None);
    }
}

#[test]
fn renewal_skipped_while_another_process_renews() {
    let w = World::new();
    w.write_login(-10 * 60_000);
    std::fs::write(&w.p.refresh_lock, "").unwrap();
    assert!(w.p.read(SHARE_S).is_none());
    assert!(w.urls().iter().all(|u| u != TOKEN_URL));
}

#[test]
fn a_401_renews_only_a_really_expired_login() {
    let w = World::new();
    w.write_login(3_600_000);
    w.http().usage_status = 401;
    assert!(w.p.read(SHARE_S).is_none());
    assert_eq!(
        w.urls(),
        [USAGE_URL],
        "valid by its expiry: not renewed, not asked twice"
    );
    assert_eq!(w.p.last_status(), Some(401));
}

#[test]
fn tokens_never_logged() {
    let w = World::new();
    w.write_login(-10 * 60_000);
    w.http().token_reply = (400, json!({"error": "invalid_grant", "echo": REFRESH}));
    w.p.read(SHARE_S);
    w.write_login(3_600_000);
    w.http().usage_status = 500;
    w.p.read(SHARE_S);
    let logs = w.logs.lock().unwrap().join("\n");
    assert!(!logs.is_empty(), "failures are logged");
    assert!(!logs.contains(ACCESS) && !logs.contains(REFRESH) && !logs.contains("SECRET"));
    assert!(logs.contains(
        "[WARNING] Plan usage: the Claude login has expired (HTTP 400). Run `claude auth login`"
    ));
    let note = std::fs::read_to_string(&w.p.refused_login).unwrap();
    assert!(!note.contains("SECRET"), "only a hash of the token is kept");
    assert!(logs.contains("[INFO] Plan usage: Anthropic answered HTTP 500"));
}

#[test]
fn network_down_is_none() {
    let w = World::new();
    w.write_login(3_600_000);
    w.http().down = true;
    assert!(w.p.read(SHARE_S).is_none());
    assert!(w
        .logs
        .lock()
        .unwrap()
        .contains(&"[INFO] Plan usage: could not reach Anthropic (URLError)".to_string()));
}

#[test]
fn expiry_rules() {
    let m = |v: Value| v.as_object().unwrap().clone();
    assert!(
        !expired(&m(json!({})), Some(1e13)),
        "unknown expiry: just try it"
    );
    assert!(!expired(&m(json!({"expiresAt": 0})), Some(1e13)));
    assert!(!expired(&m(json!({"expiresAt": "soon"})), Some(1e13)));
    assert!(!expired(&m(json!({"expiresAt": 1000})), Some(61_000.0)));
    assert!(expired(&m(json!({"expiresAt": 1000})), Some(61_001.0)));
}

// ---------------------------------------------------------------- subscription

#[test]
fn subscription_keeps_plan_and_state_only() {
    let s = parse_subscription(&profile(), Some(&account()), None).unwrap();
    assert_eq!(s["plan"], "Max 5x");
    assert_eq!(s["status"], "active");
    assert!(s["started_at"]
        .as_str()
        .unwrap()
        .starts_with("2026-08-07T10:04:41"));
    assert_eq!(s["billing_type"], "stripe_subscription");
    // The payment problem belongs to another organization: not this plan's.
    assert_eq!(s["billing_issue"], json!(false));
    assert_eq!(s["paused"], json!(false));
    let text = dumps(&s, false, false);
    for private in [
        "testuser@example.com",
        "TestUser Name",
        "org-max",
        "acc-uuid-1",
    ] {
        assert!(!text.contains(private));
    }
}

#[test]
fn subscription_payment_problem_and_pause() {
    let account = json!({"memberships": [{"organization": {"uuid": "org-max", "billing_issue": {"kind": "past_due"},
                                                           "subscription_pause": {"resumes_at": "x"}}}]});
    let s = parse_subscription(&profile(), Some(&account), None).unwrap();
    assert_eq!(s["billing_issue"], json!(true));
    assert_eq!(s["paused"], json!(true));
}

#[test]
fn subscription_without_account_state_is_unknown() {
    let s = parse_subscription(&profile(), None, None).unwrap();
    assert!(s["billing_issue"].is_null() && s["paused"].is_null());
}

#[test]
fn plan_names() {
    for (org, tier, label) in [
        (
            json!("claude_max"),
            json!("default_claude_max_20x"),
            Some("Max 20x"),
        ),
        (
            json!("claude_pro"),
            json!("default_claude_pro"),
            Some("Pro"),
        ),
        (json!("claude_team"), Value::Null, Some("Team")),
        (json!("something_new"), Value::Null, None),
        (json!("claude_max"), json!("max_x_max_5x"), Some("Max 5x")),
    ] {
        assert_eq!(plan_label(&org, &tier).as_deref(), label);
    }
}

#[test]
fn subscription_garbage_is_none() {
    assert!(parse_subscription(&Value::Null, None, None).is_none());
    assert!(parse_subscription(&json!({"organization": "x"}), None, None).is_none());
}

#[test]
fn subscription_sent_with_the_usage_and_asked_only_every_few_hours() {
    let w = World::new();
    w.write_login(3_600_000);
    let r = w.p.read(SHARE_S).unwrap();
    assert_eq!(r["details"]["subscription"]["plan"], "Max 5x");
    assert_eq!(w.urls(), [USAGE_URL, PROFILE_URL, ACCOUNT_URL]);
    w.http().calls.clear();
    let r = w.p.read(0.0).unwrap(); // a fresh reading, not the shared one
    assert_eq!(
        r["details"]["subscription"]["status"], "active",
        "served from the cache"
    );
    assert_eq!(w.urls(), [USAGE_URL]);
}

#[test]
fn subscription_asked_again_once_the_cache_is_old() {
    let w = World::new();
    w.write_login(3_600_000);
    let old = parse_subscription(&profile(), Some(&account()), Some(hours_ago(7))).unwrap();
    std::fs::write(&w.p.subscription_cache, old.to_string()).unwrap();
    w.p.read(SHARE_S);
    assert!(w.urls().contains(&PROFILE_URL.to_string()));
}

#[test]
fn subscription_failure_keeps_the_last_answer_and_the_usage() {
    let w = World::new();
    w.write_login(3_600_000);
    let old = parse_subscription(&profile(), Some(&account()), Some(hours_ago(7))).unwrap();
    std::fs::write(&w.p.subscription_cache, old.to_string()).unwrap();
    w.http().profile_reply = (500, Value::Null);
    let r = w.p.read(SHARE_S).unwrap();
    assert_eq!(r["window_5h_percent"], json!(51.6));
    assert_eq!(
        r["details"]["subscription"]["checked_at"],
        old["checked_at"]
    );
}

#[test]
fn no_subscription_still_gives_usage() {
    let w = World::new();
    w.write_login(3_600_000);
    w.http().profile_reply = (403, json!({"error": "scope"}));
    let r = w.p.read(SHARE_S).unwrap();
    assert_eq!(r["window_5h_percent"], json!(51.6));
    assert!(r["details"].get("subscription").is_none());
}

#[test]
fn subscription_cache_holds_nothing_private() {
    let w = World::new();
    w.write_login(3_600_000);
    w.p.read(SHARE_S);
    let text = std::fs::read_to_string(&w.p.subscription_cache).unwrap();
    assert!(
        !text.contains("testuser@example.com")
            && !text.contains(ACCESS)
            && !text.contains("org-max")
    );
}

#[test]
fn subscription_cache_from_python_is_used() {
    // A cache written by the Python agent (json.dumps, "+00:00" times).
    let w = World::new();
    w.write_login(3_600_000);
    let mut old = parse_subscription(&profile(), Some(&account()), Some(hours_ago(1))).unwrap();
    old["plan"] = json!("Max 20x");
    std::fs::write(&w.p.subscription_cache, dumps(&old, false, false)).unwrap();
    let r = w.p.read(SHARE_S).unwrap();
    assert_eq!(r["details"]["subscription"]["plan"], "Max 20x");
    assert_eq!(w.urls(), [USAGE_URL]);
}

// ---------------------------------------------------------------- collector

#[test]
fn collector_prefers_claude_then_status_line() {
    let w = World::new();
    w.write_login(3_600_000);
    let r = w.p.collect_rate_limits(Some(&w.dir), true).unwrap();
    assert_eq!(r[0].source.as_deref(), Some("claude"));
    assert_eq!(
        r[0].details.as_ref().unwrap()["limits"][2]["model"],
        "Fable"
    );
}

#[test]
fn collector_can_be_turned_off() {
    let w = World::new();
    w.write_login(3_600_000);
    assert!(w.p.collect_rate_limits(Some(&w.dir), false).is_none());
    assert!(w.http().calls.is_empty());
    crate::statusline::record(
        &json!({"rate_limits": {"five_hour": {"used_percentage": 3}}}),
        Some(&w.dir),
    )
    .unwrap();
    let r = w.p.collect_rate_limits(Some(&w.dir), false).unwrap();
    assert_eq!(r[0].window_5h_percent, Some(3.0));
    assert_eq!(r[0].source, None);
}

// ---------------------------------------------------------------- signature

/// `reading()` of test_limits_watch.py.
pub(crate) fn reading(t: f64, five: f64, week: f64, ms: &str, plan: &str) -> Value {
    let iso = py::from_timestamp_utc(t.floor()).unwrap().isoformat();
    json!({
        "timestamp": iso, "window_5h_percent": five, "window_1w_percent": week,
        "session_cost_usd": null, "session_duration_seconds": null, "source": "claude",
        "five_hour_resets_at": format!("2026-12-04T19:20:00.{ms}+00:00"),
        "seven_day_resets_at": format!("2026-12-05T18:00:00.{ms}+00:00"),
        "details": {
            "limits": [
                {"kind": "session", "group": "session", "model": null, "percent": five, "surface": null,
                 "severity": "normal", "is_active": true, "resets_at": format!("2026-12-04T19:20:00.{ms}+00:00")},
                {"kind": "weekly_all", "group": "weekly", "model": null, "percent": week, "surface": null,
                 "severity": "normal", "is_active": false, "resets_at": format!("2026-12-05T18:00:00.{ms}+00:00")},
            ],
            "breakdown": {"rows": [{"key": "claude_code", "name": "Claude Code", "percent": 84.0, "percent_of_limit": 0.2}]},
            "extra_usage": {"enabled": false},
            "subscription": {"plan": plan, "status": "active", "billing_issue": false, "paused": false},
        },
    })
}

pub(crate) const T0: f64 = 1_796_000_000.0;

fn r0() -> Value {
    reading(T0, 4.5, 0.2, "010005", "Max 5x")
}

#[test]
fn signature_is_pythons() {
    // plan_usage.reading_signature(reading(T0)) and of SAMPLE parsed at a fixed
    // time, from the Python agent.
    assert_eq!(reading_signature(&r0()), "e810b1474f900024");
    let now = PyDateTime::utc(
        chrono::NaiveDate::from_ymd_opt(2026, 12, 4)
            .unwrap()
            .and_hms_opt(2, 41, 19)
            .unwrap(),
    );
    let mut r = parse_usage(&sample(), Some(now)).unwrap();
    assert_eq!(reading_signature(&r), "86e34d98eb0a3852");
    r["details"]["subscription"] =
        parse_subscription(&profile(), Some(&account()), Some(now)).unwrap();
    assert_eq!(reading_signature(&r), "10fede9dc6e5a093");
}

#[test]
fn same_values_same_signature() {
    let a = r0();
    let mut b = reading(T0 + 300.0, 4.5, 0.2, "596510", "Max 5x");
    b["details"]["checked_at"] = json!("2026-11-30T00:58:20+00:00");
    assert_eq!(
        reading_signature(&a),
        reading_signature(&b),
        "time taken, ms jitter and checked_at don't count"
    );
}

#[test]
fn reset_times_a_moment_apart_are_the_same_minute() {
    let a = r0();
    let mut b = r0();
    b["seven_day_resets_at"] = json!("2026-12-05T17:59:59.596510+00:00");
    b["details"]["limits"][1]["resets_at"] = json!("2026-12-05T17:59:59.596510+00:00");
    assert_eq!(reading_signature(&a), reading_signature(&b));
}

#[test]
fn what_the_dashboard_shows_counts() {
    let changes: Vec<fn(&mut Value)> = vec![
        |r| r["window_1w_percent"] = json!(90.8),
        |r| r["details"]["limits"][1]["percent"] = json!(90.8),
        |r| r["details"]["limits"][1]["severity"] = json!("critical"),
        |r| r["seven_day_resets_at"] = json!("2026-12-12T18:00:00+00:00"),
        |r| r["details"]["breakdown"]["rows"][0]["percent"] = json!(70.0),
        |r| r["details"]["extra_usage"]["enabled"] = json!(true),
        |r| r["details"]["subscription"]["status"] = json!("past_due"),
    ];
    for change in changes {
        let a = r0();
        let mut b = r0();
        change(&mut b);
        assert_ne!(reading_signature(&a), reading_signature(&b));
    }
}

// ---------------------------------------------------------------- shared reading and its lock

#[test]
fn a_fresh_reading_is_shared() {
    let w = World::new();
    w.write_login(3_600_000);
    let a = w.p.read(SHARE_S);
    let b = w.p.read(SHARE_S);
    assert!(a.is_some() && a == b);
    assert_eq!(
        w.count(USAGE_URL),
        1,
        "the second caller reuses the first answer"
    );
    w.p.read(0.0);
    assert_eq!(w.count(USAGE_URL), 2);
}

#[test]
fn an_old_reading_is_not_shared() {
    let w = World::new();
    w.write_login(3_600_000);
    let r = w.p.read(SHARE_S).unwrap();
    w.p.remember(&r, None, Some(now_s() - SHARE_S - 1.0));
    w.p.read(SHARE_S);
    assert_eq!(w.count(USAGE_URL), 2);
}

#[test]
fn same_values_keep_the_row_that_holds_them() {
    let w = World::new();
    w.write_login(3_600_000);
    let first = w.p.read(SHARE_S).unwrap();
    w.p.remember(
        &first,
        Some("2026-12-04T10:00:00+00:00"),
        Some(now_s() - 600.0),
    );
    w.p.read(SHARE_S);
    assert_eq!(
        w.p.last_reading().unwrap()["stored_timestamp"],
        "2026-12-04T10:00:00+00:00"
    );
}

#[test]
fn the_shared_file_never_holds_the_login() {
    let w = World::new();
    w.write_login(3_600_000);
    w.p.read(SHARE_S);
    let text = std::fs::read_to_string(&w.p.last_reading).unwrap();
    assert!(!text.contains(ACCESS) && !text.contains(REFRESH) && !text.contains("accessToken"));
    // Python's layout: {"at": <float>, "result": {...}, "signature": "...", "stored_timestamp": "..."}
    assert!(text.starts_with("{\"at\": "));
    assert!(text.contains(", \"result\": {\"timestamp\": "));
    let r = w.p.last_reading().unwrap();
    assert_eq!(r["signature"], json!(reading_signature(&r["result"])));
    assert_eq!(r["stored_timestamp"], r["result"]["timestamp"]);
}

#[test]
fn a_python_reading_is_shared() {
    // plan_usage_last.json as the Python agent writes it.
    let w = World::new();
    w.write_login(3_600_000);
    let r = r0();
    let text = format!(
        "{{\"at\": {}, \"result\": {}, \"signature\": \"{}\", \"stored_timestamp\": \"{}\"}}",
        py::float_repr(now_s()),
        dumps(&r, false, false),
        reading_signature(&r),
        r["timestamp"].as_str().unwrap()
    );
    std::fs::write(&w.p.last_reading, text).unwrap();
    assert_eq!(w.p.read(SHARE_S), Some(r));
    assert!(w.http().calls.is_empty());
}

#[test]
fn a_429_is_remembered_for_the_backoff() {
    let w = World::new();
    w.write_login(3_600_000);
    w.http().usage_status = 429;
    assert!(w.p.read(SHARE_S).is_none());
    assert_eq!(w.p.last_status(), Some(429));
    assert!(!w.p.read_lock.exists(), "lock released");
}

#[test]
fn one_at_a_time_and_the_waiting_one_reuses_the_answer() {
    let w = World::new();
    w.write_login(3_600_000);
    // Another process is asking right now (holds the lock), and answers in 0.6 s.
    assert!(acquire_lock(&w.p.read_lock, 120.0));
    let theirs = reading(now_s(), 4.5, 33.3, "010005", "Max 5x");
    let (lock, last, t) = (
        w.p.read_lock.clone(),
        w.p.last_reading.clone(),
        theirs.clone(),
    );
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(600));
        remember_at(&last, &t, None, None);
        release_lock(&lock);
    });
    let start = std::time::Instant::now();
    let mine = w.p.read(SHARE_S);
    assert!(
        start.elapsed() >= Duration::from_millis(500),
        "waited for the other process"
    );
    assert_eq!(mine, Some(theirs));
    assert!(
        w.http().calls.is_empty(),
        "and used its answer instead of asking again"
    );
    other.join().unwrap();
}

#[test]
fn a_stale_lock_doesnt_block_forever() {
    let w = World::new();
    w.write_login(3_600_000);
    let f = std::fs::File::create(&w.p.read_lock).unwrap();
    let old = SystemTime::now() - Duration::from_secs(TIMEOUT * 3 + 5);
    f.set_modified(old).unwrap();
    drop(f);
    assert!(w.p.read(SHARE_S).is_some());
    assert_eq!(w.count(USAGE_URL), 1);
}

#[test]
fn rate_limit_record_from_reading() {
    let r = to_rate_limit(&r0()).unwrap();
    assert_eq!(r.timestamp, "2026-11-30T00:53:20+00:00");
    assert_eq!(r.window_5h_percent, Some(4.5));
    assert_eq!(r.source.as_deref(), Some("claude"));
    assert_eq!(fmt_percent(12.0), "12.0");
    assert_eq!(fmt_percent(87.6), "87.6");
}
