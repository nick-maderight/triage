use super::{AppState, card_from_event};
use crate::db::Db;
use crate::events::{CloudEvent, Kind, Swipe};
use axum::http::StatusCode;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[test]
fn host_without_port_matches_configured_host_port() {
    let host = "localhost".parse::<axum::http::uri::Authority>().unwrap();
    let mismatched_port = "localhost:3001"
        .parse::<axum::http::uri::Authority>()
        .unwrap();

    assert!(super::valid_host(&host, Some(3000), &[]));
    assert!(!super::valid_host(&mismatched_port, Some(3000), &[]));
}

#[test]
fn extra_allowed_host_is_accepted_only_when_configured() {
    let configured = ["inbox.example.test".to_owned()];
    let host = "inbox.example.test:7340"
        .parse::<axum::http::uri::Authority>()
        .unwrap();
    let evil = "evil.example:7340"
        .parse::<axum::http::uri::Authority>()
        .unwrap();
    let localhost = "localhost:7340"
        .parse::<axum::http::uri::Authority>()
        .unwrap();

    assert!(super::valid_host(&host, None, &configured));
    assert!(!super::valid_host(&host, None, &[]));
    assert!(!super::valid_host(&evil, None, &configured));
    assert!(super::valid_host(&localhost, None, &[]));
}

#[test]
fn roles_from_config_parses_role_names_as_role_selectors() {
    let config = r#"{"key":"modelRoles","value":{"smol":"provider/b","default":"provider/a","plan":"provider/c"},"type":"record","description":""}"#;
    let roles = super::roles_from_config(config, None);
    let entries: Vec<(&str, &str)> = roles
        .iter()
        .map(|role| (role.selector.as_str(), role.name.as_str()))
        .collect();
    assert_eq!(
        entries,
        [
            ("@default", "default role (provider/a)"),
            ("@plan", "plan role (provider/c)"),
            ("@smol", "smol role (provider/b)")
        ]
    );
    assert!(super::roles_from_config(r#"{"key":"modelRoles","value":null}"#, None).is_empty());
    assert!(super::roles_from_config("not json", None).is_empty());
}

#[test]
fn roles_from_config_leaves_out_roles_outside_the_chat_catalog() {
    let chat = super::parse_catalog(
        r#"{"models":[{"selector":"provider/a","name":"Alpha"},{"selector":"provider/model-v1:0","name":"Zero"}]}"#,
        &[],
    )
    .unwrap();
    let config = r#"{"value":{"default":"provider/a:medium","gone":"provider/gone","web":"web/searxng","worker":"provider/a:auto","zero":"provider/model-v1:0"}}"#;
    let selectors: Vec<String> = super::roles_from_config(config, Some(chat.as_slice()))
        .into_iter()
        .map(|role| role.selector)
        .collect();
    assert_eq!(selectors, ["@default", "@worker", "@zero"]);
    assert_eq!(super::roles_from_config(config, None).len(), 5);
}

#[test]
fn roles_carry_the_thinking_level_their_model_names() {
    // A role's level is what an unset execution effort runs at, so the pickers name it.
    let config = r#"{"value":{"plan":"provider/c","smol":"provider/b:medium","zero":"provider/model-v1:0"}}"#;
    let levels: Vec<(String, Option<String>)> = super::roles_from_config(config, None)
        .into_iter()
        .map(|role| (role.selector, role.level))
        .collect();
    assert_eq!(
        levels,
        [
            ("@plan".to_owned(), None),
            ("@smol".to_owned(), Some("medium".to_owned())),
            ("@zero".to_owned(), None)
        ]
    );
}

#[test]
fn string_list_from_config_parses_value_arrays() {
    let config = r#"{"key":"enabledModels","value":["provider/a","provider/b"],"type":"list","description":""}"#;
    assert_eq!(
        super::string_list_from_config(config).unwrap(),
        ["provider/a", "provider/b"]
    );
    assert!(
        super::string_list_from_config(r#"{"value":null}"#)
            .unwrap()
            .is_empty()
    );
    assert!(super::string_list_from_config("not json").is_none());
}

#[test]
fn execution_models_follow_cycle_order_and_name_missing_roles() {
    let models = super::roles_from_config(
        r#"{"key":"modelRoles","value":{"smol":"provider/b","default":"provider/a","plan":"provider/c"}}"#,
        None,
    );
    let cycle = ["smol", "default", "missing", "plan"].map(str::to_owned);
    let execution = super::execution_models(&models, &cycle);
    let entries: Vec<(&str, &str)> = execution
        .iter()
        .map(|model| (model.selector.as_str(), model.name.as_str()))
        .collect();
    assert_eq!(
        entries,
        [
            ("@smol", "smol role (provider/b)"),
            ("@default", "default role (provider/a)"),
            ("@missing", "missing role"),
            ("@plan", "plan role (provider/c)")
        ]
    );
}

#[test]
fn parse_catalog_keeps_only_enabled_selectors() {
    let catalog = r#"{"models":[
            {"selector":"provider/a","name":"Alpha"},
            {"selector":"provider/b","name":""},
            {"selector":"provider/c","name":"Gamma"}
        ]}"#;
    let enabled = vec!["provider/a".to_owned(), "provider/b".to_owned()];
    let models = super::parse_catalog(catalog, &enabled).unwrap();
    let entries: Vec<(&str, &str)> = models
        .iter()
        .map(|m| (m.selector.as_str(), m.name.as_str()))
        .collect();
    assert_eq!(
        entries,
        [("provider/a", "Alpha"), ("provider/b", "provider/b")]
    );
    assert_eq!(super::parse_catalog(catalog, &[]).unwrap().len(), 3);
    assert!(super::parse_catalog("not json", &enabled).is_none());
}

#[test]
fn parse_catalog_admits_rows_matched_by_enabled_globs() {
    let catalog = r#"{"models":[
            {"selector":"magpie/group/deepseek-v4.1-flash","id":"group/deepseek-v4.1-flash","name":"DeepSeek V4.1 Flash (magpie)"},
            {"selector":"openai/GPT-x","id":"GPT-x","name":"GPT X"},
            {"selector":"provider/a","id":"a","name":"Alpha"},
            {"selector":"other/b","id":"b","name":"Beta"}
        ]}"#;
    let enabled = ["magpie/**", "gpt-*:high", "provider/a:low"].map(str::to_owned);
    let models = super::parse_catalog(catalog, &enabled).unwrap();
    let entries: Vec<(&str, &str)> = models.iter().map(|model| (model.selector.as_str(), model.name.as_str())).collect();
    assert_eq!(
        entries,
        [
            ("magpie/group/deepseek-v4.1-flash", "DeepSeek V4.1 Flash (magpie)"),
            ("openai/GPT-x", "GPT X"),
            ("provider/a", "Alpha")
        ]
    );

    let path_component = ["magpie/*".to_owned()];
    assert!(super::parse_catalog(catalog, &path_component).unwrap().is_empty());
}

fn event_with_id(event_type: &str, source: &str, id: &str, data: serde_json::Value) -> CloudEvent {
    CloudEvent {
        specversion: "1.0".into(),
        id: id.into(),
        source: source.into(),
        r#type: event_type.into(),
        subject: None,
        time: None,
        priority: None,
        data,
    }
}

fn event(event_type: &str, source: &str, data: serde_json::Value) -> CloudEvent {
    event_with_id(event_type, source, "test-event", data)
}

fn test_plan_card(pane: &str) -> crate::events::Card {
    crate::events::Card {
        id: format!("plan-test-{}", pane.trim_start_matches('%')),
        kind: Kind::Plan,
        priority: 1,
        created_ms: crate::events::now_ms(),
        source: crate::events::Source {
            uri: format!("pane:{pane}"),
            label: pane.to_owned(),
            cwd: "/tmp".to_owned(),
            pane: Some(pane.to_owned()),
            ..crate::events::Source::default()
        },
        title: "Plan ready: test".to_owned(),
        star: crate::events::Star::default(),
        options: vec![
            crate::events::CardOption {
                label: "Approve".to_owned(),
                recommended: true,
                ..crate::events::CardOption::default()
            },
            crate::events::CardOption {
                label: "Refine".to_owned(),
                ..crate::events::CardOption::default()
            },
        ],
        allow_other: true,
        questions: Vec::new(),
        body: Some("Plan body".to_owned()),
        refs: Vec::new(),
        level: None,
        tool_call_id: None,
        record_only: false,
        gate: None,
        report_due: false,
        engine: None,
        status: None,
        checks: Vec::new(),
        files: Vec::new(),
    }
}

fn state_with(db: Db, launch: crate::cards::Launch) -> Arc<AppState> {
    Arc::new(AppState {
        db,
        bus: tokio::sync::broadcast::channel(32).0,
        tracker: Mutex::new(crate::cards::Tracker::default()),
        ompsdk: Mutex::default(),
        launch,
        allowed_hosts: Vec::new(),
        pinned_models: Vec::new(),
    })
}

fn state(db: Db, launch_session: Option<&str>) -> Arc<AppState> {
    state_with(
        db,
        crate::cards::Launch {
            session: launch_session.map(str::to_owned),
            ..crate::cards::Launch::default()
        },
    )
}

fn pending_report(id: &str, checks: &[&str]) -> crate::events::Card {
    crate::events::Card {
        id: id.to_owned(),
        kind: crate::events::Kind::Info,
        priority: 1,
        created_ms: 1_000,
        source: crate::events::Source {
            uri: "urn:test:remind".to_owned(),
            label: "remind".to_owned(),
            ..crate::events::Source::default()
        },
        title: "Shipped".to_owned(),
        star: crate::events::Star::default(),
        options: vec![crate::events::CardOption {
            label: "Acknowledge".to_owned(),
            recommended: true,
            ..crate::events::CardOption::default()
        }],
        allow_other: false,
        questions: Vec::new(),
        body: Some("R: Shipped.".to_owned()),
        refs: Vec::new(),
        level: Some("info".to_owned()),
        tool_call_id: None,
        record_only: false,
        gate: None,
        report_due: false,
        engine: None,
        status: Some(crate::events::CardStatus::CompletePendingVerification),
        checks: checks.iter().map(|check| (*check).to_owned()).collect(),
        files: Vec::new(),
    }
}

#[tokio::test]
async fn remind_keeps_the_report_queued_with_one_reminder_per_check() {
    let directory = TestDir::new("triage-remind");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let report = pending_report("done:%1:remind", &["Smoke test", "Mirror sync"]);
    db.insert_card(&report).unwrap();
    let state = state(db, None);
    let now = crate::events::now_ms();

    let response = super::remind(
        axum::extract::State(state.clone()),
        axum::extract::Path("done:%1:remind".to_owned()),
        axum::Json(super::RemindRequest { check: Some(0), minutes: 60 }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);

    let queued = state.db.queue(now).unwrap();
    assert!(queued.iter().any(|card| card.id == "done:%1:remind"), "the report stays queued");
    let deferred = state.db.deferred(now).unwrap();
    assert!(
        deferred.iter().any(|(id, _)| id == "reminder:done:%1:remind:0"),
        "the reminder waits in deferred"
    );

    let response = super::remind(
        axum::extract::State(state.clone()),
        axum::extract::Path("done:%1:remind".to_owned()),
        axum::Json(super::RemindRequest { check: Some(0), minutes: 120 }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let deferred = state.db.deferred(now).unwrap();
    assert_eq!(
        deferred.iter().filter(|(id, _)| id == "reminder:done:%1:remind:0").count(),
        1,
        "one reminder per check"
    );

    let response = super::remind(
        axum::extract::State(state.clone()),
        axum::extract::Path("done:%1:remind".to_owned()),
        axum::Json(super::RemindRequest { check: None, minutes: 60 }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let deferred = state.db.deferred(now).unwrap();
    let ids: Vec<&str> = deferred.iter().map(|(id, _)| id.as_str()).collect();
    assert!(ids.contains(&"reminder:done:%1:remind:0"), "check 0 reminded");
    assert!(ids.contains(&"reminder:done:%1:remind:1"), "check 1 reminded");
}

#[tokio::test]
async fn remind_refuses_bad_input_with_contract_errors() {
    let directory = TestDir::new("triage-remind-errors");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    db.insert_card(&pending_report("done:%2:checks", &["Smoke test"])).unwrap();
    db.insert_card(&pending_report("done:%2:none", &[])).unwrap();
    let state = state(db, None);
    let call = |id: &str, check: Option<usize>, minutes: i64| {
        super::remind(
            axum::extract::State(state.clone()),
            axum::extract::Path(id.to_owned()),
            axum::Json(super::RemindRequest { check, minutes }),
        )
    };
    assert_eq!(call("done:%2:checks", None, 0).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(call("done:%2:checks", None, 525_601).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(call("done:%2:checks", Some(5), 60).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(call("done:%2:none", None, 60).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(call("done:%2:missing", None, 60).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(call("done:%2:checks", None, 60).await.status(), StatusCode::OK);
    let swipe = crate::events::Swipe {
        card: "done:%2:checks".to_owned(),
        action: "done".to_owned(),
        option: None,
        text: None,
        note: None,
        draft: None,
        until_ms: None,
        reason: None,
        at_ms: crate::events::now_ms(),
    };
    state.db.swipe(&swipe).unwrap();
    assert_eq!(call("done:%2:checks", None, 60).await.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn a_card_file_is_read_only_and_locked_down() {
    let directory = TestDir::new("triage-card-file");
    let path = |name: &str| directory.0.join(name);
    std::fs::write(path("lead \"s\".csv"), "name\nAnn\n").unwrap();
    std::fs::write(path("page.html"), "<script>1</script>").unwrap();
    std::fs::write(path("quote.pdf"), "%PDF-1.7\n").unwrap();
    std::fs::write(path("gone.txt"), "gone").unwrap();
    let mut card = pending_report("done:files", &[]);
    card.files = ["lead \"s\".csv", "page.html", "quote.pdf", "gone.txt"]
        .iter()
        .map(|name| path(name).display().to_string())
        .collect();
    let db = Db::open(&path("triage.sqlite")).unwrap();
    db.insert_card(&card).unwrap();
    std::fs::remove_file(path("gone.txt")).unwrap();
    let state = state(db, None);
    let get = |id: &str, index: usize| {
        super::card_file(axum::extract::State(state.clone()), axum::extract::Path((id.to_owned(), index)))
    };
    let header = |response: &axum::response::Response, name: &str| {
        response.headers().get(name).map(|value| value.to_str().unwrap().to_owned())
    };

    let csv = get("done:files", 0).await;
    assert_eq!(csv.status(), StatusCode::OK);
    for (name, value) in [
        ("content-type", "text/csv; charset=utf-8"),
        ("x-content-type-options", "nosniff"),
        ("cache-control", "no-store"),
        ("cross-origin-resource-policy", "same-origin"),
        ("referrer-policy", "no-referrer"),
        ("x-frame-options", "SAMEORIGIN"),
        ("content-disposition", "inline; filename=\"lead _s_.csv\""),
        ("content-security-policy", "default-src 'none'; sandbox"),
    ] {
        assert_eq!(header(&csv, name).as_deref(), Some(value), "{name}");
    }
    assert!(header(&csv, "x-triage-modified").unwrap().parse::<i64>().unwrap() > 0);
    assert_eq!(axum::body::to_bytes(csv.into_body(), usize::MAX).await.unwrap(), "name\nAnn\n");

    let page = get("done:files", 1).await;
    assert_eq!(header(&page, "content-type").as_deref(), Some("text/plain; charset=utf-8"));
    assert_eq!(header(&page, "content-security-policy").as_deref(), Some("default-src 'none'; sandbox"));

    let pdf = get("done:files", 2).await;
    assert_eq!(header(&pdf, "content-type").as_deref(), Some("application/pdf"));
    assert_eq!(header(&pdf, "content-security-policy"), None, "a browser's PDF viewer draws nothing under a sandbox");

    for (id, index) in [("done:files", 3), ("done:files", 9), ("done:unknown", 0)] {
        assert_eq!(get(id, index).await.status(), StatusCode::NOT_FOUND, "{id} {index}");
    }
}

struct TestDir(PathBuf);

impl TestDir {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn run_with_fake_tmux_child(test_name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    if std::env::var_os("TRIAGE_BUGHUNT_1792294661_FAKE_TMUX_CHILD").is_some() {
        return false;
    }
    let directory = TestDir::new("triage-fake-tmux");
    let bin = directory.0.join("bin");
    let home = directory.0.join("home");
    let config = directory.0.join("xdg-config");
    let data = directory.0.join("xdg-data");
    let cache = directory.0.join("xdg-cache");
    let state_dir = directory.0.join("xdg-state");
    for path in [&bin, &home, &config, &data, &cache, &state_dir] {
        std::fs::create_dir_all(path).unwrap();
    }
    let tmux = bin.join("tmux");
    std::fs::write(
            &tmux,
            "#!/bin/sh\nprintf '%s\\n' \"$1\" >> \"$TRIAGE_BUGHUNT_1792294661_TMUX_LOG\"\nprintf '%s\\n' \"$*\" >> \"$TRIAGE_BUGHUNT_1792294661_TMUX_LOG.args\"\nif [ \"$1\" = \"list-panes\" ]; then\n  arrivals=\"$TRIAGE_BUGHUNT_1792294661_TMUX_LOG.arrivals\"\n  release=\"$TRIAGE_BUGHUNT_1792294661_TMUX_LOG.release\"\n  # Hold only the first list-panes call, so the first answer blocks inside its card's answer lock.\n  if [ -p \"$arrivals\" ] && [ -p \"$release\" ]; then\n    counter=\"$TRIAGE_BUGHUNT_1792294661_TMUX_LOG.gate\"\n    seen=0\n    if [ -f \"$counter\" ]; then IFS= read -r seen < \"$counter\"; fi\n    seen=$((seen + 1))\n    printf '%s\\n' \"$seen\" > \"$counter\"\n    if [ \"$seen\" = 1 ]; then\n      printf x > \"$arrivals\"\n      IFS= read -r _ < \"$release\"\n    fi\n  fi\n  exit 0\nfi\nif [ \"$1\" = \"new-window\" ]; then printf '%%42\\n'; exit 0; fi\nexit 0\n",
        )
        .unwrap();
    let mut permissions = std::fs::metadata(&tmux).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&tmux, permissions).unwrap();
    let log = directory.0.join("tmux.log");
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture"])
        .env("TRIAGE_BUGHUNT_1792294661_FAKE_TMUX_CHILD", "1")
        .env("TRIAGE_BUGHUNT_1792294661_TMUX_LOG", &log)
        .env("TMPDIR", &directory.0)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &config)
        .env("XDG_DATA_HOME", &data)
        .env("XDG_CACHE_HOME", &cache)
        .env("XDG_STATE_HOME", &state_dir)
        .env("PATH", &bin)
        .env_remove("TMUX")
        .output()
        .unwrap();
    let transcript = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{transcript}");
    assert!(
        transcript.contains("1 passed"),
        "child ran no test: {transcript}"
    );
    true
}

#[cfg(unix)]
#[tokio::test]
async fn new_session_prefers_request_then_daemon_launch_settings() {
    if run_with_fake_tmux_child(
        "server::tests::new_session_prefers_request_then_daemon_launch_settings",
    ) {
        return;
    }
    let directory = TestDir::new("triage-new-session-target");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let daemon_state = state_with(
        db,
        crate::cards::Launch {
            session: Some("daemon-default".to_owned()),
            model: Some("provider/daemon-model".to_owned()),
            thinking: Some("low".to_owned()),
            ..crate::cards::Launch::default()
        },
    );
    let mut args = std::env::var_os("TRIAGE_BUGHUNT_1792294661_TMUX_LOG").unwrap();
    args.push(".args");
    let last_launch = || {
        std::fs::read_to_string(&args)
            .unwrap()
            .lines()
            .rfind(|line| line.starts_with("new-window"))
            .unwrap()
            .to_owned()
    };
    let request = super::SessionRequest {
        prompt: "Reply pong.".to_owned(),
        cwd: Some("/tmp".to_owned()),
        session: None,
        model: None,
        thinking: None,
        mode: Some("goal".to_owned()),
        note: None,
        executor: None,
        executor_thinking: None,
        engine: None,
        image: None,
        request_id: None,
    };
    let response = super::start_session(
        axum::extract::State(daemon_state.clone()),
        axum::Json(request),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let launch = last_launch();
    assert!(launch.contains("-t daemon-default:") && launch.contains("--model=provider/daemon-model --plan=provider/daemon-model:low --thinking=low --goal 'Reply pong."), "{launch}");

    let request = super::SessionRequest {
        prompt: "Reply pong.".to_owned(),
        cwd: Some("/tmp".to_owned()),
        session: Some("bill".to_owned()),
        model: Some("provider/chosen".to_owned()),
        thinking: Some("high".to_owned()),
        mode: Some("goal".to_owned()),
        note: None,
        executor: None,
        executor_thinking: None,
        engine: None,
        image: None,
        request_id: None,
    };
    let response =
        super::start_session(axum::extract::State(daemon_state.clone()), axum::Json(request)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        daemon_state.db.top_models("omp", crate::events::now_ms()).unwrap(),
        ["provider/chosen"],
        "a launch counts the model its request names and never the daemon's own"
    );
    let launch = last_launch();
    assert!(
        launch.contains("-t bill:")
            && launch.contains(
                "--model=provider/chosen --plan=provider/chosen:high --thinking=high --goal 'Reply pong."
            ),
        "{launch}"
    );
    let second_db = Db::open(&directory.0.join("second.sqlite")).unwrap();
    let bare = state(second_db, None);
    let request = super::SessionRequest {
        prompt: "Reply pong.".to_owned(),
        cwd: Some("/tmp".to_owned()),
        session: None,
        model: None,
        thinking: None,
        mode: Some("goal".to_owned()),
        note: None,
        executor: None,
        executor_thinking: None,
        engine: None,
        image: None,
        request_id: None,
    };
    let response = super::start_session(axum::extract::State(bare), axum::Json(request)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let launch = last_launch();
    assert!(
        launch.contains("-t triage:") && launch.contains(" omp --goal 'Reply pong."),
        "{launch}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn retried_start_with_one_request_id_launches_once() {
    if run_with_fake_tmux_child("server::tests::retried_start_with_one_request_id_launches_once") {
        return;
    }
    let directory = TestDir::new("triage-request-id");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let mut args = std::env::var_os("TRIAGE_BUGHUNT_1792294661_TMUX_LOG").unwrap();
    args.push(".args");
    let launches = || {
        std::fs::read_to_string(&args)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.starts_with("new-window"))
            .count()
    };
    let before = launches();
    let state = state(db, None);
    let request = || super::SessionRequest {
        prompt: "Reply pong.".to_owned(),
        cwd: Some("/tmp".to_owned()),
        session: None,
        model: None,
        thinking: None,
        mode: Some("goal".to_owned()),
        note: None,
        executor: None,
        executor_thinking: None,
        engine: None,
        image: None,
        request_id: Some("retry-1".to_owned()),
    };
    let first = super::start_session(axum::extract::State(state.clone()), axum::Json(request())).await;
    let second = super::start_session(axum::extract::State(state), axum::Json(request())).await;
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(second.status(), StatusCode::OK);
    assert_eq!(launches() - before, 1, "one request id launches one session");
}

#[cfg(unix)]
#[tokio::test]
async fn new_session_plan_mode_launches_with_config_overlay() {
    if run_with_fake_tmux_child("server::tests::new_session_plan_mode_launches_with_config_overlay")
    {
        return;
    }
    let directory = TestDir::new("triage-session-plan");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let state = state(db, None);
    let defaulted: super::SessionRequest =
        serde_json::from_value(serde_json::json!({"prompt": "Default plan"})).unwrap();
    assert_eq!(defaulted.mode, None);
    let request = super::SessionRequest {
        prompt: "Prepare a plan.".to_owned(),
        cwd: Some("/tmp".to_owned()),
        session: Some("bill".to_owned()),
        model: None,
        thinking: None,
        mode: Some("plan".to_owned()),
        note: None,
        executor: None,
        executor_thinking: None,
        engine: None,
        image: None,
        request_id: None,
    };
    let response = super::start_session(axum::extract::State(state), axum::Json(request)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut args = std::env::var_os("TRIAGE_BUGHUNT_1792294661_TMUX_LOG").unwrap();
    args.push(".args");
    let launch = std::fs::read_to_string(&args)
        .unwrap()
        .lines()
        .find(|line| line.starts_with("new-window"))
        .unwrap()
        .to_owned();
    let overlay = std::fs::read_dir(directory.0.join("briefs"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("plan-mode-")
        })
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&overlay).unwrap(),
        "plan:\n  defaultOnStartup: true\n"
    );
    let brief = std::fs::read_dir(directory.0.join("briefs"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("triage-brief-")
        })
        .unwrap();
    assert!(
        launch.contains(&format!(
            "--config '{}' 'Prepare a plan.' @'{}'",
            overlay.display(),
            brief.display()
        )),
        "{launch}"
    );
}


// An Org heading or a mail thread sent from Emacs opens Triage Dispatch. A request with a note
// dispatches its prompt as context in the mode and task it names.
#[cfg(unix)]
#[tokio::test]
async fn new_session_with_a_note_dispatches_its_prompt_as_context() {
    if run_with_fake_tmux_child(
        "server::tests::new_session_with_a_note_dispatches_its_prompt_as_context",
    ) {
        return;
    }
    let directory = TestDir::new("triage-session-context");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let state = state(db, None);
    let refused = serde_json::json!({"prompt": "Email: Pong", "note": "", "mode": "act"});
    let request = serde_json::from_value(refused).unwrap();
        let response =
            super::start_session(axum::extract::State(state.clone()), axum::Json(request)).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"], "unknown mode");
    let request = serde_json::from_value(serde_json::json!({
        "prompt": "Email: Pong\n\nCURRENT THREAD\nPing?",
        "cwd": "/tmp",
        "note": "Draft a reply.",
        "mode": "goal",
    }))
    .unwrap();
    let response = super::start_session(axum::extract::State(state), axum::Json(request)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let brief = std::fs::read_dir(directory.0.join("briefs"))
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .next()
        .unwrap();
    // The direction text, copied here because cards keeps it private.
    const DIRECTION: &str = "Do everything reasonably and think hard. Think ponytail: the smallest change that fully solves the task, with smart, efficient, effective and clean decisions.\n\nIf this is a bug, investigate and fix the root cause permanently and generically, not just this one problem. Make sure you don't break anything and that this type of problem does not occur again.";
    assert!(
        brief.starts_with("# Goal: Email: Pong\n\n## Context\nEmail: Pong\n")
            && brief.contains(&format!("{DIRECTION}\n\nDraft a reply.\n"))
            && brief.contains("Take the whole action this brief calls for"),
        "{brief}"
    );
}

// Emacs sends `default-directory`, which it keeps as `~/`.
#[cfg(unix)]
#[tokio::test]
async fn new_session_expands_a_tilde_directory_and_refuses_a_relative_one() {
    if run_with_fake_tmux_child(
        "server::tests::new_session_expands_a_tilde_directory_and_refuses_a_relative_one",
    ) {
        return;
    }
    let directory = TestDir::new("triage-session-tilde");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let state = state(db, None);
    let request = serde_json::from_value(serde_json::json!({
        "prompt": "Email: Pong\n\nCURRENT THREAD\nPing?",
        "cwd": "~/",
        "note": "Draft a reply.",
    }))
    .unwrap();
    let response =
        super::start_session(axum::extract::State(state.clone()), axum::Json(request)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut args = std::env::var_os("TRIAGE_BUGHUNT_1792294661_TMUX_LOG").unwrap();
    args.push(".args");
    let launch = std::fs::read_to_string(&args)
        .unwrap()
        .lines()
        .rfind(|line| line.starts_with("new-window"))
        .unwrap()
        .to_owned();
    let home = std::env::var("HOME").unwrap();
    assert!(launch.contains(&format!(" -c {home} -P ")), "{launch}");

    let request =
        serde_json::from_value(serde_json::json!({"prompt": "Reply pong.", "cwd": "notes"}))
            .unwrap();
    let response = super::start_session(axum::extract::State(state), axum::Json(request)).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["error"], "working directory must be absolute: notes");
}

#[cfg(unix)]
#[tokio::test]
async fn new_plan_session_keeps_daemon_default_model_in_plan_mode() {
    if run_with_fake_tmux_child(
        "server::tests::new_plan_session_keeps_daemon_default_model_in_plan_mode",
    ) {
        return;
    }
    let directory = TestDir::new("triage-plan-session-model");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let state = state_with(
        db,
        crate::cards::Launch {
            session: Some("daemon-default".to_owned()),
            model: Some("provider/daemon-model".to_owned()),
            thinking: Some("max".to_owned()),
            ..crate::cards::Launch::default()
        },
    );
    // The New session sheet leaves model and thinking blank, so the daemon defaults apply.
    let request = super::SessionRequest {
        prompt: "Prepare a plan.".to_owned(),
        cwd: Some("/tmp".to_owned()),
        session: None,
        model: None,
        thinking: None,
        mode: Some("plan".to_owned()),
        note: None,
        executor: None,
        executor_thinking: None,
        engine: None,
        image: None,
        request_id: None,
    };
    let response = super::start_session(axum::extract::State(state), axum::Json(request)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut args = std::env::var_os("TRIAGE_BUGHUNT_1792294661_TMUX_LOG").unwrap();
    args.push(".args");
    let launch = std::fs::read_to_string(&args)
        .unwrap()
        .lines()
        .find(|line| line.starts_with("new-window"))
        .unwrap()
        .to_owned();
    // Without --plan, omp's plan mode moves the session onto its own plan role model.
    assert!(
        launch.contains(
            " --model=provider/daemon-model --plan=provider/daemon-model:max --thinking=max 'Prepare a plan.' @'",
        ),
        "{launch}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn new_session_plan_into_applies_effort_to_default_execution_model() {
    if run_with_fake_tmux_child(
        "server::tests::new_session_plan_into_applies_effort_to_default_execution_model",
    ) {
        return;
    }
    let directory = TestDir::new("triage-session-plan-into");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let state = state_with(
        db,
        crate::cards::Launch {
            session: Some("daemon-default".to_owned()),
            model: Some("provider/daemon-model".to_owned()),
            thinking: Some("low".to_owned()),
            ..crate::cards::Launch::default()
        },
    );
    let request = super::SessionRequest {
        prompt: "Prepare a plan.".to_owned(),
        cwd: Some("/tmp".to_owned()),
        session: None,
        model: None,
        thinking: None,
        mode: Some("plan-into".to_owned()),
        note: None,
        executor: None,
        executor_thinking: Some("medium".to_owned()),
        engine: None,
        image: None,
        request_id: None,
    };
    let response = super::start_session(axum::extract::State(state), axum::Json(request)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut args = std::env::var_os("TRIAGE_BUGHUNT_1792294661_TMUX_LOG").unwrap();
    args.push(".args");
    let launch = std::fs::read_to_string(&args)
        .unwrap()
        .lines()
        .find(|line| line.starts_with("new-window"))
        .unwrap()
        .to_owned();
    assert!(
        launch.contains(
            " --model=provider/daemon-model --plan=provider/daemon-model:low --thinking=low --plan-yolo --plan-yolo-into=@smol:medium 'Prepare a plan.' @'"
        ),
            "{launch}"
        );
    assert!(!launch.contains("--config"), "{launch}");
    assert!(!launch.contains("--goal"), "{launch}");
}

#[cfg(unix)]
#[test]
fn an_answer_request_takes_an_image_beside_its_answer() {
    let request: super::AnswerRequest = serde_json::from_str(
        r#"{"option":1,"note":"look","image":{"media_type":"image/png","data":"abc"}}"#,
    )
    .unwrap();
    assert_eq!(request.answer.option, Some(1));
    assert_eq!(request.answer.note.as_deref(), Some("look"));
    let image = request.image.unwrap();
    assert_eq!(image.media_type, "image/png");
    assert_eq!(image.data, "abc");
}

/// Both clients' tests pin the image object they send to this fixture.
#[test]
fn a_session_request_takes_the_image_object_the_clients_send() {
    let image = include_str!("../../tests/fixtures/image_request.json").trim();
    let request: super::SessionRequest =
        serde_json::from_str(&format!(r#"{{"prompt":"look","image":{image}}}"#)).unwrap();
    let image = request.image.unwrap();
    assert_eq!(image.media_type, "image/png");
    assert_eq!(image.data, "iVBORw0KGgo=");
}

/// The share sheet shortcut posts one of two bodies. Each must parse as a session request and
/// carry a note, so the shared item arrives as context for the user's direction.
#[test]
fn the_share_shortcut_posts_session_requests_the_daemon_accepts() {
    let shortcut: serde_json::Value =
        serde_json::from_str(include_str!("../../shortcuts/send-to-triage.json")).unwrap();
    let posts: Vec<&serde_json::Value> = shortcut["WFWorkflowActions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|action| action["WFWorkflowActionIdentifier"] == "is.workflow.actions.downloadurl")
        .collect();
    assert_eq!(posts.len(), 2);
    let mut images = 0;
    for action in posts {
        let post = &action["WFWorkflowActionParameters"];
        assert_eq!(post["WFHTTPMethod"], "POST");
        assert_eq!(post["WFHTTPBodyType"], "JSON");
        assert_eq!(post["WFURL"]["Value"]["string"], "\u{fffc}/v1/sessions");
        let request: super::SessionRequest =
            serde_json::from_value(shortcut_dictionary(&post["WFJSONValues"])).unwrap();
        assert!(!request.prompt.trim().is_empty());
        assert!(request.note.is_some());
        if let Some(image) = request.image {
            assert_eq!(image.media_type, "image/jpeg");
            images += 1;
        }
    }
    assert_eq!(images, 1);
}

/// Shortcuts answers Get Images for shared text with a rendered page. The image request must run
/// only when the shared item's own type matches the type of the image Get Images returned.
#[test]
fn the_share_shortcut_sends_an_image_only_when_the_shared_item_is_an_image() {
    let shortcut: serde_json::Value =
        serde_json::from_str(include_str!("../../shortcuts/send-to-triage.json")).unwrap();
    let actions = shortcut["WFWorkflowActions"].as_array().unwrap();
    let id = |action: &serde_json::Value| {
        action["WFWorkflowActionIdentifier"].as_str().unwrap().to_owned()
    };
    let parameters =
        |action: &serde_json::Value| action["WFWorkflowActionParameters"].clone();
    let by_uuid = |uuid: &serde_json::Value| {
        actions
            .iter()
            .find(|action| parameters(action)["UUID"] == *uuid)
            .unwrap()
    };
    let image_post = actions
        .iter()
        .position(|action| {
            id(action) == "is.workflow.actions.downloadurl"
                && shortcut_dictionary(&parameters(action)["WFJSONValues"])
                    .get("image")
                    .is_some()
        })
        .unwrap();
    let gate = actions[..image_post]
        .iter()
        .rev()
        .find(|action| {
            id(action) == "is.workflow.actions.conditional"
                && parameters(action)["WFControlFlowMode"] == 0
        })
        .map(parameters)
        .unwrap();
    assert_eq!(gate["WFCondition"], 4, "the gate compares two values");
    let shared_type = by_uuid(&gate["WFInput"]["Variable"]["Value"]["OutputUUID"]);
    assert_eq!(id(shared_type), "is.workflow.actions.getitemtype");
    assert_eq!(
        parameters(shared_type)["WFInput"]["Value"]["Type"],
        "ExtensionInput"
    );
    let image_type = by_uuid(
        &gate["WFConditionalActionString"]["Value"]["attachmentsByRange"]["{0, 1}"]["OutputUUID"],
    );
    assert_eq!(id(image_type), "is.workflow.actions.getitemtype");
    let image = by_uuid(&parameters(image_type)["WFInput"]["Value"]["OutputUUID"]);
    let images = by_uuid(&parameters(image)["WFInput"]["Value"]["OutputUUID"]);
    assert_eq!(id(images), "is.workflow.actions.detect.images");
}

/// The JSON a Shortcuts dictionary sends. Each variable becomes `x`.
fn shortcut_dictionary(dictionary: &serde_json::Value) -> serde_json::Value {
    dictionary["Value"]["WFDictionaryFieldValueItems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let key = item["WFKey"]["Value"]["string"].as_str().unwrap().to_owned();
            let value: serde_json::Value = match item["WFItemType"].as_u64() {
                Some(0) => item["WFValue"]["Value"]["string"]
                    .as_str()
                    .unwrap()
                    .replace('\u{fffc}', "x")
                    .into(),
                Some(1) => shortcut_dictionary(&item["WFValue"]["Value"]),
                other => panic!("unexpected dictionary item type {other:?}"),
            };
            (key, value)
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

#[tokio::test]
async fn models_offer_dsh_its_catalog_with_efforts_and_goal_defaults() {
    let directory = TestDir::new("triage-models-dsh");
    std::fs::write(
        directory.0.join("models.patch.json"),
        r#"[{"id":"llm-pi-ai","config":{"providers":{"other":{"models":[{"id":"group/planner-ok","name":"Planner","reasoningEfforts":{"low":"low","xhigh":"xhigh"}}]},"magpie":{"models":[{"id":"group/deepseek-v4.1-flash","name":"DeepSeek","reasoningEfforts":{"low":"low","high":"high"}}]}}}}]"#,
    )
    .unwrap();
    let daemon_state = state_with(
        Db::open(&directory.0.join("triage.sqlite")).unwrap(),
        crate::cards::Launch { dsh_route_dir: Some(directory.0.clone()), ..crate::cards::Launch::default() },
    );
    let response = super::models(
        axum::extract::State(daemon_state),
        axum::extract::Query(super::ModelsQuery { engine: Some("dsh".to_owned()) }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["engine"], "dsh");
    let row = |selector: &str| {
        json["models"].as_array().unwrap().iter().find(|entry| entry["selector"] == selector).cloned().unwrap()
    };
    assert_eq!(row("other/group/planner-ok")["efforts"], serde_json::json!(["low", "xhigh"]));
    assert_eq!(row(crate::cards::DSH_ROUTE)["name"], "DeepSeek");
    assert_eq!(json["thinking"], serde_json::json!(["high", "low", "xhigh"]));
    assert_eq!(json["default_mode"], "plan-into");
    assert_eq!(json["default"], crate::cards::DSH_ROUTE);
    assert_eq!(json["default_thinking"], crate::cards::PLANNER_EFFORT);
    assert_eq!(json["goal_default"], crate::cards::DSH_ROUTE);
    assert_eq!(json["goal_default_thinking"], crate::cards::EXECUTION_EFFORT);
    assert_eq!(json["default_executor_thinking"], crate::cards::EXECUTION_EFFORT);
}

#[tokio::test]
async fn models_take_a_dsh_daemon_flag_only_when_the_catalog_lists_it() {
    let directory = TestDir::new("triage-models-dsh-flags");
    std::fs::write(
        directory.0.join("models.patch.json"),
        r#"[{"id":"llm-pi-ai","config":{"providers":{"other":{"models":[{"id":"group/planner-ok","name":"Planner","reasoningEfforts":{"low":"low","xhigh":"xhigh"}}]},"magpie":{"models":[{"id":"group/deepseek-v4.1-flash","name":"DeepSeek","reasoningEfforts":{"low":"low","high":"high"}}]}}}}]"#,
    )
    .unwrap();
    let launch = crate::cards::Launch {
        dsh_route_dir: Some(directory.0.clone()),
        model: Some("other/group/planner-ok".to_owned()),
        thinking: Some("low".to_owned()),
        executor: Some("@execution".to_owned()),
        ..crate::cards::Launch::default()
    };
    let response = super::models(
        axum::extract::State(state_with(Db::open(&directory.0.join("triage.sqlite")).unwrap(), launch)),
        axum::extract::Query(super::ModelsQuery { engine: Some("dsh".to_owned()) }),
    )
    .await;
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["default"], "other/group/planner-ok");
    assert_eq!(json["default_thinking"], "low");
    assert_eq!(json["default_executor"], crate::cards::DSH_ROUTE, "an omp role is not a dsh row");
    assert_eq!(json["default_executor_thinking"], "low", "the flag applies to the executor row too, which lists it");
}

#[tokio::test]
async fn models_name_the_most_used_models_the_catalog_still_lists() {
    let directory = TestDir::new("triage-models-top");
    std::fs::write(
        directory.0.join("models.patch.json"),
        r#"[{"id":"llm-pi-ai","config":{"providers":{"other":{"models":[{"id":"group/planner-ok","name":"Planner","reasoningEfforts":{"low":"low","xhigh":"xhigh"}}]},"magpie":{"models":[{"id":"group/deepseek-v4.1-flash","name":"DeepSeek","reasoningEfforts":{"low":"low","high":"high"}}]}}}}]"#,
    )
    .unwrap();
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let now = crate::events::now_ms();
    for selector in [
        crate::cards::DSH_ROUTE,
        crate::cards::DSH_ROUTE,
        "other/group/planner-ok",
        "magpie-gone/group/gone",
    ] {
        db.record_model_use("dsh", selector, now).unwrap();
    }
    db.record_model_use("omp", "@opus", now).unwrap();
    let launch = crate::cards::Launch { dsh_route_dir: Some(directory.0.clone()), ..crate::cards::Launch::default() };
    let response = super::models(
        axum::extract::State(state_with(db, launch)),
        axum::extract::Query(super::ModelsQuery { engine: Some("dsh".to_owned()) }),
    )
    .await;
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json["top"],
        serde_json::json!([crate::cards::DSH_ROUTE, "other/group/planner-ok"]),
        "use ranks the default like any model, a dropped model has no button and another engine's models stay out"
    );
}

#[tokio::test]
async fn models_put_the_pinned_models_first_then_the_most_used_up_to_four() {
    let directory = TestDir::new("triage-models-pinned");
    std::fs::write(
        directory.0.join("models.patch.json"),
        r#"[{"id":"llm-pi-ai","config":{"providers":{"other":{"models":[{"id":"group/planner-ok","name":"Planner ok","reasoningEfforts":{"xhigh":"xhigh"}},{"id":"group/planner-top","name":"Planner top","reasoningEfforts":{"xhigh":"xhigh"}},{"id":"group/opus","name":"Opus","reasoningEfforts":{"xhigh":"xhigh"}},{"id":"group/sonnet","name":"Sonnet","reasoningEfforts":{"xhigh":"xhigh"}}]},"magpie":{"models":[{"id":"group/deepseek-v4.1-flash","name":"DeepSeek","reasoningEfforts":{"high":"high"}}]}}}}]"#,
    )
    .unwrap();
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let now = crate::events::now_ms();
    // The default route ties Opus on count and loses on recency.
    for (selector, at) in [
        ("other/group/sonnet", now),
        ("other/group/sonnet", now),
        ("other/group/planner-top", now),
        (crate::cards::DSH_ROUTE, now - 1_000),
        ("other/group/opus", now),
    ] {
        db.record_model_use("dsh", selector, at).unwrap();
    }
    let launch = crate::cards::Launch { dsh_route_dir: Some(directory.0.clone()), ..crate::cards::Launch::default() };
    let state = Arc::new(AppState {
        pinned_models: vec![
            "other/group/planner-top".to_owned(),
            "other/group/planner-ok".to_owned(),
            "magpie/group/planner-top".to_owned(),
        ],
        ..Arc::into_inner(state_with(db, launch)).unwrap()
    });
    let response = super::models(
        axum::extract::State(state),
        axum::extract::Query(super::ModelsQuery { engine: Some("dsh".to_owned()) }),
    )
    .await;
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        json["top"],
        serde_json::json!([
            "other/group/planner-top",
            "other/group/planner-ok",
            "other/group/sonnet",
            "other/group/opus",
        ]),
        "pins this catalog lists lead in flag order, the default included, then use fills to four"
    );
}

#[tokio::test]
async fn omp_models_leave_out_a_dsh_daemon_executor() {
    let launch = crate::cards::Launch {
        engine: crate::cards::Engine::Dsh,
        executor: Some(crate::cards::DSH_ROUTE.to_owned()),
        ..crate::cards::Launch::default()
    };
    let response = super::models(
        axum::extract::State(state_with(Db::open(Path::new(":memory:")).unwrap(), launch)),
        axum::extract::Query(super::ModelsQuery { engine: Some("omp".to_owned()) }),
    )
    .await;
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json["default_executor"].is_null(), "a dsh route is not an omp selector");
    assert_eq!(json["top"], serde_json::json!([]));
}

#[tokio::test]
async fn models_refuse_dsh_without_a_route_dir() {
    let directory = TestDir::new("triage-models-dsh-none");
    let daemon_state = state(Db::open(&directory.0.join("triage.sqlite")).unwrap(), None);
    let response = super::models(
        axum::extract::State(daemon_state),
        axum::extract::Query(super::ModelsQuery { engine: Some("dsh".to_owned()) }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn new_session_stores_an_image_and_hands_it_to_omp() {
    if run_with_fake_tmux_child("server::tests::new_session_stores_an_image_and_hands_it_to_omp") {
        return;
    }
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    use base64::Engine;
    let directory = TestDir::new("triage-session-image");
    let daemon_state = state(Db::open(&directory.0.join("triage.sqlite")).unwrap(), None);
    let request = super::SessionRequest {
        prompt: "Describe this.".to_owned(),
        cwd: Some("/tmp".to_owned()),
        session: None,
        engine: None,
        model: None,
        thinking: None,
        mode: Some("goal".to_owned()),
        note: None,
        executor: None,
        executor_thinking: None,
        image: Some(super::ImageRequest {
            media_type: "image/png".to_owned(),
            data: base64::engine::general_purpose::STANDARD.encode(PNG),
        }),
        request_id: None,
    };
    let response =
        super::start_session(axum::extract::State(daemon_state), axum::Json(request)).await;
    assert_eq!(response.status(), StatusCode::OK);

    let uploads = std::fs::read_dir(directory.0.join("uploads"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(uploads.len(), 1);
    assert_eq!(std::fs::read(&uploads[0]).unwrap(), PNG);
    let mut args = std::env::var_os("TRIAGE_BUGHUNT_1792294661_TMUX_LOG").unwrap();
    args.push(".args");
    let launch = std::fs::read_to_string(&args).unwrap();
    assert!(
        launch.lines().any(|line| line.starts_with("new-window")),
        "{launch}"
    );
    assert!(
        launch.contains(&format!("@{}", uploads[0].display())),
        "{launch}"
    );

    let bad = super::SessionRequest {
        prompt: "Describe this.".to_owned(),
        cwd: Some("/tmp".to_owned()),
        session: None,
        engine: None,
        model: None,
        thinking: None,
        mode: Some("goal".to_owned()),
        note: None,
        executor: None,
        executor_thinking: None,
        image: Some(super::ImageRequest {
            media_type: "image/png".to_owned(),
            data: "not base64".to_owned(),
        }),
        request_id: None,
    };
    let bad_state = state(Db::open(&directory.0.join("second.sqlite")).unwrap(), None);
    let rejected = super::start_session(axum::extract::State(bad_state), axum::Json(bad)).await;
    assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn new_session_rejects_plan_into_effort_the_engine_cannot_take() {
    let directory = TestDir::new("triage-session-effort-validation");
    let state = state_with(
        Db::open(&directory.0.join("triage.sqlite")).unwrap(),
        crate::cards::Launch::default(),
    );
    let request = |engine: &str, executor: Option<&str>, effort: Option<&str>| {
        axum::Json(super::SessionRequest {
            prompt: "Prepare a plan.".to_owned(),
            cwd: Some("/tmp".to_owned()),
            session: None,
            engine: Some(engine.to_owned()),
            model: None,
            thinking: None,
            mode: Some("plan-into".to_owned()),
            note: None,
            executor: executor.map(str::to_owned),
            executor_thinking: effort.map(str::to_owned),
            image: None,
            request_id: None,
        })
    };
    for (engine, executor, effort) in [("omp", Some("provider/executor"), Some("sideways"))] {
        let response = super::start_session(
            axum::extract::State(state.clone()),
            request(engine, executor, effort),
        )
        .await;
        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "{engine} {effort:?}"
        );
    }
}

struct HttpResponse {
    status: StatusCode,
    content_type: Option<String>,
    cache_control: Option<String>,
    etag: Option<String>,
    content_encoding: Option<String>,
    body: serde_json::Value,
    raw_body: Vec<u8>,
}

async fn start_http_server(
    state: Arc<AppState>,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    start_http_server_with_router(super::router(state, None)).await
}

async fn start_http_server_with_prewrite_gate(
    state: Arc<AppState>,
    gate: Arc<super::PreWriteGate>,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    start_http_server_with_router(super::router_with_prewrite_gate(state, gate)).await
}

async fn start_http_server_with_router(
    router: axum::Router,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (address, server)
}
fn prewrite_gate(
    card_id: &str,
) -> (
    Arc<super::PreWriteGate>,
    tokio::sync::mpsc::UnboundedReceiver<()>,
) {
    let (arrived, arrivals) = tokio::sync::mpsc::unbounded_channel();
    let gate = Arc::new(super::PreWriteGate {
        card_id: card_id.to_owned(),
        arrived,
        permits: Arc::new((Mutex::new(0), std::sync::Condvar::new())),
    });
    (gate, arrivals)
}

async fn wait_for_gate_arrival(
    arrivals: &mut tokio::sync::mpsc::UnboundedReceiver<()>,
    timeout: Duration,
) -> bool {
    matches!(
        tokio::time::timeout(timeout, arrivals.recv()).await,
        Ok(Some(()))
    )
}

#[cfg(unix)]
fn create_fifo(path: &Path) {
    use std::os::unix::ffi::OsStrExt;

    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    let result = unsafe { libc::mkfifo(path.as_ptr(), 0o600) };
    assert_eq!(
        result,
        0,
        "could not create FIFO: {}",
        std::io::Error::last_os_error()
    );
}

#[cfg(unix)]
fn fifo_arrivals(path: &Path) -> tokio::sync::mpsc::UnboundedReceiver<()> {
    use std::io::Read;

    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut fifo = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    std::thread::spawn(move || {
        let mut byte = [0; 1];
        loop {
            match fifo.read_exact(&mut byte) {
                Ok(()) => {
                    if sender.send(()).is_err() {
                        return;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return,
            }
        }
    });
    receiver
}

/// How long a test request may take before it counts as hung. A plan dispatch waits about
/// 2 s for the pane by design, and a loaded host more than doubles that.
const HTTP_GUARD: Duration = Duration::from_secs(30);

async fn http_request(
    address: std::net::SocketAddr,
    method: &str,
    path: &str,
    body: &str,
) -> HttpResponse {
    http_request_with_headers(
        address,
        method,
        path,
        body,
        "localhost",
        Some("application/json"),
        None,
    )
    .await
}

async fn http_request_with_headers(
    address: std::net::SocketAddr,
    method: &str,
    path: &str,
    body: &str,
    host: &str,
    content_type: Option<&str>,
    origin: Option<&str>,
) -> HttpResponse {
    let content_type = content_type
        .map(|value| format!("Content-Type: {value}\r\n"))
        .unwrap_or_default();
    let origin = origin
        .map(|value| format!("Origin: {value}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{content_type}{origin}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let response = tokio::time::timeout(HTTP_GUARD, async {
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        tokio::io::AsyncWriteExt::write_all(&mut stream, request.as_bytes())
            .await
            .unwrap();
        let mut response = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut stream, &mut response)
            .await
            .unwrap();
        response
    })
    .await
    .expect("HTTP request timed out");
    send_raw_response(response).await
}

async fn send_raw(address: std::net::SocketAddr, request: String) -> HttpResponse {
    let response = tokio::time::timeout(HTTP_GUARD, async {
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        tokio::io::AsyncWriteExt::write_all(&mut stream, request.as_bytes())
            .await
            .unwrap();
        let mut response = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut stream, &mut response)
            .await
            .unwrap();
        response
    })
    .await
    .expect("HTTP request timed out");
    send_raw_response(response).await
}

async fn send_raw_response(response: Vec<u8>) -> HttpResponse {
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap();
    let headers = String::from_utf8_lossy(&response[..split]);
    let status = headers
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let raw_body = response[split + 4..].to_vec();
    let header = |name: &str| {
        headers.lines().find_map(|line| {
            let (header, value) = line.split_once(':')?;
            header
                .eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    };
    HttpResponse {
        status: StatusCode::from_u16(status).unwrap(),
        content_type: header("content-type"),
        cache_control: header("cache-control"),
        etag: header("etag"),
        content_encoding: header("content-encoding"),
        body: serde_json::from_slice(&raw_body).unwrap_or_default(),
        raw_body,
    }
}

fn spawn_request(
    address: std::net::SocketAddr,
    method: &'static str,
    path: String,
    body: String,
) -> tokio::task::JoinHandle<HttpResponse> {
    tokio::spawn(async move { http_request(address, method, &path, &body).await })
}

fn assert_one_success_one_conflict(first: &HttpResponse, second: &HttpResponse) {
    let statuses = [first.status, second.status];
    assert_eq!(
        statuses
            .iter()
            .filter(|status| **status == StatusCode::OK)
            .count(),
        1
    );
    assert_eq!(
        statuses
            .iter()
            .filter(|status| **status == StatusCode::CONFLICT)
            .count(),
        1
    );
}

#[test]
fn finding_event_becomes_recommended_finding_card() {
    let card = card_from_event(&event(
            "triage.finding",
            "file:///workspace/src/main.rs",
            serde_json::json!({"title": "Review this", "star": {}, "options": [{"label": "Fix"}]}),
        ))
        .unwrap();
    assert_eq!(card.kind, Kind::Finding);
    assert_eq!(card.priority, 2);
    assert_eq!(card.title, "Review this");
    assert_eq!(card.source.label, "main.rs");
    assert!(card.options[0].recommended);
    assert!(card.allow_other);
}

#[test]
fn info_event_moves_recommended_action_out_of_body() {
    let card = card_from_event(&event(
        "triage.info",
        "urn:test:report-action",
        serde_json::json!({
            "title": "Report complete",
            "body": "Report complete.\n\nRecommended action: Publish the release."
        }),
    ))
    .unwrap();
    assert_eq!(card.body.as_deref(), Some("Report complete."));
    assert_eq!(card.star.action, "Publish the release.");
    assert!(!card.body.as_deref().unwrap().contains("Recommended action"));
}

#[test]
fn ingest_reads_files_on_findings_gates_and_info() {
    let work = TestDir::new("triage-ingest-files");
    for name in ["leads.csv", "worklog.md"] {
        std::fs::write(work.0.join(name), "x").unwrap();
    }
    let cwd = work.0.display().to_string();
    let files = |event_type: &str, data: serde_json::Value| {
        card_from_event(&event(event_type, "urn:test:files", data)).expect("the event makes a card").files
    };
    let handed = serde_json::json!(["none.", "leads.csv", "worklog.md", "/work/draft.eml"]);
    let expected = [format!("{cwd}/leads.csv"), "/work/draft.eml".to_owned()];
    assert_eq!(
        files(crate::events::T_FINDING, serde_json::json!({"title": "Batch", "cwd": cwd, "files": handed})),
        expected
    );
    assert_eq!(
        files(
            crate::events::T_FINDING,
            serde_json::json!({
                "title": "Load it?", "cwd": cwd, "files": handed, "record_only": true,
                "options": [{"label": "Load"}, {"label": "Leave out"}],
                "gate": {"dag": "autorules-gate", "run": "batch-1", "step": "decide", "decisions": ["apply", "dismiss"]},
            })
        ),
        expected
    );
    assert_eq!(
        files(crate::events::T_INFO, serde_json::json!({"title": "Batch", "cwd": cwd, "files": handed})),
        expected
    );
    assert!(
        files(crate::events::T_FINDING, serde_json::json!({"title": "Batch", "files": "/work/leads.csv"})).is_empty(),
        "a value that is not a list hands over nothing and keeps the card"
    );
}

#[test]
fn unknown_event_makes_no_card() {
    let data = serde_json::json!({"detail": "unexpected"});
    assert!(card_from_event(&event("custom.notice", "tool://watcher", data)).is_none());
}

#[test]
fn finding_questions_become_card_questions_with_custom_text_allowed_by_default() {
    let card = card_from_event(&event(
        crate::events::T_FINDING,
        "urn:test:finding-questions",
        serde_json::json!({
            "title": "Two decisions",
            "questions": [
                {"label": "Supplier", "question": "Delete the supplier?", "options": [
                    {"label": "Do as recommended", "recommended": true},
                    {"label": "Skip"}
                ]},
                {"label": "Stock", "question": "Disable the stock?", "allow_other": false, "options": [
                    {"label": "Keep"}
                ]}
            ]
        }),
    ))
    .unwrap();
    assert_eq!(card.questions.len(), 2);
    assert_eq!(card.questions[0].label, "Supplier");
    assert_eq!(card.questions[0].question, "Delete the supplier?");
    assert_eq!(card.questions[0].options[0].label, "Do as recommended");
    assert!(card.questions[0].options[0].recommended);
    assert!(card.questions[0].allow_other);
    assert!(!card.questions[1].allow_other);
}
#[test]
fn finding_question_keeps_its_own_star_and_a_malformed_one_makes_no_card() {
    let data = |star: serde_json::Value| {
        serde_json::json!({
            "title": "Two fixes",
            "questions": [
                {"label": "Rotate the key", "question": "Title: Rotate the key", "star": star},
                {"label": "Supplier", "question": "Delete the supplier?"}
            ]
        })
    };
    let card = card_from_event(&event(
        crate::events::T_FINDING,
        "urn:test:finding-question-star",
        data(serde_json::json!({"situation": "The key is 120 days old.", "action": "Run rotate.sh."})),
    ))
    .unwrap();
    let queued = serde_json::to_value(&card).unwrap();
    assert_eq!(
        queued["questions"][0]["star"]["situation"],
        "The key is 120 days old."
    );
    assert_eq!(queued["questions"][0]["star"]["action"], "Run rotate.sh.");
    assert!(queued["questions"][1].get("star").is_none());
    assert!(
        card_from_event(&event(
            crate::events::T_FINDING,
            "urn:test:finding-question-star-broken",
            data(serde_json::json!("not an object")),
        ))
        .is_none()
    );
}
#[test]
fn finding_questions_are_optional_and_malformed_ones_make_no_card() {
    let plain = card_from_event(&event(
        crate::events::T_FINDING,
        "urn:test:finding-plain",
        serde_json::json!({"title": "Plain"}),
    ))
    .unwrap();
    assert!(plain.questions.is_empty());
    for questions in [
        serde_json::json!("not a list"),
        serde_json::json!([{"label": 3, "question": "Label is not text"}]),
        serde_json::json!([{"label": "Parts", "question": "Which parts?", "multi": true, "options": [{"label": "A"}]}]),
    ] {
        let data = serde_json::json!({"title": "Broken", "questions": questions});
        assert!(
            card_from_event(&event(
                crate::events::T_FINDING,
                "urn:test:finding-broken",
                data
            ))
            .is_none()
        );
    }
    let info = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:info-questions",
        serde_json::json!({"title": "Report", "questions": "not a list"}),
    ))
    .unwrap();
    assert!(info.questions.is_empty());
}

#[tokio::test]
async fn serves_pwa_assets() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let (address, server) = start_http_server(state).await;

    let worker = http_request(address, "GET", "/sw.js", "").await;
    assert_eq!(worker.status, StatusCode::OK);
    assert_eq!(
        worker.content_type.as_deref(),
        Some("text/javascript; charset=utf-8")
    );
    assert_eq!(worker.cache_control.as_deref(), Some("no-cache"));

    let manifest = http_request(address, "GET", "/manifest.webmanifest", "").await;
    assert_eq!(manifest.status, StatusCode::OK);
    assert_eq!(
        manifest.content_type.as_deref(),
        Some("application/manifest+json")
    );
    assert_eq!(manifest.body["display"], "standalone");

    let icon = http_request(address, "GET", "/apple-touch-icon.png", "").await;
    assert_eq!(icon.status, StatusCode::OK);
    assert_eq!(icon.content_type.as_deref(), Some("image/png"));
    assert!(
        icon.raw_body
            .starts_with(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'])
    );
    server.abort();
}

#[tokio::test]
async fn history_rows_leave_card_bodies_out() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:history-slim",
        serde_json::json!({"title": "Slim me", "body": "A long final report"}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    db.swipe(&Swipe {
        card: card.id.clone(),
        action: "done".into(),
        option: Some(0),
        text: None,
        note: None,
        draft: None,
        until_ms: None,
        reason: None,
        at_ms: 1,
    })
    .unwrap();
    let (address, server) = start_http_server(state(db, None)).await;

    let history = http_request(address, "GET", "/v1/history?limit=50", "").await;
    let row = &history.body["cards"][0];
    assert_eq!(row["card"]["title"], "Slim me");
    assert_eq!(
        row["card"]["options"],
        serde_json::json!([{"label": "Acknowledge"}])
    );
    assert_eq!(row["swipe"]["option"], 0);
    assert!(
        row["card"].get("body").is_none(),
        "history rows carry no card body"
    );
    server.abort();
}
/// Real card ids carry `/` and `%`. The route only reaches the handler percent-encoded.
fn card_path(id: &str) -> String {
    let id: String = id
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect();
    format!("/v1/cards/{id}")
}

fn context_path(id: &str) -> String {
    format!("{}/context", card_path(id))
}

/// The autorules rules post cards to these routes and read the answers back. Leadflow and its audit
/// depend on them too. A removed route or field breaks them with no build error. The Context change
/// did that on 2026-12-25. Change the autorules caller first, then this test.
#[tokio::test]
async fn routes_autorules_reads_keep_their_shape() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let (address, server) = start_http_server(state(db, None)).await;
    let source = "dagu://autorules-leadflow";
    let finding = event_with_id(
        crate::events::T_FINDING,
        source,
        "lf-1.v1",
        serde_json::json!({
            "title": "Davies: confirm scope",
            "record_only": true,
            "star": {"situation": "S", "task": "T", "action": "A"},
            "options": [{"label": "Send", "draft": "Hi Davies"}],
        }),
    );
    let notice = event_with_id(
        crate::events::T_INFO,
        source,
        "lf-error-1",
        serde_json::json!({"title": "Notice", "body": "What happened"}),
    );
    let mut ids = Vec::new();
    for event in [finding, notice] {
        let event = serde_json::to_string(&event).unwrap();
        let posted = http_request(address, "POST", "/v1/ingest", &event).await;
        assert_eq!(posted.status, StatusCode::ACCEPTED);
        ids.push(posted.body["card"].as_str().unwrap().to_owned());
    }

    let queue = http_request(address, "GET", "/v1/queue", "").await;
    let queued: Vec<&str> =
        queue.body["cards"].as_array().unwrap().iter().filter_map(|card| card["id"].as_str()).collect();
    assert!(ids.iter().all(|id| queued.contains(&id.as_str())), "{queued:?}");
    assert!(queue.body["deferred"].is_array());

    let read = http_request(address, "GET", &card_path(&ids[0]), "").await;
    assert_eq!(read.status, StatusCode::OK);
    let card = &read.body["card"];
    assert_eq!(card["id"], ids[0].as_str());
    assert_eq!(card["title"], "Davies: confirm scope");
    assert!(card["created_ms"].as_i64().unwrap() > 0);
    assert_eq!(card["star"]["situation"], "S");
    assert_eq!(card["star"]["task"], "T");
    assert_eq!(card["star"]["action"], "A");
    assert_eq!(card["options"][0]["draft"], "Hi Davies");
    let notice = http_request(address, "GET", &card_path(&ids[1]), "").await;
    assert_eq!(notice.body["card"]["body"], "What happened");
    let missing = http_request(address, "GET", "/v1/cards/missing", "").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.body["error"], "card not found");

    let skipped = http_request(address, "POST", &format!("{}/skip", card_path(&ids[0])), "{}").await;
    assert_eq!(skipped.status, StatusCode::OK);
    let history_path = "/v1/history?limit=500&source=dagu%3A%2F%2Fautorules-leadflow";
    let history = http_request(address, "GET", history_path, "").await;
    let row = &history.body["cards"][0];
    assert_eq!(row["card"]["id"], ids[0].as_str());
    assert_eq!(row["card"]["kind"], "finding");
    assert_eq!(row["card"]["title"], "Davies: confirm scope");
    assert_eq!(row["card"]["options"][0]["label"], "Send");
    assert_eq!(row["swipe"]["action"], "skipped");
    assert!(row["swipe"]["at_ms"].as_i64().unwrap() > 0);
    // A handled card still reads by id.
    let handled = http_request(address, "GET", &card_path(&ids[0]), "").await;
    assert_eq!(handled.status, StatusCode::OK);
    server.abort();
}

/// Post for a recap, then read it until its run ends.
#[cfg(unix)]
async fn finished_context(address: std::net::SocketAddr, path: &str) -> serde_json::Value {
    let mut view = http_request(address, "POST", path, "{}").await;
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while view.body["running"] == true {
        assert!(std::time::Instant::now() < deadline, "the recap never ended");
        tokio::time::sleep(Duration::from_millis(20)).await;
        view = http_request(address, "GET", path, "").await;
    }
    assert_eq!(view.status, StatusCode::OK);
    view.body
}

#[cfg(unix)]
#[tokio::test]
async fn context_recaps_the_session_and_its_harness() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    if run_with_fake_tmux_child("server::tests::context_recaps_the_session_and_its_harness") {
        return;
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let bin = PathBuf::from(std::env::var_os("PATH").unwrap());
    // PATH holds only these stubs, so they use shell builtins alone.
    let stubs = [
        (
            "go",
            r#"#!/bin/sh
for last; do :; done
printf '[{"file":"%s","title":"Fix the build","start":"2026-12-25T07:44:00-08:00","end":"2026-12-25T08:25:00-08:00","compactions":[{}]}]' "$last"
"#,
        ),
        (
            "omp",
            r#"#!/bin/sh
echo run >> "$HOME/runs"
while IFS= read -r line || [ -n "$line" ]; do printf '%s\n' "$line"; done > "$HOME/prompt"
if [ -e "$HOME/broken" ]; then echo 'no model answered' >&2; exit 1; fi
printf '## Recap\n### Goal\n- Fix the build with key AKIAABCDEFGHIJKLMNOP.\n'
"#,
        ),
    ];
    for (name, script) in stubs {
        let path = bin.join(name);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let transcript = home.join("2026-12-25T15-44-54-760Z_01a2ade0-67e8-76f2-98c2-a2fe3acf0f8e.jsonl");
    let message = |message: serde_json::Value| {
        serde_json::json!({"type": "message", "message": message}).to_string()
    };
    let lines = [
        message(serde_json::json!({"role": "user", "timestamp": 1_000,
            "content": [{"type": "text", "text": "Fix the build. Bearer abc123def456"}]})),
        message(serde_json::json!({"role": "assistant", "timestamp": 2_000, "completedAt": 3_000,
            "duration": 1_000, "provider": "magpie", "model": "group/execution",
            "usage": {"input": 5_000, "output": 40, "cost": {"total": 0.25}}, "stopReason": "toolUse",
            "content": [{"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "make"}}]})),
        message(serde_json::json!({"role": "toolResult", "timestamp": 63_000, "toolCallId": "c1",
            "toolName": "bash", "isError": true,
            "content": [{"type": "text", "text": "make: no rule for target"}]})),
        serde_json::json!({"type": "custom", "customType": "session_exit", "data": {"reason": "dispose"}})
            .to_string(),
    ];
    std::fs::write(&transcript, lines.join("\n") + "\n").unwrap();

    let db = Db::open(Path::new(":memory:")).unwrap();
    // A plan card names its plan file before its transcript.
    let card = card_from_event(&event(
        crate::events::T_FINDING,
        "urn:test:context-recap",
        serde_json::json!({"title": "Recap me", "refs": [home.join("fix-plan.md"), transcript]}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    let (address, server) = start_http_server(state(db, None)).await;
    let path = context_path(&card.id);
    let runs = || std::fs::read_to_string(home.join("runs")).unwrap().lines().count();

    let unasked = http_request(address, "GET", &path, "").await;
    assert_eq!(unasked.status, StatusCode::NOT_FOUND);
    assert_eq!(unasked.body["error"], "no recap was started");

    let view = finished_context(address, &path).await;
    assert_eq!(view["error"], serde_json::Value::Null);
    let body = view["body"].as_str().unwrap();
    let recap = body.find("- Fix the build with key ….").expect(body);
    let facts = body.find("## Facts").expect(body);
    assert!(recap < facts, "the recap comes before the facts: {body}");
    for fact in [
        "- Session: Fix the build, 2026-12-25 07:44 to 2026-12-25 08:25",
        "- Compactions: 1, and 0 in subagents",
        "- Exit: dispose",
        "- Cost: $0.25",
        "- magpie/group/execution: 1 replies, 40 output tokens, 5k largest context, 1s, $0.25",
        "- bash: 1 calls, 1 failed, 1m",
        "- 1 × bash: make: no rule for target",
    ] {
        assert!(body.contains(fact), "{fact} is missing from {body}");
    }
    let prompt = std::fs::read_to_string(home.join("prompt")).unwrap();
    assert!(prompt.contains("Fix the build. Bearer …"), "{prompt}");
    assert!(prompt.contains("call bash make FAILED make: no rule for target"), "{prompt}");

    // The same transcript needs no second run, and a longer one does.
    assert_eq!(finished_context(address, &path).await, view);
    assert_eq!(runs(), 1);
    let grow = |line: &str| {
        let mut file = std::fs::OpenOptions::new().append(true).open(&transcript).unwrap();
        writeln!(file, "{line}").unwrap();
    };
    grow(&lines[0]);
    let grown = finished_context(address, &path).await;
    assert_eq!(runs(), 2);
    assert!(grown["body"].as_str().unwrap().contains("- Exit: none recorded"), "{grown}");

    // A failed model keeps the facts, and asking again runs it again.
    std::fs::write(home.join("broken"), "").unwrap();
    grow(&lines[3]);
    let failed = finished_context(address, &path).await;
    assert!(failed["body"].as_str().unwrap().starts_with("## Facts"), "{failed}");
    assert!(failed["error"].as_str().unwrap().contains("no model answered"), "{failed}");
    std::fs::remove_file(home.join("broken")).unwrap();
    assert_eq!(finished_context(address, &path).await["error"], serde_json::Value::Null);
    assert_eq!(runs(), 4);

    std::fs::remove_file(&transcript).unwrap();
    let missing = http_request(address, "POST", &path, "{}").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    server.abort();
}

#[tokio::test]
async fn context_route_answers_404_and_422_before_any_recap_runs() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:context-recap",
        serde_json::json!({"title": "No transcript", "body": "A report"}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    let (address, server) = start_http_server(state(db, None)).await;

    let unknown = http_request(address, "POST", "/v1/cards/missing/context", "").await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown.body["error"], "card not found");

    let path = context_path(&card.id);
    let no_session = http_request(address, "POST", &path, "").await;
    assert_eq!(no_session.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(no_session.body["error"], "this card names no session with a transcript");
    server.abort();
}


#[tokio::test]
async fn shell_files_revalidate_and_compress() {
    let (address, server) =
        start_http_server(state(Db::open(Path::new(":memory:")).unwrap(), None)).await;
    let get = |extra: &str| {
        format!("GET /app.js HTTP/1.1\r\nHost: localhost\r\n{extra}Connection: close\r\n\r\n")
    };

    let plain = send_raw(address, get("")).await;
    let etag = plain.etag.clone().expect("app.js carries an ETag");
    let revalidated = send_raw(address, get(&format!("If-None-Match: {etag}\r\n"))).await;
    let compressed = send_raw(address, get("Accept-Encoding: gzip\r\n")).await;

    assert_eq!(plain.status, StatusCode::OK);
    assert!(etag.starts_with("W/\""), "{etag}");
    assert_eq!(plain.cache_control.as_deref(), Some("no-cache"));
    assert_eq!(plain.content_encoding, None);
    assert_eq!(revalidated.status, StatusCode::NOT_MODIFIED);
    assert!(revalidated.raw_body.is_empty());
    assert_eq!(compressed.content_encoding.as_deref(), Some("gzip"));
    let queue = http_request(address, "GET", "/v1/queue", "").await;
    assert_eq!(
        queue.body["shell"],
        etag.as_str(),
        "the queue names the shell the daemon serves"
    );
    server.abort();
}

#[test]
fn emacs_client_hash_covers_every_client_source() {
    let sources: Vec<&str> = include_str!("../../emacs/Makefile")
        .lines()
        .find_map(|line| line.strip_prefix("SRC = "))
        .expect("emacs/Makefile lists SRC")
        .split_whitespace()
        .collect();
    let hashed: Vec<&str> = super::EMACS_CLIENT.iter().map(|(file, _)| *file).collect();
    assert_eq!(
        hashed, sources,
        "a client file the hash skips can drift unseen"
    );
}

#[tokio::test]
async fn ingest_rejects_empty_event_id() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let mut event = event("custom.notice", "urn:test:empty-id", serde_json::json!({}));
    event.id.clear();
    let (address, server) = start_http_server(state.clone()).await;
    let response = http_request(
        address,
        "POST",
        "/v1/ingest",
        &serde_json::to_string(&event).unwrap(),
    )
    .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);
    assert_eq!(response.body["error"], "event ID must not be empty");
    assert_eq!(state.db.version().unwrap(), 0);
    server.abort();
}

#[tokio::test]
async fn ingest_rejects_malformed_finding_questions_and_stores_unknown_events() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let (address, server) = start_http_server(state.clone()).await;
    let malformed = event(
        crate::events::T_FINDING,
        "urn:test:malformed-questions",
        serde_json::json!({"title": "Broken", "questions": "not a list"}),
    );
    let rejected = http_request(
        address,
        "POST",
        "/v1/ingest",
        &serde_json::to_string(&malformed).unwrap(),
    )
    .await;
    assert_eq!(rejected.status, StatusCode::BAD_REQUEST);
    assert_eq!(rejected.body["error"], "invalid finding questions");
    assert_eq!(state.db.version().unwrap(), 0);
    let unknown = event(
        "custom.notice",
        "urn:test:unknown-questions",
        serde_json::json!({"questions": "not a list"}),
    );
    let stored = http_request(
        address,
        "POST",
        "/v1/ingest",
        &serde_json::to_string(&unknown).unwrap(),
    )
    .await;
    assert_eq!(stored.status, StatusCode::ACCEPTED);
    assert_eq!(stored.body["stored"], true);
    assert!(state.db.queue(crate::events::now_ms()).unwrap().is_empty());
    server.abort();
}

/// A Dagu home whose `dagu` logs its arguments, and fails while a file named `fail` exists.
#[cfg(unix)]
fn fake_dagu_home(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let home = root.join("dagu");
    std::fs::create_dir_all(home.join("bin")).unwrap();
    let dagu = home.join("bin/dagu");
    let script = format!(
        "#!/bin/sh\nif [ -f '{home}/fail' ]; then echo 'dag-run ID not found' >&2; exit 1; fi\necho \"$*\" >> '{home}/calls'\n",
        home = home.display()
    );
    std::fs::write(&dagu, script).unwrap();
    std::fs::set_permissions(&dagu, std::fs::Permissions::from_mode(0o755)).unwrap();
    home
}

#[cfg(unix)]
fn gate_call(home: &Path, run: &str, decision: &str) -> String {
    format!(
        "human-task complete --dagu-home {home} --config {home}/config.yaml --run-id {run} --step decide --input decision={decision} autorules-gate",
        home = home.display()
    )
}

#[cfg(unix)]
async fn post_gate_card(address: std::net::SocketAddr, run: &str) -> String {
    let event = event_with_id(
        crate::events::T_FINDING,
        "urn:test:gate",
        run,
        serde_json::json!({
            "title": format!("Start {run}?"),
            "record_only": true,
            "gate": {"dag": "autorules-gate", "run": run, "step": "decide", "decisions": ["apply", "dismiss"]},
            "options": [{"label": "Start nudges"}, {"label": "Leave out"}],
        }),
    );
    let posted = http_request(address, "POST", "/v1/ingest", &serde_json::to_string(&event).unwrap()).await;
    assert_eq!(posted.status, StatusCode::ACCEPTED, "{}", posted.body);
    posted.body["card"].as_str().unwrap().to_owned()
}

#[cfg(unix)]
#[tokio::test]
async fn gate_option_answer_completes_the_run_or_leaves_the_card_queued() {
    let dir = TestDir::new("triage-gate-answer");
    let home = fake_dagu_home(&dir.0);
    let launch = crate::cards::Launch { dagu_home: Some(home.clone()), ..crate::cards::Launch::default() };
    let gated = state_with(Db::open(&dir.0.join("triage.db")).unwrap(), launch);
    let (address, server) = start_http_server(gated.clone()).await;
    let id = post_gate_card(address, "run-1").await;
    let answer = format!("/v1/cards/{id}/answer");

    std::fs::write(home.join("fail"), "").unwrap();
    let refused = http_request(address, "POST", &answer, r#"{"option":0}"#).await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.body["error"], "Dagu gate: dag-run ID not found");
    assert_eq!(gated.db.queue(crate::events::now_ms()).unwrap().len(), 1, "a refused answer leaves the card queued");

    std::fs::remove_file(home.join("fail")).unwrap();
    let answered = http_request(address, "POST", &answer, r#"{"option":0}"#).await;
    assert_eq!(answered.status, StatusCode::OK, "{}", answered.body);
    let swipe = gated.db.card(&id).unwrap().unwrap().1.unwrap();
    assert_eq!((swipe.option, swipe.reason.as_deref()), (Some(0), Some("recorded")));
    let second = post_gate_card(address, "run-2").await;
    http_request(address, "POST", &format!("/v1/cards/{second}/answer"), r#"{"option":1}"#).await;
    let calls = std::fs::read_to_string(home.join("calls")).unwrap();
    assert_eq!(
        calls.lines().collect::<Vec<_>>(),
        [gate_call(&home, "run-1", "apply"), gate_call(&home, "run-2", "dismiss")]
    );
    server.abort();

    let unconfigured = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let (address, server) = start_http_server(unconfigured.clone()).await;
    let id = post_gate_card(address, "run-3").await;
    let refused = http_request(address, "POST", &format!("/v1/cards/{id}/answer"), r#"{"option":0}"#).await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.body["error"], "Dagu gate needs --dagu-home");
    assert_eq!(unconfigured.db.queue(crate::events::now_ms()).unwrap().len(), 1);
    server.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn gate_card_handled_without_a_decision_dismisses_its_run() {
    if run_with_fake_tmux_child("server::tests::gate_card_handled_without_a_decision_dismisses_its_run") {
        return;
    }
    let dir = TestDir::new("triage-gate-dismiss");
    let home = fake_dagu_home(&dir.0);
    let launch = crate::cards::Launch { dagu_home: Some(home.clone()), ..crate::cards::Launch::default() };
    let state = state_with(Db::open(&dir.0.join("triage.db")).unwrap(), launch);
    let (address, server) = start_http_server(state.clone()).await;
    let calls = || std::fs::read_to_string(home.join("calls")).unwrap_or_default();

    let id = post_gate_card(address, "run-open").await;
    let out_of_range = http_request(address, "POST", &format!("/v1/cards/{id}/answer"), r#"{"option":5,"note":"n"}"#).await;
    assert_eq!(out_of_range.status, StatusCode::UNPROCESSABLE_ENTITY);
    let later = http_request(address, "POST", &format!("/v1/cards/{id}/later"), r#"{"minutes":60}"#).await;
    assert_eq!(later.status, StatusCode::OK, "{}", later.body);
    assert_eq!(calls(), "", "a refused answer and Later leave the gate waiting");

    let mut expected = String::new();
    for (run, route, body, launched) in [
        ("run-skip", "skip", "", false),
        ("run-close", "close", "{}", false),
        ("run-dispatch", "dispatch-new", r#"{"mode":"goal"}"#, true),
        ("run-note", "answer", r#"{"mode":"goal","option":0,"note":"first one on Monday"}"#, true),
        ("run-text", "answer", r#"{"mode":"goal","text":"once a week"}"#, true),
    ] {
        let id = post_gate_card(address, run).await;
        let handled = http_request(address, "POST", &format!("/v1/cards/{id}/{route}"), body).await;
        assert_eq!(handled.status, StatusCode::OK, "{run}: {}", handled.body);
        let swipe = state.db.card(&id).unwrap().unwrap().1.unwrap();
        let reason = swipe.reason.as_deref().unwrap_or_default();
        assert_eq!(reason.starts_with("launched "), launched, "{run}: {swipe:?}");
        expected += &format!("{}\n", gate_call(&home, run, "dismiss"));
        assert_eq!(calls(), expected, "{run}");
    }
    let briefs = std::fs::read_dir(dir.0.join("briefs"))
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect::<Vec<_>>();
    assert!(briefs.iter().any(|brief| brief.contains("Chosen option: Start nudges\nfirst one on Monday")), "{briefs:?}");
    assert!(briefs.iter().any(|brief| brief.contains("once a week")), "{briefs:?}");
    server.abort();
}

#[tokio::test]
async fn ingest_keeps_a_valid_gate_and_rejects_a_gate_that_is_misshaped() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let (address, server) = start_http_server(state.clone()).await;
    let gate = serde_json::json!({"dag": "autorules-gate", "run": "followup-0000000000000001-aaaaaaaaaaaa-enroll_later", "step": "decide", "decisions": ["apply", "dismiss"]});
    let options = serde_json::json!([{"label": "Start nudges"}, {"label": "Leave out"}]);
    let valid = event(
        crate::events::T_FINDING,
        "urn:test:gate-valid",
        serde_json::json!({"title": "Start?", "record_only": true, "gate": gate, "options": options}),
    );
    let stored = http_request(address, "POST", "/v1/ingest", &serde_json::to_string(&valid).unwrap()).await;
    assert_eq!(stored.status, StatusCode::ACCEPTED);
    let queued = state.db.queue(crate::events::now_ms()).unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].gate.as_ref().map(|gate| gate.run.as_str()), Some("followup-0000000000000001-aaaaaaaaaaaa-enroll_later"));
    let not_record_only = event(
        crate::events::T_FINDING,
        "urn:test:gate-not-record-only",
        serde_json::json!({"title": "Start?", "gate": gate, "options": options}),
    );
    let rejected = http_request(address, "POST", "/v1/ingest", &serde_json::to_string(&not_record_only).unwrap()).await;
    assert_eq!(rejected.status, StatusCode::BAD_REQUEST);
    for (id, dag, decisions) in [
        ("gate-mismatch", "autorules-gate", serde_json::json!(["apply"])),
        ("gate-flag-as-dag", "--help", serde_json::json!(["apply", "dismiss"])),
        ("gate-path-as-dag", "a/b", serde_json::json!(["apply", "dismiss"])),
        ("gate-flag-as-decision", "autorules-gate", serde_json::json!(["-x", "dismiss"])),
    ] {
        let misshaped = event(
            crate::events::T_FINDING,
            &format!("urn:test:{id}"),
            serde_json::json!({"title": "Start?", "record_only": true, "gate": {"dag": dag, "run": "followup-0000000000000002-bbbbbbbbbbbb-enroll_later", "step": "decide", "decisions": decisions}, "options": options}),
        );
        let rejected = http_request(address, "POST", "/v1/ingest", &serde_json::to_string(&misshaped).unwrap()).await;
        assert_eq!(rejected.status, StatusCode::BAD_REQUEST, "{id}");
    }
    let notice = event(crate::events::T_INFO, "urn:test:gate-on-info", serde_json::json!({"title": "Notice", "gate": gate}));
    let stored = http_request(address, "POST", "/v1/ingest", &serde_json::to_string(&notice).unwrap()).await;
    assert_eq!(stored.status, StatusCode::ACCEPTED);
    let queued = state.db.queue(crate::events::now_ms()).unwrap();
    let notice = queued.iter().find(|card| card.title == "Notice").expect("a notice with a gate key keeps its card");
    assert!(notice.gate.is_none());
    server.abort();
}

#[tokio::test]
async fn same_event_id_from_different_sources_stores_and_looks_up_distinct_cards() {
    let first_event = event_with_id(
        crate::events::T_INFO,
        "source://first",
        "shared-id",
        serde_json::json!({"title": "First"}),
    );
    let second_event = event_with_id(
        crate::events::T_INFO,
        "source://second",
        "shared-id",
        serde_json::json!({"title": "Second"}),
    );
    let first_card = card_from_event(&first_event).unwrap();
    let second_card = card_from_event(&second_event).unwrap();
    assert_ne!(first_card.id, second_card.id);
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let (address, server) = start_http_server(state.clone()).await;
    for event in [&first_event, &second_event] {
        let response = http_request(
            address,
            "POST",
            "/v1/ingest",
            &serde_json::to_string(event).unwrap(),
        )
        .await;
        assert_eq!(response.status, StatusCode::ACCEPTED);
        assert_eq!(response.body["stored"], true);
    }
    let queue = http_request(address, "GET", "/v1/queue", "").await;
    assert_eq!(queue.status, StatusCode::OK);
    assert_eq!(queue.body["cards"].as_array().unwrap().len(), 2);
    state
        .db
        .swipe(&Swipe {
            card: first_card.id.clone(),
            action: "skipped".into(),
            option: None,
            text: None,
            note: None,
            draft: None,
            until_ms: None,
            reason: None,
            at_ms: crate::events::now_ms(),
        })
        .unwrap();
    assert_eq!(
        state
            .db
            .card(&first_card.id)
            .unwrap()
            .unwrap()
            .1
            .unwrap()
            .action,
        "skipped"
    );
    assert!(state.db.card(&second_card.id).unwrap().unwrap().1.is_none());
    server.abort();
}
#[tokio::test]
async fn duplicate_queued_finding_folds_without_queueing() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let (address, server) = start_http_server(state.clone()).await;
    let post = |id: &str, title: &str| {
        let event = event_with_id(
            crate::events::T_FINDING,
            "jobs://runner1",
            id,
            serde_json::json!({"title": title}),
        );
        async move {
            http_request(
                address,
                "POST",
                "/v1/ingest",
                &serde_json::to_string(&event).unwrap(),
            )
            .await
        }
    };

    let first = post("first", "Alert flush failed").await;
    let duplicate = post("duplicate", "Alert flush failed").await;
    assert_eq!(first.status, StatusCode::ACCEPTED);
    assert_eq!(first.body["stored"], true);
    assert_eq!(duplicate.status, StatusCode::ACCEPTED);
    assert_eq!(duplicate.body["stored"], true);
    let first_id = card_from_event(&event_with_id(
        crate::events::T_FINDING,
        "jobs://runner1",
        "first",
        serde_json::json!({"title": "Alert flush failed"}),
    ))
    .unwrap()
    .id;
    let duplicate_id = card_from_event(&event_with_id(
        crate::events::T_FINDING,
        "jobs://runner1",
        "duplicate",
        serde_json::json!({"title": "Alert flush failed"}),
    ))
    .unwrap()
    .id;
    let queue = state.db.queue(crate::events::now_ms()).unwrap();
    let swipe = state.db.card(&duplicate_id).unwrap().unwrap().1.unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].id, first_id);
    assert_eq!(swipe.action, "done");
    assert_eq!(
        swipe.reason.as_deref(),
        Some(format!("duplicate of {first_id}").as_str())
    );

    assert_eq!(
        post("different", "Another alert").await.body["stored"],
        true
    );
    assert_eq!(state.db.queue(crate::events::now_ms()).unwrap().len(), 2);
    server.abort();
}

#[tokio::test]
async fn a_finding_with_other_files_does_not_fold_into_a_queued_one() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let (address, server) = start_http_server(state.clone()).await;
    for (id, file, queued) in [("one", "/work/a.csv", 1), ("two", "/work/b.csv", 2), ("again", "/work/b.csv", 2)] {
        let event = event_with_id(
            crate::events::T_FINDING,
            "jobs://batches",
            id,
            serde_json::json!({"title": "Review the batch", "files": [file]}),
        );
        let response = http_request(address, "POST", "/v1/ingest", &serde_json::to_string(&event).unwrap()).await;
        assert_eq!(response.status, StatusCode::ACCEPTED);
        assert_eq!(state.db.queue(crate::events::now_ms()).unwrap().len(), queued, "{id}");
    }
    server.abort();
}

#[tokio::test]
async fn record_only_answer_stores_option_and_text_without_launch() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let (address, server) = start_http_server(state.clone()).await;
    let post = |id: &str, title: &str| {
        let event = event_with_id(
            crate::events::T_FINDING,
            "urn:test:leadflow",
            id,
            serde_json::json!({"title": title, "record_only": true, "options": [{"label": "Send"}, {"label": "Hold"}]}),
        );
        async move {
            http_request(address, "POST", "/v1/ingest", &serde_json::to_string(&event).unwrap()).await
        }
    };
    let answer = |id: &str, body: serde_json::Value| {
        let path = format!("/v1/cards/{id}/answer");
        let body = body.to_string();
        async move { http_request(address, "POST", &path, &body).await }
    };

    // The launch is unset. An answer that tried to start a session would fail.
    let first = post("lf-1.v1", "Davies: confirm scope").await;
    let first_id = first.body["card"].as_str().unwrap().to_owned();
    let answered = answer(&first_id, serde_json::json!({"option": 1, "text": "line one\nline two", "note": "check"})).await;
    assert_eq!(answered.status, StatusCode::OK, "{}", answered.body);
    let history = http_request(address, "GET", "/v1/history?limit=50", "").await;
    let row = &history.body["cards"][0];
    assert_eq!(row["card"]["id"], first_id.as_str());
    assert_eq!(row["swipe"]["action"], "done");
    assert_eq!(row["swipe"]["option"], 1);
    assert_eq!(row["swipe"]["text"], "line one\nline two");
    assert_eq!(row["swipe"]["note"], "check");
    assert_eq!(row["swipe"]["reason"], "recorded");
    assert_eq!(row["card"]["record_only"], true);
    assert_eq!(row["card"]["status"], "waiting");
    assert_eq!(answer(&first_id, serde_json::json!({"option": 0})).await.status, StatusCode::CONFLICT);

    let second_id = post("lf-2.v1", "Davies: confirm price").await.body["card"].as_str().unwrap().to_owned();
    assert_eq!(answer(&second_id, serde_json::json!({"text": "Only text"})).await.status, StatusCode::OK);
    let (_, swipe) = state.db.card(&second_id).unwrap().unwrap();
    let swipe = swipe.unwrap();
    assert_eq!(swipe.option, None);
    assert_eq!(swipe.text.as_deref(), Some("Only text"));

    let third_id = post("lf-3.v1", "Davies: confirm timing").await.body["card"].as_str().unwrap().to_owned();
    for body in [serde_json::json!({}), serde_json::json!({"text": "  "})] {
        let rejected = answer(&third_id, body).await;
        assert_eq!(rejected.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(rejected.body["error"], "record-only answer needs an option or text");
    }
    let queue = state.db.queue(crate::events::now_ms()).unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].id, third_id);
    server.abort();
}

#[tokio::test]
async fn record_only_option_that_needs_text_waits_for_its_input() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let (address, server) = start_http_server(state.clone()).await;
    let event = event_with_id(
        crate::events::T_FINDING,
        "urn:test:leadflow",
        "lf-needs.v1",
        serde_json::json!({"title": "Needs text", "record_only": true, "options": [
            {"label": "Send my text below", "needs": "text"},
            {"label": "Refine", "needs": "text_or_note"},
            {"label": "Hold"}
        ]}),
    );
    let posted = http_request(address, "POST", "/v1/ingest", &serde_json::to_string(&event).unwrap()).await;
    let card_id = posted.body["card"].as_str().unwrap().to_owned();
    let answer = |body: serde_json::Value| {
        let path = format!("/v1/cards/{card_id}/answer");
        let body = body.to_string();
        async move { http_request(address, "POST", &path, &body).await }
    };

    let queue = http_request(address, "GET", "/v1/queue", "").await;
    assert_eq!(queue.body["cards"][0]["options"][0]["needs"], "text");
    assert_eq!(queue.body["cards"][0]["options"][1]["needs"], "text_or_note");
    assert!(queue.body["cards"][0]["options"][2].get("needs").is_none());

    let refused = answer(serde_json::json!({"option": 0, "note": "n"})).await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.body["error"], "Send my text below needs Your text");
    let refused = answer(serde_json::json!({"option": 1})).await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.body["error"], "Refine needs Your text or the note");
    let queued = state.db.queue(crate::events::now_ms()).unwrap();
    assert_eq!(queued.len(), 1, "a refused answer leaves the card queued");

    assert_eq!(answer(serde_json::json!({"option": 1, "note": "n"})).await.status, StatusCode::OK);
    server.abort();
}

#[tokio::test]
async fn record_only_answer_records_an_edit_of_its_option_draft() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let (address, server) = start_http_server(state.clone()).await;
    let event = event_with_id(
        crate::events::T_FINDING,
        "urn:test:leadflow",
        "lf-edit.v1",
        serde_json::json!({"title": "Davies: send this reply?", "record_only": true, "options": [
            {"label": "Send", "draft": "Hi Pat, here is the plan."},
            {"label": "Skip"}
        ]}),
    );
    let posted = http_request(address, "POST", "/v1/ingest", &serde_json::to_string(&event).unwrap()).await;
    let card_id = posted.body["card"].as_str().unwrap().to_owned();
    let answer = |body: serde_json::Value| {
        let path = format!("/v1/cards/{card_id}/answer");
        let body = body.to_string();
        async move { http_request(address, "POST", &path, &body).await }
    };

    let queue = http_request(address, "GET", "/v1/queue", "").await;
    assert_eq!(queue.body["cards"][0]["options"][0]["draft"], "Hi Pat, here is the plan.");
    assert!(queue.body["cards"][0]["options"][1].get("draft").is_none());

    let refused = answer(serde_json::json!({"option": 1, "draft": "Edited."})).await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.body["error"], "an edited draft needs the option whose draft it edits");
    assert_eq!(state.db.queue(crate::events::now_ms()).unwrap().len(), 1, "a refused edit leaves the card queued");

    let answered = answer(serde_json::json!({"option": 0, "draft": "Hello Pat, edited by Nick."})).await;
    assert_eq!(answered.status, StatusCode::OK, "{}", answered.body);
    let history = http_request(address, "GET", "/v1/history?limit=50", "").await;
    let swipe = &history.body["cards"][0]["swipe"];
    assert_eq!(swipe["option"], 0);
    assert_eq!(swipe["draft"], "Hello Pat, edited by Nick.");
    assert!(swipe.get("text").is_none(), "the edit stays out of the text field");
    server.abort();
}

#[tokio::test]
async fn record_only_swipe_persistence_failure_is_a_server_error() {
    let directory = TestDir::new("triage-record-only-swipe-failure");
    let path = directory.0.join("triage.sqlite");
    let state = state(Db::open(&path).unwrap(), None);
    let (address, server) = start_http_server(state.clone()).await;
    let event = event_with_id(
        crate::events::T_FINDING,
        "urn:test:leadflow",
        "lf-write-failure.v1",
        serde_json::json!({"title": "Davies: confirm scope", "record_only": true, "options": [{"label": "Send"}]}),
    );
    let posted = http_request(address, "POST", "/v1/ingest", &serde_json::to_string(&event).unwrap()).await;
    let id = posted.body["card"].as_str().unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER fail_record_only_swipe BEFORE INSERT ON events
                   WHEN NEW.type = 'swipe' AND NEW.data LIKE '%\"reason\":\"recorded\"%'
                   BEGIN SELECT RAISE(ABORT, 'forced swipe failure'); END;",
        )
        .unwrap();
    let path = format!("/v1/cards/{id}/answer");
    let rejected = http_request(address, "POST", &path, r#"{"option":0}"#).await;
    assert_eq!(rejected.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", rejected.body);
    assert_eq!(rejected.body["error"], "could not record swipe");
    assert_eq!(state.db.queue(crate::events::now_ms()).unwrap().len(), 1);
    server.abort();
}

#[tokio::test]
async fn record_only_finding_with_questions_is_rejected() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let (address, server) = start_http_server(state.clone()).await;
    let post = |id: &str, data: serde_json::Value| {
        let event = event_with_id(
            crate::events::T_FINDING,
            "urn:test:leadflow-questions",
            id,
            data,
        );
        async move {
            http_request(address, "POST", "/v1/ingest", &serde_json::to_string(&event).unwrap()).await
        }
    };

    let rejected = post(
        "lf-q.v1",
        serde_json::json!({
            "title": "Davies: pick a colour",
            "record_only": true,
            "questions": [{"label": "Colour", "question": "Which colour?", "options": [{"label": "Blue"}]}]
        }),
    )
    .await;
    assert_eq!(rejected.status, StatusCode::BAD_REQUEST, "{}", rejected.body);
    assert_eq!(rejected.body["error"], "invalid finding questions");
    assert_eq!(state.db.queue(crate::events::now_ms()).unwrap().len(), 0);

    let accepted = post(
        "lf-options.v1",
        serde_json::json!({
            "title": "Davies: confirm scope",
            "record_only": true,
            "options": [{"label": "Send"}, {"label": "Hold"}]
        }),
    )
    .await;
    assert_eq!(accepted.status, StatusCode::ACCEPTED, "{}", accepted.body);
    assert_eq!(accepted.body["stored"], true);
    assert_eq!(state.db.queue(crate::events::now_ms()).unwrap().len(), 1);
    server.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn dispatch_launches_a_record_only_finding_like_any_finding() {
    if run_with_fake_tmux_child(
        "server::tests::dispatch_launches_a_record_only_finding_like_any_finding",
    ) {
        return;
    }
    let dir = TestDir::new("record-only-dispatch");
    let db = Db::open(&dir.0.join("triage.db")).unwrap();
    let card = card_from_event(&event_with_id(
        crate::events::T_FINDING,
        "urn:test:leadflow",
        "lf-dispatch.v1",
        serde_json::json!({
            "title": "Davies: confirm scope",
            "record_only": true,
            "options": [{"label": "Send", "recommended": true}, {"label": "Hold"}],
            "star": {"situation": "Their thread said yes.", "action": "Send it.", "result": "They read it."},
        }),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    let state = state(db, None);
    let (address, server) = start_http_server(state.clone()).await;
    let served = http_request(
        address,
        "POST",
        &format!("/v1/cards/{}/dispatch-new", card.id),
        r#"{"mode":"goal"}"#,
    )
    .await;
    assert_eq!(served.status, StatusCode::OK, "{}", served.body);
    let swipe = state.db.card(&card.id).unwrap().unwrap().1.expect("dispatch records a swipe");
    assert_eq!(swipe.action, "done");
    assert!(swipe.reason.as_deref().is_some_and(|reason| reason.starts_with("launched ")), "{swipe:?}");
    assert!(
        state.db.queue(crate::events::now_ms()).unwrap().iter().all(|queued| queued.id != card.id),
        "a dispatched card stays in the queue"
    );
    let brief = std::fs::read_dir(dir.0.join("briefs"))
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .next()
        .unwrap();
    assert!(
        brief.contains("## Situation\nTheir thread said yes.")
            && brief.contains("## Options")
            && brief.contains("1. Send (recommended)")
            && brief.contains("2. Hold"),
        "{brief}"
    );
    server.abort();
}

#[tokio::test]
async fn ingest_returns_the_card_id_for_stored_and_repeated_events() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let (address, server) = start_http_server(state).await;
    let event = event_with_id(
        crate::events::T_FINDING,
        "urn:test:card-id",
        "repeat",
        serde_json::json!({"title": "Repeat", "record_only": true}),
    );
    let body = serde_json::to_string(&event).unwrap();
    let first = http_request(address, "POST", "/v1/ingest", &body).await;
    let repeat = http_request(address, "POST", "/v1/ingest", &body).await;
    let expected = card_from_event(&event).unwrap().id;
    assert_eq!(first.body["stored"], true);
    assert_eq!(first.body["card"], expected.as_str());
    assert_eq!(repeat.body["stored"], false);
    assert_eq!(repeat.body["card"], expected.as_str());
    server.abort();
}

#[tokio::test]
async fn record_only_findings_never_fold_as_duplicates() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let (address, server) = start_http_server(state.clone()).await;
    let post = |id: &str, record_only: bool| {
        let event = event_with_id(
            crate::events::T_FINDING,
            "urn:test:fold-skip",
            id,
            serde_json::json!({"title": "Same title", "record_only": record_only}),
        );
        async move {
            http_request(address, "POST", "/v1/ingest", &serde_json::to_string(&event).unwrap()).await
        }
    };
    assert_eq!(post("lf-a.v1", true).await.body["stored"], true);
    assert_eq!(post("lf-b.v1", true).await.body["stored"], true);
    assert_eq!(state.db.queue(crate::events::now_ms()).unwrap().len(), 2);
    // A plain finding with the same title does not fold into a queued record-only card either.
    assert_eq!(post("plain", false).await.body["stored"], true);
    assert_eq!(state.db.queue(crate::events::now_ms()).unwrap().len(), 3);
    server.abort();
}

#[tokio::test]
async fn history_filters_rows_by_source_uri() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    for (id, source) in [("a", "urn:test:history-a"), ("b", "urn:test:history-b")] {
        let card = card_from_event(&event_with_id(crate::events::T_INFO, source, id, serde_json::json!({"title": id}))).unwrap();
        db.insert_card(&card).unwrap();
        db.swipe(&Swipe {
            card: card.id.clone(),
            action: "done".into(),
            option: Some(0),
            text: None,
            note: None,
            draft: None,
            until_ms: None,
            reason: None,
            at_ms: 1,
        })
        .unwrap();
    }
    let (address, server) = start_http_server(state(db, None)).await;
    let filtered = http_request(address, "GET", "/v1/history?limit=50&source=urn:test:history-a", "").await;
    let rows = filtered.body["cards"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["card"]["title"], "a");
    let all = http_request(address, "GET", "/v1/history?limit=50", "").await;
    assert_eq!(all.body["cards"].as_array().unwrap().len(), 2);
    server.abort();
}

#[test]
fn record_only_finding_without_options_gets_no_default_option() {
    let card = card_from_event(&event(
        crate::events::T_FINDING,
        "urn:test:record-only-text",
        serde_json::json!({"title": "Text only", "record_only": true}),
    ))
    .unwrap();
    assert!(card.record_only);
    assert!(card.options.is_empty());
}

#[tokio::test]
async fn report_route_handles_unknown_and_paneless_cards() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:report",
        serde_json::json!({"title": "Report"}),
    ))
    .unwrap();
    state.db.insert_card(&card).unwrap();
    let (address, server) = start_http_server(state.clone()).await;
    let unknown = http_request(address, "POST", "/v1/cards/missing/report", "{}").await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let response = http_request(
        address,
        "POST",
        &format!("/v1/cards/{}/report", card.id),
        "{}",
    )
    .await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(response.body["error"], "card has no pane");
    assert!(state.db.card(&card.id).unwrap().unwrap().1.is_none());
    server.abort();
}

#[tokio::test]
async fn report_route_rejects_handled_card() {
    let state = state(Db::open(Path::new(":memory:")).unwrap(), None);
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:report-handled",
        serde_json::json!({"title": "Report"}),
    ))
    .unwrap();
    state.db.insert_card(&card).unwrap();
    state
        .db
        .swipe(&Swipe {
            card: card.id.clone(),
            action: "done".to_owned(),
            option: None,
            text: None,
            note: None,
            draft: None,
            until_ms: None,
            reason: None,
            at_ms: crate::events::now_ms(),
        })
        .unwrap();
    let (address, server) = start_http_server(state.clone()).await;
    let response = http_request(
        address,
        "POST",
        &format!("/v1/cards/{}/report", card.id),
        "{}",
    )
    .await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    assert_eq!(response.body["error"], "card is not queued");
    server.abort();
}
#[tokio::test]
async fn failed_action_is_not_reported_as_already_handled() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let finding = card_from_event(&event(
        crate::events::T_FINDING,
        "urn:test:failed-action",
        serde_json::json!({"title": "Launch fails", "options": [{"label": "Fix"}]}),
    ))
    .unwrap();
    db.insert_card(&finding).unwrap();
    let id = finding.id;
    let state = state(db, None);
    let (address, server) = start_http_server(state.clone()).await;
    let response = http_request(
        address,
        "POST",
        &format!("/v1/cards/{id}/answer"),
        r#"{"option":null,"text":null,"note":null}"#,
    )
    .await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(response.body["error"], "finding answer needs an option");
    assert!(state.db.card(&id).unwrap().unwrap().1.is_none());
    server.abort();
}

#[tokio::test]
async fn dispatch_rejects_unknown_mode_before_touching_the_card() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:dispatch",
        serde_json::json!({"title": "Dispatch"}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    let id = card.id;
    let state = state(db, None);
    let (address, server) = start_http_server(state.clone()).await;
    let path = format!("/v1/cards/{id}/dispatch-new");
    let unknown = http_request(address, "POST", &path, r#"{"mode":"fix"}"#).await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
    assert_eq!(unknown.body["error"], "unknown mode");
    assert!(state.db.card(&id).unwrap().unwrap().1.is_none());
    let legacy = http_request(address, "POST", &path, r#"{"mode":"act"}"#).await;
    assert_eq!(legacy.status, StatusCode::BAD_REQUEST);
    assert_eq!(legacy.body["error"], "unknown mode");
    let missing = http_request(
        address,
        "POST",
        "/v1/cards/missing/dispatch-new",
        r#"{"mode":"goal"}"#,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    server.abort();
}

#[tokio::test]
async fn card_model_names_the_session_model() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let id = "done:report:1";
    db.insert_card(&pending_report(id, &[])).unwrap();
    let (address, server) = start_http_server(state(db, None)).await;
    let known = http_request(address, "GET", &format!("{}/model", card_path(id)), "").await;
    assert_eq!(known.status, StatusCode::OK);
    assert_eq!(known.body, serde_json::json!({"model": null}));
    let missing = http_request(address, "GET", "/v1/cards/missing/model", "").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.body["error"], "card not found");
    server.abort();
}

#[tokio::test]
async fn read_endpoints_reject_hostile_host() {
    let (address, server) =
        start_http_server(state(Db::open(Path::new(":memory:")).unwrap(), None)).await;
    for path in [
        "/v1/queue",
        "/v1/history",
        "/v1/cards/x/context",
        "/v1/panes/1/peek",
    ] {
        let response =
            http_request_with_headers(address, "GET", path, "", "evil.example", None, None).await;
        assert_eq!(response.status, StatusCode::FORBIDDEN, "{path}");
    }
    server.abort();
}
#[tokio::test]
async fn optional_body_posts_require_valid_host_origin_and_json_content_type() {
    let (address, server) =
        start_http_server(state(Db::open(Path::new(":memory:")).unwrap(), None)).await;
    let path = "/v1/cards/missing/dispatch-new";
    for (host, content_type, origin, expected) in [
        (
            "localhost",
            Some("application/json"),
            Some("https://evil.example"),
            StatusCode::FORBIDDEN,
        ),
        (
            "evil.example",
            Some("application/json"),
            None,
            StatusCode::FORBIDDEN,
        ),
        ("localhost", None, None, StatusCode::UNSUPPORTED_MEDIA_TYPE),
        (
            "localhost",
            Some("text/plain"),
            None,
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
    ] {
        let response =
            http_request_with_headers(address, "POST", path, "", host, content_type, origin).await;
        assert_eq!(response.status, expected);
    }
    let accepted = http_request_with_headers(
        address,
        "POST",
        path,
        "",
        "localhost",
        Some("application/json; charset=utf-8"),
        Some("http://localhost"),
    )
    .await;
    assert_eq!(accepted.status, StatusCode::BAD_REQUEST);
    server.abort();
}

#[tokio::test]
async fn plan_refinement_requires_nonempty_text_or_note_and_rejects_unknown_option() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let card = test_plan_card("%42");
    db.insert_card(&card).unwrap();
    let id = card.id.clone();
    let state = state(db, None);
    let (address, server) = start_http_server(state.clone()).await;
    let path = format!("/v1/cards/{id}/answer");
    let empty = http_request(address, "POST", &path, r#"{"option":1,"text":"  "}"#).await;
    assert_eq!(empty.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(empty.body["error"], "Refine requires nonempty text");
    let empty_note = http_request(address, "POST", &path, r#"{"option":1,"note":"  "}"#).await;
    assert_eq!(empty_note.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(empty_note.body["error"], "Refine requires nonempty text");
    let unknown = http_request(address, "POST", &path, r#"{"option":2}"#).await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(unknown.body["error"], "unknown plan option");
    assert!(state.db.card(&id).unwrap().unwrap().1.is_none());
    server.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn plan_answer_route_relays_approve_and_refine() {
    if run_with_fake_tmux_child("server::tests::plan_answer_route_relays_approve_and_refine") {
        return;
    }
    use std::os::unix::fs::PermissionsExt;

    let tmux = PathBuf::from(std::env::var_os("PATH").unwrap()).join("tmux");
    std::fs::write(
        &tmux,
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$TRIAGE_BUGHUNT_1792294661_TMUX_LOG.args"
pane=
for arg in "$@"; do
    case "$arg" in %*) pane=$arg ;; esac
done
state="$TRIAGE_BUGHUNT_1792294661_TMUX_LOG$pane"
case "$1" in
capture-pane)
    if [ -f "$state.picked" ]; then
        printf '⬢ Example Model · ◉ high · 🗺 Plan\n'
        exit 0
    fi
    printf '╭─ Plan Review ─╮\n'
    printf '├────────────────╮\n'
    printf '│ Plan mode - next step │\n'
    if [ -f "$state.left" ]; then
        printf '│ continue with  ◂ ◀ smol ▶  default  slow  ▸ │\n'
    else
        printf '│ continue with  ◂  smol  ◀ default ▶  slow  ▸ │\n'
    fi
    printf '│   ↳ Example Model │\n'
    if [ "$pane" = "%43" ]; then
        printf '│   Approve and execute │\n'
        printf '│   Approve and compact context │\n'
        printf '│   Approve and keep context (~8k / 1m) │\n'
        printf '│ ❯ Refine plan │\n'
    else
        printf '│ ❯ Approve and execute │\n'
        printf '│   Approve and compact context │\n'
        printf '│   Approve and keep context (~8k / 1m) │\n'
        printf '│   Refine plan │\n'
    fi
    printf '│   Save and quit │\n'
    printf '├────────────────╮\n'
    printf '│ ↑/↓ select · ⏎ confirm · ←/→ model · ⎋ cancel │\n'
    printf '╰────────────────╯\n'
    ;;
send-keys)
    case " $* " in *" Left "*) : > "$state.left" ;; esac
    case " $* " in *" Enter "*) : > "$state.picked" ;; esac
    ;;
esac
"#,
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&tmux).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&tmux, permissions).unwrap();

    let db = Db::open(Path::new(":memory:")).unwrap();
    let approve = test_plan_card("%42");
    let refine = test_plan_card("%43");
    db.insert_card(&approve).unwrap();
    db.insert_card(&refine).unwrap();
    let state = state(db, None);
    let (address, server) = start_http_server(state.clone()).await;
    let approved = http_request(
        address,
        "POST",
        &format!("/v1/cards/{}/answer", approve.id),
        r#"{"option":0}"#,
    )
    .await;
    let refined = http_request(
        address,
        "POST",
        &format!("/v1/cards/{}/answer", refine.id),
        r#"{"option":1,"text":"Add rollback step"}"#,
    )
    .await;
    let mut args = std::env::var_os("TRIAGE_BUGHUNT_1792294661_TMUX_LOG").unwrap();
    args.push(".args");
    let log = std::fs::read_to_string(args).unwrap();
    let approve_swipe = state.db.card(&approve.id).unwrap().unwrap().1.unwrap();
    let refine_swipe = state.db.card(&refine.id).unwrap().unwrap().1.unwrap();

    assert_eq!(approved.status, StatusCode::OK);
    assert_eq!(refined.status, StatusCode::OK);
    // Approve names no model, which moves the slider onto the smol role first.
    let to_smol = log.find("send-keys -t %42 Left").unwrap();
    assert!(to_smol < log.find("send-keys -t %42 Enter").unwrap(), "{log}");
    assert_eq!(approve_swipe.text.as_deref(), Some("@smol"));
    assert!(!log.contains("Escape"), "{log}");
    let pick = log.find("send-keys -t %43 Enter").unwrap();
    let note = log
        .find("send-keys -t %43 -l -- Add rollback step")
        .unwrap();
    let submit = note + log[note..].find("send-keys -t %43 Enter").unwrap();
    assert!(pick < note && note < submit, "{log}");
    assert_eq!(approve_swipe.option, Some(0));
    assert_eq!(refine_swipe.option, Some(1));
    assert_eq!(refine_swipe.text.as_deref(), Some("Add rollback step"));
    server.abort();
}

#[tokio::test]
async fn plan_cards_appear_in_queue_counts_and_history() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let queued = test_plan_card("%42");
    let completed = test_plan_card("%43");
    db.insert_card(&queued).unwrap();
    db.insert_card(&completed).unwrap();
    let state = state(db, None);
    state
        .db
        .swipe(&Swipe {
            card: completed.id.clone(),
            action: "done".to_owned(),
            option: Some(0),
            text: None,
            note: None,
            draft: None,
            until_ms: None,
            reason: Some("typed".to_owned()),
            at_ms: crate::events::now_ms(),
        })
        .unwrap();
    let (address, server) = start_http_server(state).await;

    let queue = http_request(address, "GET", "/v1/queue", "").await;
    assert_eq!(queue.body["counts"]["plan"], 1);
    assert!(
        queue.body["cards"]
            .as_array()
            .unwrap()
            .iter()
            .any(|card| { card["id"].as_str() == Some(queued.id.as_str()) })
    );
    let history = http_request(address, "GET", "/v1/history?limit=50", "").await;
    assert!(
        history.body["cards"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| {
                entry["card"]["id"].as_str() == Some(completed.id.as_str())
                    && entry["card"]["kind"].as_str() == Some("plan")
            })
    );
    server.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn plan_into_dispatch_plans_with_the_requested_model() {
    if run_with_fake_tmux_child("server::tests::plan_into_dispatch_plans_with_the_requested_model")
    {
        return;
    }
    use std::os::unix::fs::PermissionsExt;

    let tmux = PathBuf::from(std::env::var_os("PATH").unwrap()).join("tmux");
    std::fs::write(
        &tmux,
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$TRIAGE_BUGHUNT_1792294661_TMUX_LOG.args"
case "$1" in
list-panes) printf '' ;;
esac
"#,
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&tmux).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&tmux, permissions).unwrap();

    let directory = TestDir::new("triage-plan-into-chosen");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:plan-into-model",
        serde_json::json!({"title": "Plan into with the requested model"}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    let state = state_with(
        db,
        crate::cards::Launch {
            session: None,
            model: Some("provider/daemon-model".to_owned()),
            thinking: None,
            ..crate::cards::Launch::default()
        },
    );
    let (address, server) = start_http_server(state).await;
    let response = http_request(
        address,
        "POST",
        &format!("/v1/cards/{}/dispatch-new", card.id),
        r#"{"mode":"plan-into","model":"provider/chosen","executor":"provider/executor","executor_thinking":"high"}"#,
    )
    .await;
    let mut args = std::env::var_os("TRIAGE_BUGHUNT_1792294661_TMUX_LOG").unwrap();
    args.push(".args");
    let launch = std::fs::read_to_string(&args)
        .unwrap()
        .lines()
        .find(|line| line.starts_with("new-window"))
        .unwrap()
        .to_owned();
    assert_eq!(response.status, StatusCode::OK);
    assert!(
        launch.contains("--model=provider/chosen --plan=provider/chosen"),
        "{launch}"
    );
    assert!(
        launch.contains("--plan-yolo --plan-yolo-into=provider/executor:high '# Plan into: Plan into with the requested model' @'"),
        "{launch}"
    );
    assert!(!launch.contains("provider/daemon-model"), "{launch}");
    server.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn working_route_lists_spinning_panes_and_dsh_runs_but_no_waiting_pane() {
    if run_with_fake_tmux_child(
        "server::tests::working_route_lists_spinning_panes_and_dsh_runs_but_no_waiting_pane",
    ) {
        return;
    }
    use std::os::unix::fs::PermissionsExt;

    let tmux = PathBuf::from(std::env::var_os("PATH").unwrap()).join("tmux");
    std::fs::write(
        &tmux,
        r#"#!/bin/sh
case "$1" in
list-panes)
  printf '%%11\tπ ⠋ Lead lanes\tomp\t/dev/pts/11\twork:1.0\t/tmp\twork\t80\t24\t0\t\n'
  printf '%%12\tπ > waiting\tomp\t/dev/pts/12\twork:2.0\t/tmp\twork\t80\t24\t0\t\n'
  ;;
esac
"#,
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&tmux).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&tmux, permissions).unwrap();

    let directory = TestDir::new("triage-working-route");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    std::fs::write(
        directory.0.join("triage.dsh-sessions.json"),
        r#"{"sessions":[{"run":"r1","phase":"executor","sid":"sid-1","cwd":"/tmp","brief":null,"attachment":null,"plan":null,"planner_sid":null,"executor_sid":null,"route":null,"effort":null,"turn":1,"delivery":"sent","stop_reason":null}]}"#,
    )
    .unwrap();
    let (address, server) = start_http_server(state(db, None)).await;
    let response = http_request(address, "GET", "/v1/working", "").await;
    assert_eq!(response.status, StatusCode::OK);
    let sessions = response.body["sessions"].as_array().unwrap();
    let uris: Vec<_> = sessions.iter().map(|session| session["uri"].as_str().unwrap()).collect();
    assert_eq!(uris, ["tmux://pane/%11", "dsh://session/sid-1"]);
    assert_eq!(sessions[0]["target"], "work:1.0");
    server.abort();
}

// The inbox asks for a new window from a report card, so the daemon must not type the brief
// into the session that just finished.
#[cfg(unix)]
#[tokio::test]
async fn new_window_dispatch_starts_a_window_from_a_waiting_pane() {
    if run_with_fake_tmux_child(
        "server::tests::new_window_dispatch_starts_a_window_from_a_waiting_pane",
    ) {
        return;
    }
    use std::os::unix::fs::PermissionsExt;

    let tmux = PathBuf::from(std::env::var_os("PATH").unwrap()).join("tmux");
    std::fs::write(
        &tmux,
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$TRIAGE_BUGHUNT_1792294661_TMUX_LOG.args"
case "$1" in
list-panes) printf '%%12\tπ > session\tomp\t/dev/pts/12\tsession:1.0\t/tmp\tsession\t80\t24\t0\t\n' ;;
new-window) printf '%%42\n' ;;
capture-pane) printf '────────────────\n' ;;
esac
"#,
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&tmux).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&tmux, permissions).unwrap();

    let directory = TestDir::new("triage-new-window-dispatch");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let mut card = test_plan_card("%12");
    card.id = "info-next-step".to_owned();
    card.kind = Kind::Info;
    card.star = crate::events::Star {
        action: "Add both as read collaborators.".to_owned(),
        ..crate::events::Star::default()
    };
    card.options = vec![crate::events::CardOption {
        label: "Acknowledge".to_owned(),
        ..crate::events::CardOption::default()
    }];
    db.insert_card(&card).unwrap();
    let (address, server) = start_http_server(state(db, None)).await;
    let response = http_request(
        address,
        "POST",
        &format!("/v1/cards/{}/dispatch-new", card.id),
        r#"{"mode":"goal","new_window":true}"#,
    )
    .await;
    let mut args = std::env::var_os("TRIAGE_BUGHUNT_1792294661_TMUX_LOG").unwrap();
    args.push(".args");
    let log = std::fs::read_to_string(args).unwrap();
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert!(
        log.lines().any(|line| line.starts_with("new-window ")),
        "the brief opened no window: {log}"
    );
    assert!(
        !log.lines().any(|line| line.starts_with("send-keys ")),
        "the brief was typed into the waiting pane: {log}"
    );
    assert!(
        response.body.is_null() || response.body.get("error").is_none(),
        "{:?}",
        response.body
    );
    server.abort();
}

// `dispatch-new` opens a session of its own even when the request leaves `new_window` unset.
// A waiting source pane never receives the brief.
#[cfg(unix)]
#[tokio::test]
async fn dispatch_new_route_opens_a_window_even_without_new_window() {
    if run_with_fake_tmux_child(
        "server::tests::dispatch_new_route_opens_a_window_even_without_new_window",
    ) {
        return;
    }
    use std::os::unix::fs::PermissionsExt;

    let tmux = PathBuf::from(std::env::var_os("PATH").unwrap()).join("tmux");
    std::fs::write(
        &tmux,
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$TRIAGE_BUGHUNT_1792294661_TMUX_LOG.args"
case "$1" in
list-panes) printf '%%12\tπ > session\tomp\t/dev/pts/12\tsession:1.0\t/tmp\tsession\t80\t24\t0\t\n' ;;
new-window) printf '%%42\n' ;;
capture-pane) printf '────────────────\n' ;;
esac
"#,
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&tmux).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&tmux, permissions).unwrap();

    let directory = TestDir::new("triage-dispatch-new-route");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let mut card = test_plan_card("%12");
    card.id = "info-dispatch-new".to_owned();
    card.kind = Kind::Info;
    card.star = crate::events::Star {
        action: "Add both as read collaborators.".to_owned(),
        ..crate::events::Star::default()
    };
    card.options = vec![crate::events::CardOption {
        label: "Acknowledge".to_owned(),
        ..crate::events::CardOption::default()
    }];
    db.insert_card(&card).unwrap();
    let (address, server) = start_http_server(state(db, None)).await;
    let response = http_request(
        address,
        "POST",
        &format!("/v1/cards/{}/dispatch-new", card.id),
        r#"{"mode":"goal"}"#,
    )
    .await;
    let mut args = std::env::var_os("TRIAGE_BUGHUNT_1792294661_TMUX_LOG").unwrap();
    args.push(".args");
    let log = std::fs::read_to_string(args).unwrap();
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert!(
        log.lines().any(|line| line.starts_with("new-window ")),
        "dispatch-new opened no window: {log}"
    );
    assert!(
        !log.lines().any(|line| line.starts_with("send-keys ")),
        "dispatch-new typed the brief into the waiting pane: {log}"
    );
    server.abort();
}

#[tokio::test]
async fn dispatch_defaults_to_the_selected_engines_mode() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:dispatch-default-mode",
        serde_json::json!({"title": "Dispatch"}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    let id = card.id.clone();
    let state = state_with(
        db,
        crate::cards::Launch {
            engine: crate::cards::Engine::Ompsdk,
            ..crate::cards::Launch::default()
        },
    );
    let (address, server) = start_http_server(state.clone()).await;
    let response = http_request(
        address,
        "POST",
        &format!("/v1/cards/{id}/dispatch-new"),
        r#"{"executor":"x; rm -rf ~"}"#,
    )
    .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);
    assert_eq!(response.body["error"], "invalid model x; rm -rf ~");
    assert!(state.db.card(&id).unwrap().unwrap().1.is_none());
    server.abort();
}

#[tokio::test]
async fn dispatch_rejects_executor_outside_plan_into_and_bad_launch_choices() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:dispatch-models",
        serde_json::json!({"title": "Dispatch"}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    let id = card.id;
    let state = state(db, None);
    let (address, server) = start_http_server(state.clone()).await;
    let path = format!("/v1/cards/{id}/dispatch-new");
    let outside = http_request(
        address,
        "POST",
        &path,
        r#"{"mode":"goal","executor":"provider/x"}"#,
    )
    .await;
    assert_eq!(outside.status, StatusCode::BAD_REQUEST);
    assert_eq!(outside.body["error"], "executor needs mode plan-into");
    let bad = http_request(
        address,
        "POST",
        &path,
        r#"{"mode":"plan-into","executor":"x; rm -rf ~"}"#,
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.body["error"], "invalid model x; rm -rf ~");
    let thinking = http_request(
        address,
        "POST",
        &path,
        r#"{"mode":"goal","thinking":"sideways"}"#,
    )
    .await;
    assert_eq!(thinking.status, StatusCode::BAD_REQUEST);
    assert_eq!(thinking.body["error"], "unknown thinking level sideways");
    let effort_outside = http_request(
        address,
        "POST",
        &path,
        r#"{"mode":"goal","executor_thinking":"low"}"#,
    )
    .await;
    assert_eq!(effort_outside.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        effort_outside.body["error"],
        "executor thinking needs mode plan-into"
    );
    let bad_effort = http_request(
        address,
        "POST",
        &path,
        r#"{"mode":"plan-into","executor":"provider/executor","executor_thinking":"sideways"}"#,
    )
    .await;
    assert_eq!(bad_effort.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        bad_effort.body["error"],
        "unknown execution thinking level sideways"
    );
    assert!(state.db.card(&id).unwrap().unwrap().1.is_none());
    server.abort();
}
#[cfg(unix)]
#[tokio::test]
async fn finding_answer_launches_with_requested_mode_model_and_thinking() {
    if run_with_fake_tmux_child(
        "server::tests::finding_answer_launches_with_requested_mode_model_and_thinking",
    ) {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let tmux = PathBuf::from(std::env::var_os("PATH").unwrap()).join("tmux");
    std::fs::write(
        &tmux,
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$TRIAGE_BUGHUNT_1792294661_TMUX_LOG.args"
case "$1" in list-panes) printf '' ;; esac
"#,
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&tmux).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&tmux, permissions).unwrap();
    let directory = TestDir::new("triage-finding-launch-choices");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let card = card_from_event(&event(
        crate::events::T_FINDING,
        "urn:test:finding-launch-choices",
        serde_json::json!({"title": "Finding launch choices", "options": [{"label": "Do as recommended"}]}),
    )).unwrap();
    db.insert_card(&card).unwrap();
    let state = state_with(
        db,
        crate::cards::Launch {
            session: Some("triage".to_owned()),
            model: None,
            thinking: None,
            ..crate::cards::Launch::default()
        },
    );
    let (address, server) = start_http_server(state.clone()).await;
    let path = format!("/v1/cards/{}/answer", card.id);
    let response = http_request(
        address,
        "POST",
        &path,
        r#"{"option":0,"mode":"goal","model":"provider/chosen","thinking":"high"}"#,
    )
    .await;
    let mut args_path = std::env::var_os("TRIAGE_BUGHUNT_1792294661_TMUX_LOG").unwrap();
    args_path.push(".args");
    let launch = std::fs::read_to_string(&args_path).unwrap();
    assert_eq!(response.status, StatusCode::OK);
    assert!(
        launch
            .contains("--model=provider/chosen --plan=provider/chosen:high --thinking=high --goal"),
        "{launch}"
    );
    assert!(state.db.card(&card.id).unwrap().unwrap().1.is_some());
    server.abort();
}

// An Investigate option briefs a read-only check, unless its direction asks for the fix.
#[cfg(unix)]
#[tokio::test]
async fn an_investigate_option_checks_and_a_ship_the_fix_direction_acts() {
    if run_with_fake_tmux_child(
        "server::tests::an_investigate_option_checks_and_a_ship_the_fix_direction_acts",
    ) {
        return;
    }
    for (name, option, label, holds, lacks) in [
        (
            "checks",
            serde_json::json!({"label": "Investigate first"}),
            "Goal + Investigate",
            "Investigate and answer.",
            "If this is a bug",
        ),
        (
            "acts",
            serde_json::json!({
                "label": "Investigate",
                "direction": "Diagnose it and either ship the fix or record why.",
            }),
            "Goal",
            "If this is a bug",
            "Investigate and answer.",
        ),
    ] {
        let directory = TestDir::new(&format!("triage-investigate-option-{name}"));
        let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
        let card = card_from_event(&event(
            crate::events::T_FINDING,
            &format!("urn:test:investigate-{name}"),
            serde_json::json!({"title": "Investigate option", "options": [option]}),
        ))
        .unwrap();
        db.insert_card(&card).unwrap();
        let state = state(db, Some("triage"));
        let (address, server) = start_http_server(state.clone()).await;
        let response = http_request(
            address,
            "POST",
            &format!("/v1/cards/{}/answer", card.id),
            r#"{"option":0,"mode":"goal"}"#,
        )
        .await;
        assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
        let swipe = state.db.card(&card.id).unwrap().unwrap().1.unwrap();
        assert_eq!(swipe.text.as_deref(), Some(label), "{name}");
        let brief = std::fs::read_dir(directory.0.join("briefs"))
            .unwrap()
            .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect::<String>();
        assert!(brief.contains(holds), "{name}: {brief}");
        assert!(!brief.contains(lacks), "{name}: {brief}");
        server.abort();
    }
}

#[tokio::test]
async fn finding_answer_rejects_unknown_mode_and_thinking_level() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let card = card_from_event(&event(
        crate::events::T_FINDING,
        "urn:test:finding-validation",
        serde_json::json!({"title": "Finding"}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    let id = card.id;
    let state = state(db, None);
    let (address, server) = start_http_server(state.clone()).await;
    let path = format!("/v1/cards/{id}/answer");
    let mode = http_request(address, "POST", &path, r#"{"option":0,"mode":"fix"}"#).await;
    assert_eq!(mode.status, StatusCode::BAD_REQUEST);
    assert_eq!(mode.body["error"], "unknown mode");
    let thinking = http_request(
        address,
        "POST",
        &path,
        r#"{"option":0,"thinking":"sideways"}"#,
    )
    .await;
    assert_eq!(thinking.status, StatusCode::BAD_REQUEST);
    assert_eq!(thinking.body["error"], "unknown thinking level sideways");
    assert!(state.db.card(&id).unwrap().unwrap().1.is_none());
    server.abort();
}

#[tokio::test]
async fn new_session_rejects_unknown_mode_and_executor_outside_plan_into() {
    let directory = TestDir::new("triage-session-mode-rejects");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let state = state(db, None);
    let (address, server) = start_http_server(state).await;
    let unknown = http_request(
        address,
        "POST",
        "/v1/sessions",
        r#"{"prompt":"Reply pong.","mode":"yolo"}"#,
    )
    .await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
    assert_eq!(unknown.body["error"], "unknown mode");
    let bogus_task = http_request(
        address,
        "POST",
        "/v1/sessions",
        r#"{"prompt":"Reply pong.","task":"fix"}"#,
    )
    .await;
    assert_eq!(bogus_task.status, StatusCode::UNPROCESSABLE_ENTITY);
    let legacy = http_request(
        address,
        "POST",
        "/v1/sessions",
        r#"{"prompt":"Reply pong.","mode":"investigate"}"#,
    )
    .await;
    assert_eq!(legacy.status, StatusCode::BAD_REQUEST);
    assert_eq!(legacy.body["error"], "unknown mode");
    let executor = http_request(
        address,
        "POST",
        "/v1/sessions",
        r#"{"prompt":"Reply pong.","mode":"goal","executor":"provider/x"}"#,
    )
    .await;
    assert_eq!(executor.status, StatusCode::BAD_REQUEST);
    assert_eq!(executor.body["error"], "executor needs mode plan-into");
    let bad = http_request(
        address,
        "POST",
        "/v1/sessions",
        r#"{"prompt":"Reply pong.","mode":"plan-into","executor":"x; rm -rf ~"}"#,
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let stale = http_request(
        address,
        "POST",
        "/v1/sessions",
        r#"{"prompt":"Reply pong.","plan":true}"#,
    )
    .await;
    assert_eq!(stale.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        stale.body["error"]
            .as_str()
            .is_some_and(|error| error.contains("unknown field `plan`")),
        "{:?}",
        stale.body
    );
    assert!(!directory.0.join("briefs").exists());
    server.abort();
}

#[tokio::test]
async fn new_session_rejects_the_removed_task_field() {
    let directory = TestDir::new("triage-session-rejects-task");
    let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
    let state = state(db, None);
    let (address, server) = start_http_server(state).await;
    let response = http_request(
        address,
        "POST",
        "/v1/sessions",
        r#"{"prompt":"Reply pong.","task":"fix"}"#,
    )
    .await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        response.body["error"]
            .as_str()
            .is_some_and(|error| error.contains("unknown field `task`")),
        "{:?}",
        response.body
    );
    assert!(!directory.0.join("briefs").exists());
    server.abort();
}

#[tokio::test]
async fn skip_and_later_reject_missing_or_nonqueued_cards() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let skipped = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:skip",
        serde_json::json!({"title": "Skip"}),
    ))
    .unwrap();
    let deferred = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:later",
        serde_json::json!({"title": "Later"}),
    ))
    .unwrap();
    db.insert_card(&skipped).unwrap();
    db.insert_card(&deferred).unwrap();
    let skipped_id = skipped.id;
    let deferred_id = deferred.id;
    let state = state(db, None);
    let (address, server) = start_http_server(state.clone()).await;
    for (path, body) in [
        ("/v1/cards/missing/skip".to_owned(), String::new()),
        (
            "/v1/cards/missing/later".to_owned(),
            r#"{"minutes":1}"#.to_owned(),
        ),
    ] {
        assert_eq!(
            http_request(address, "POST", &path, &body).await.status,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        http_request(address, "POST", &format!("/v1/cards/{skipped_id}/skip"), "")
            .await
            .status,
        StatusCode::OK,
    );
    let skipped_later = http_request(
        address,
        "POST",
        &format!("/v1/cards/{skipped_id}/later"),
        r#"{"minutes":1}"#,
    )
    .await;
    assert_eq!(skipped_later.status, StatusCode::CONFLICT);
    assert_eq!(skipped_later.body["error"], "card is not queued");
    let before = crate::events::now_ms();
    assert_eq!(
        http_request(
            address,
            "POST",
            &format!("/v1/cards/{deferred_id}/later"),
            "{}",
        )
        .await
        .status,
        StatusCode::OK,
    );
    let deferred_swipe = state.db.card(&deferred_id).unwrap().unwrap().1.unwrap();
    let until_ms = deferred_swipe.until_ms.unwrap();
    assert!(
        (before + 25 * 60_000..=crate::events::now_ms() + 25 * 60_000).contains(&until_ms),
        "Later without minutes defers 25 minutes: {until_ms}"
    );
    let deferred_skip = http_request(
        address,
        "POST",
        &format!("/v1/cards/{deferred_id}/skip"),
        "",
    )
    .await;
    assert_eq!(deferred_skip.status, StatusCode::CONFLICT);
    assert_eq!(deferred_skip.body["error"], "card is not queued");
    let current_swipe = state.db.card(&deferred_id).unwrap().unwrap().1.unwrap();
    assert_eq!(current_swipe.action, "later");
    assert_eq!(current_swipe.until_ms, deferred_swipe.until_ms);
    server.abort();
}

#[tokio::test]
async fn new_session_defaults_to_plan_into_on_every_engine() {
    for (name, engine) in [
        ("triage-session-default-mode", crate::cards::Engine::Ompsdk),
        ("triage-session-omp-default-mode", crate::cards::Engine::Omp),
    ] {
        let directory = TestDir::new(name);
        let db = Db::open(&directory.0.join("triage.sqlite")).unwrap();
        let state = state_with(
            db,
            crate::cards::Launch {
                engine,
                ..crate::cards::Launch::default()
            },
        );
        let (address, server) = start_http_server(state).await;
        // Only a plan-into start reads the executor, so this selector error proves the mode.
        let response = http_request(
            address,
            "POST",
            "/v1/sessions",
            r#"{"prompt":"Reply pong.","executor":"x; rm -rf ~"}"#,
        )
        .await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST, "{}", engine.name());
        assert_eq!(
            response.body["error"],
            "invalid model x; rm -rf ~",
            "{}",
            engine.name()
        );
        server.abort();
    }
}

#[tokio::test]
async fn concurrent_skip_and_later_only_accept_one_action() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:skip-later-race",
        serde_json::json!({"title": "Concurrent actions"}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    let id = card.id;
    let state = state(db, None);
    let (gate, mut arrivals) = prewrite_gate(&id);
    let (address, server) = start_http_server_with_prewrite_gate(state.clone(), gate.clone()).await;
    let before = state.db.version().unwrap();
    let skip = spawn_request(
        address,
        "POST",
        format!("/v1/cards/{id}/skip"),
        String::new(),
    );
    assert!(wait_for_gate_arrival(&mut arrivals, Duration::from_secs(5)).await);
    let later = spawn_request(
        address,
        "POST",
        format!("/v1/cards/{id}/later"),
        r#"{"minutes":1}"#.into(),
    );
    let _ = wait_for_gate_arrival(&mut arrivals, Duration::from_secs(1)).await;
    gate.release(2);
    let (skip, later) = tokio::join!(skip, later);
    let skip = skip.unwrap();
    let later = later.unwrap();
    assert_one_success_one_conflict(&skip, &later);
    assert_eq!(state.db.version().unwrap(), before + 1);
    let swipe = state.db.card(&id).unwrap().unwrap().1.unwrap();
    assert!(swipe.action == "skipped" || swipe.action == "later");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_info_ack_and_skip_only_write_once() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:info-skip-race",
        serde_json::json!({"title": "Acknowledge"}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    let id = card.id;
    let state = state(db, None);
    let (gate, mut arrivals) = prewrite_gate(&id);
    let (address, server) = start_http_server_with_prewrite_gate(state.clone(), gate.clone()).await;
    let before = state.db.version().unwrap();
    let skip = spawn_request(
        address,
        "POST",
        format!("/v1/cards/{id}/skip"),
        String::new(),
    );
    assert!(wait_for_gate_arrival(&mut arrivals, Duration::from_secs(5)).await);
    let mut answer = spawn_request(
        address,
        "POST",
        format!("/v1/cards/{id}/answer"),
        r#"{"option":0}"#.into(),
    );
    let early_answer = tokio::time::timeout(Duration::from_secs(1), &mut answer).await;
    gate.release(1);
    let answer = match early_answer {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => panic!("answer route failed: {error}"),
        Err(_) => answer.await.unwrap(),
    };
    let skip = skip.await.unwrap();
    assert_one_success_one_conflict(&answer, &skip);
    assert_eq!(state.db.version().unwrap(), before + 1);
    let swipe = state.db.card(&id).unwrap().unwrap().1.unwrap();
    assert!(swipe.action == "done" || swipe.action == "skipped");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_info_ack_and_later_only_write_once() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:info-later-race",
        serde_json::json!({"title": "Acknowledge"}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    let id = card.id;
    let state = state(db, None);
    let (gate, mut arrivals) = prewrite_gate(&id);
    let (address, server) = start_http_server_with_prewrite_gate(state.clone(), gate.clone()).await;
    let before = state.db.version().unwrap();
    let later = spawn_request(
        address,
        "POST",
        format!("/v1/cards/{id}/later"),
        r#"{"minutes":1}"#.into(),
    );
    assert!(wait_for_gate_arrival(&mut arrivals, Duration::from_secs(5)).await);
    let mut answer = spawn_request(
        address,
        "POST",
        format!("/v1/cards/{id}/answer"),
        r#"{"option":0}"#.into(),
    );
    let early_answer = tokio::time::timeout(Duration::from_secs(1), &mut answer).await;
    gate.release(1);
    let answer = match early_answer {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => panic!("answer route failed: {error}"),
        Err(_) => answer.await.unwrap(),
    };
    let later = later.await.unwrap();
    assert_one_success_one_conflict(&answer, &later);
    assert_eq!(state.db.version().unwrap(), before + 1);
    let swipe = state.db.card(&id).unwrap().unwrap().1.unwrap();
    assert!(swipe.action == "done" || swipe.action == "later");
    server.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_finding_answers_launch_one_window_and_conflict() {
    if run_with_fake_tmux_child(
        "server::tests::concurrent_finding_answers_launch_one_window_and_conflict",
    ) {
        return;
    }
    let directory = TestDir::new("triage-finding-answer");
    let database = directory.0.join("triage.sqlite");
    let db = Db::open(&database).unwrap();
    let card = card_from_event(&event(
        crate::events::T_FINDING,
        "urn:test:finding-race",
        serde_json::json!({"title": "Review", "options": [{"label": "Fix"}]}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    let id = card.id;
    let state = state(db, Some("triage-test"));
    let log = PathBuf::from(std::env::var_os("TRIAGE_BUGHUNT_1792294661_TMUX_LOG").unwrap());
    let mut arrivals_name = log.as_os_str().to_os_string();
    arrivals_name.push(".arrivals");
    let arrivals_path = PathBuf::from(arrivals_name);
    let mut release_name = log.as_os_str().to_os_string();
    release_name.push(".release");
    let release_path = PathBuf::from(release_name);
    create_fifo(&arrivals_path);
    create_fifo(&release_path);
    let mut arrivals = fifo_arrivals(&arrivals_path);
    let release = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&release_path)
        .unwrap();
    let before = state.db.version().unwrap();
    let (address, server) = start_http_server(state.clone()).await;
    let path = format!("/v1/cards/{id}/answer");
    let body = r#"{"option":0,"note":"race"}"#.to_owned();
    let first = spawn_request(address, "POST", path.clone(), body.clone());
    assert!(wait_for_gate_arrival(&mut arrivals, Duration::from_secs(5)).await);
    let second = spawn_request(address, "POST", path, body);
    let _ = wait_for_gate_arrival(&mut arrivals, Duration::from_secs(1)).await;
    drop(release);
    let (first, second) = tokio::join!(first, second);
    let first = first.unwrap();
    let second = second.unwrap();
    assert_one_success_one_conflict(&first, &second);
    assert_eq!(state.db.version().unwrap(), before + 2);
    let swipe = state.db.card(&id).unwrap().unwrap().1.unwrap();
    assert_eq!(swipe.action, "done");
    assert_eq!(swipe.reason.as_deref(), Some("launched %42"));
    let calls = std::fs::read_to_string(log).unwrap();
    assert_eq!(
        calls.lines().filter(|call| *call == "new-window").count(),
        1
    );
    server.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn poll_broadcasts_when_deferred_card_becomes_due() {
    if run_with_fake_tmux_child("server::tests::poll_broadcasts_when_deferred_card_becomes_due") {
        return;
    }
    let db = Db::open(Path::new(":memory:")).unwrap();
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:snooze-expiry",
        serde_json::json!({"title": "Due later"}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    let id = card.id.clone();
    db.swipe(&Swipe {
        card: id.clone(),
        action: "later".into(),
        option: None,
        text: None,
        note: None,
        draft: None,
        until_ms: Some(crate::events::now_ms() + 1_500),
        reason: None,
        at_ms: crate::events::now_ms(),
    })
    .unwrap();
    let (bus, mut updates) = tokio::sync::broadcast::channel(16);
    let state = Arc::new(AppState {
        db,
        bus,
        tracker: Mutex::new(crate::cards::Tracker::default()),
        ompsdk: Mutex::default(),
        launch: crate::cards::Launch::default(),
        allowed_hosts: Vec::new(),
        pinned_models: Vec::new(),
    });
    let server = tokio::spawn(super::serve(state.clone(), "127.0.0.1:0".parse().unwrap()));
    assert!(
        tokio::time::timeout(Duration::from_millis(500), updates.recv())
            .await
            .is_err(),
        "no queue update should arrive before snooze expiry",
    );
    let update = tokio::time::timeout(Duration::from_secs(5), updates.recv()).await;
    server.abort();
    assert!(matches!(update, Ok(Ok(_))));
    assert!(
        state
            .db
            .queue(crate::events::now_ms())
            .unwrap()
            .iter()
            .any(|card| card.id == id)
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn poll_broadcasts_a_card_written_outside_a_request() {
    if run_with_fake_tmux_child("server::tests::poll_broadcasts_a_card_written_outside_a_request") {
        return;
    }
    let (bus, mut updates) = tokio::sync::broadcast::channel(16);
    let state = Arc::new(AppState {
        db: Db::open(Path::new(":memory:")).unwrap(),
        bus,
        tracker: Mutex::new(crate::cards::Tracker::default()),
        ompsdk: Mutex::default(),
        launch: crate::cards::Launch::default(),
        allowed_hosts: Vec::new(),
        pinned_models: Vec::new(),
    });
    let server = tokio::spawn(super::serve(state.clone(), "127.0.0.1:0".parse().unwrap()));
    assert!(
        tokio::time::timeout(Duration::from_millis(1_500), updates.recv()).await.is_err(),
        "an idle queue sends no update",
    );
    // A dsh run posts its card from its own thread. No request handler broadcasts it.
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:background-card",
        serde_json::json!({"title": "Posted by a run"}),
    ))
    .unwrap();
    state.db.insert_card(&card).unwrap();
    let update = tokio::time::timeout(Duration::from_secs(5), updates.recv()).await;
    server.abort();
    assert!(matches!(update, Ok(Ok(_))));
}

#[tokio::test]
async fn history_limit_is_capped_at_500() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    for index in 0..501 {
        let card = card_from_event(&event(
            crate::events::T_INFO,
            &format!("urn:test:history-{index}"),
            serde_json::json!({"title": "History"}),
        ))
        .unwrap();
        db.insert_card(&card).unwrap();
        db.swipe(&Swipe {
            card: card.id,
            action: "done".into(),
            option: None,
            text: None,
            note: None,
            draft: None,
            until_ms: None,
            reason: None,
            at_ms: index,
        })
        .unwrap();
    }
    let (address, server) = start_http_server(state(db, None)).await;
    let response = http_request(
        address,
        "GET",
        &format!("/v1/history?limit={}", usize::MAX),
        "",
    )
    .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body["cards"].as_array().unwrap().len(), 500);
    server.abort();
}

#[tokio::test]
async fn reload_returns_handled_card_to_queue_as_a_fresh_copy() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:reload",
        serde_json::json!({"title": "Reload me"}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    db.swipe(&Swipe {
        card: card.id.clone(),
        action: "done".into(),
        option: None,
        text: None,
        note: None,
        draft: None,
        until_ms: None,
        reason: None,
        at_ms: 1,
    })
    .unwrap();
    let original_id = card.id;
    let (address, server) = start_http_server(state(db, None)).await;
    let path = format!("/v1/cards/{original_id}/reload");

    let first = http_request(address, "POST", &path, "").await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(first.body["ok"], true);
    let copy_id = first.body["card"].as_str().unwrap().to_owned();
    assert!(copy_id.starts_with(&format!("reload:{original_id}:")));

    let queue = http_request(address, "GET", "/v1/queue", "").await;
    let queued = queue.body["cards"].as_array().unwrap();
    let copy = queued
        .iter()
        .find(|card| card["id"] == copy_id)
        .expect("copy is queued");
    assert_eq!(copy["title"], "Reload me");
    assert_eq!(copy["priority"], card.priority);
    assert!(queued.iter().all(|card| card["id"] != original_id.as_str()));

    let history = http_request(address, "GET", "/v1/history", "").await;
    assert!(
        history.body["cards"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["card"]["id"] == original_id.as_str())
    );

    let second = http_request(address, "POST", &path, "").await;
    assert_eq!(second.status, StatusCode::CONFLICT);
    assert_eq!(second.body["error"], "card is already queued");

    let skip = http_request(address, "POST", &format!("/v1/cards/{copy_id}/skip"), "").await;
    assert_eq!(skip.status, StatusCode::OK);
    let third = http_request(address, "POST", &path, "").await;
    assert_eq!(third.status, StatusCode::OK);
    assert_ne!(third.body["card"].as_str().unwrap(), copy_id);

    let unknown = http_request(address, "POST", "/v1/cards/missing/reload", "").await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown.body["error"], "card not found");
    server.abort();
}

#[tokio::test]
async fn reload_refuses_record_only_finding_so_its_answer_stays_with_the_producer() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let card = card_from_event(&event_with_id(
        crate::events::T_FINDING,
        "urn:test:leadflow",
        "lf-reload.v1",
        serde_json::json!({"title": "Davies: confirm scope", "record_only": true, "options": [{"label": "Send"}, {"label": "Hold"}]}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    db.swipe(&Swipe {
        card: card.id.clone(),
        action: "done".into(),
        option: Some(0),
        text: None,
        note: None,
        draft: None,
        until_ms: None,
        reason: Some("recorded".into()),
        at_ms: 1,
    })
    .unwrap();
    let (address, server) = start_http_server(state(db, None)).await;
    let reloaded = http_request(address, "POST", &format!("/v1/cards/{}/reload", card.id), "").await;
    assert_eq!(reloaded.status, StatusCode::CONFLICT, "{}", reloaded.body);
    assert_eq!(reloaded.body["error"], "record-only requests are re-raised by their producer");
    let queue = http_request(address, "GET", "/v1/queue", "").await;
    assert!(queue.body["cards"].as_array().unwrap().is_empty());
    server.abort();
}

struct HistoryTraceGate {
    reached: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    resume: Mutex<std::sync::mpsc::Receiver<()>>,
    fired: std::sync::atomic::AtomicBool,
}

static HISTORY_TRACE_GATE: std::sync::LazyLock<Mutex<Option<Arc<HistoryTraceGate>>>> =
    std::sync::LazyLock::new(|| Mutex::new(None));

fn history_trace_slot() -> &'static Mutex<Option<Arc<HistoryTraceGate>>> {
    &HISTORY_TRACE_GATE
}

fn pause_after_history_rows(event: rusqlite::trace::TraceEvent<'_>) {
    let rusqlite::trace::TraceEvent::Profile(statement, _) = event else {
        return;
    };
    if !statement.sql().starts_with("SELECT s.rowid, c.data, s.data") {
        return;
    }
    let gate = history_trace_slot().lock().unwrap().clone();
    let Some(gate) = gate else {
        return;
    };
    if gate.fired.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    if let Some(reached) = gate.reached.lock().unwrap().take() {
        let _ = reached.send(());
    }
    let _ = gate.resume.lock().unwrap().recv();
}

struct HistoryTraceGuard<'a> {
    db: &'a Db,
    resume: std::sync::mpsc::SyncSender<()>,
}

impl Drop for HistoryTraceGuard<'_> {
    fn drop(&mut self) {
        let _ = self.resume.send(());
        *history_trace_slot().lock().unwrap() = None;
        self.db
            .conn
            .lock()
            .unwrap()
            .trace_v2(rusqlite::trace::TraceEventCodes::empty(), None);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn history_count_and_rows_use_one_snapshot() {
    let directory = TestDir::new("triage-history-snapshot");
    let database = directory.0.join("triage.sqlite");
    let db = Db::open(&database).unwrap();
    let card = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:history-snapshot",
        serde_json::json!({"title": "Snapshot"}),
    ))
    .unwrap();
    db.insert_card(&card).unwrap();
    db.swipe(&Swipe {
        card: card.id.clone(),
        action: "done".into(),
        option: None,
        text: None,
        note: None,
        draft: None,
        until_ms: None,
        reason: None,
        at_ms: 900,
    })
    .unwrap();
    let writer = Db::open(db.path()).unwrap();
    let state = state(db, None);
    let (address, server) = start_http_server(state.clone()).await;
    let (reached_sender, reached_receiver) = tokio::sync::oneshot::channel();
    let (resume_sender, resume_receiver) = std::sync::mpsc::sync_channel(1);
    *history_trace_slot().lock().unwrap() = Some(Arc::new(HistoryTraceGate {
        reached: Mutex::new(Some(reached_sender)),
        resume: Mutex::new(resume_receiver),
        fired: std::sync::atomic::AtomicBool::new(false),
    }));
    state.db.conn.lock().unwrap().trace_v2(
        rusqlite::trace::TraceEventCodes::SQLITE_TRACE_PROFILE,
        Some(pause_after_history_rows),
    );
    let trace_guard = HistoryTraceGuard {
        db: &state.db,
        resume: resume_sender.clone(),
    };
    let request = tokio::spawn(http_request(
        address,
        "GET",
        "/v1/history?limit=50&today_start_ms=1000&today_end_ms=2000",
        "",
    ));
    tokio::time::timeout(Duration::from_secs(5), reached_receiver)
        .await
        .expect("history rows SELECT did not reach trace seam")
        .unwrap();
    writer
        .swipe(&Swipe {
            card: card.id,
            action: "done".into(),
            option: None,
            text: None,
            note: None,
            draft: None,
            until_ms: None,
            reason: None,
            at_ms: 1_100,
        })
        .unwrap();
    resume_sender.send(()).unwrap();
    let response = request.await.unwrap();
    drop(trace_guard);
    assert_eq!(response.status, StatusCode::OK);
    let body = response.body;
    assert_eq!(body["cards"][0]["swipe"]["at_ms"], 900);
    assert_eq!(body["today_count"], 0);
    server.abort();
}

#[tokio::test]
async fn models_answers_immediately_while_the_first_load_runs() {
    let _load_in_flight = super::MODELS.write().unwrap();
    drop(_load_in_flight);
    let response = tokio::time::timeout(
        Duration::from_secs(1),
        super::models(
            axum::extract::State(state(Db::open(Path::new(":memory:")).unwrap(), None)),
            axum::extract::Query(super::ModelsQuery { engine: None }),
        ),
    )
    .await
    .expect("models endpoint must answer while the catalog load runs");
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(parsed["models"], serde_json::json!([]));
    assert_eq!(parsed["execution_models"], serde_json::json!([]));
}

#[cfg(unix)]
#[test]
fn models_reload_only_when_omp_config_changes() {
    if run_with_fake_tmux_child("server::tests::models_reload_only_when_omp_config_changes") {
        return;
    }
    use std::os::unix::fs::PermissionsExt;

    let agent = TestDir::new("triage-omp-agent");
    let catalog = agent.0.join("catalog.json");
    let config = agent.0.join("config.yml");
    // The child's PATH holds only the fake bin directory, so the fake omp calls cat by absolute path.
    let omp = PathBuf::from(std::env::var_os("PATH").unwrap()).join("omp");
    std::fs::write(
        &omp,
        format!(
            r#"#!/bin/sh
case "$*" in
"models --json") /bin/cat '{catalog}' ;;
"config get "*) printf '%s\n' '{{"value":null}}' ;;
*) exit 1 ;;
esac
"#,
            catalog = catalog.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&omp, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(&config, "modelRoles: {}\n").unwrap();
    let serve_catalog = |selector: &str| {
        std::fs::write(
            &catalog,
            format!(r#"{{"models":[{{"selector":"{selector}","name":"Model"}}]}}"#),
        )
        .unwrap();
    };
    let snapshot = || -> Vec<String> {
        super::MODELS
            .read()
            .unwrap()
            .models
            .iter()
            .map(|model| model.selector.clone())
            .collect()
    };
    let mut loaded = None;

    serve_catalog("provider/old");
    assert!(super::refresh_models(Some(agent.0.as_path()), &mut loaded));
    assert_eq!(snapshot(), ["provider/old"]);

    serve_catalog("provider/new");
    assert!(
        !super::refresh_models(Some(agent.0.as_path()), &mut loaded),
        "an unchanged omp config must not rerun the slow catalog load"
    );
    assert_eq!(snapshot(), ["provider/old"]);

    std::fs::File::options()
        .write(true)
        .open(&config)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + Duration::from_secs(10))
        .unwrap();
    assert!(
        super::refresh_models(Some(agent.0.as_path()), &mut loaded),
        "a changed omp config must reload the catalog"
    );
    assert_eq!(snapshot(), ["provider/new"]);
}
#[cfg(unix)]
#[test]
fn models_retries_failed_loads_without_another_config_change() {
    if run_with_fake_tmux_child(
        "server::tests::models_retries_failed_loads_without_another_config_change",
    ) {
        return;
    }
    use std::os::unix::fs::PermissionsExt;

    let agent = TestDir::new("triage-omp-retry");
    let catalog = agent.0.join("catalog.json");
    let fail_models = agent.0.join("fail-models");
    let fail_cycle = agent.0.join("fail-cycle");
    let config = agent.0.join("config.yml");
    let omp = PathBuf::from(std::env::var_os("PATH").unwrap()).join("omp");
    std::fs::write(
        &omp,
        format!(
            r#"#!/bin/sh
case "$*" in
"models --json")
  if [ -f '{fail_models}' ]; then exit 1; fi
  /bin/cat '{catalog}'
  ;;
"config get modelRoles --json") printf '%s\n' '{{"value":{{"smol":"provider/b","default":"provider/a"}}}}' ;;
"config get enabledModels --json") printf '%s\n' '{{"value":[]}}' ;;
"config get cycleOrder --json")
  if [ -f '{fail_cycle}' ]; then printf '%s\n' 'not json'; else printf '%s\n' '{{"value":["smol","default"]}}'; fi
  ;;
*) exit 1 ;;
esac
"#,
            catalog = catalog.display(),
            fail_models = fail_models.display(),
            fail_cycle = fail_cycle.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&omp, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(&config, "modelRoles: {}\n").unwrap();
    std::fs::write(
        &catalog,
        r#"{"models":[{"selector":"provider/a","name":"Alpha"},{"selector":"provider/b","name":"Beta"},{"selector":"provider/recovered","name":"Recovered model"}]}"#,
    )
    .unwrap();

    let snapshot = || {
        let catalog = super::MODELS.read().unwrap();
        (
            catalog
                .models
                .iter()
                .map(|model| model.selector.clone())
                .collect::<Vec<_>>(),
            catalog
                .execution_models
                .iter()
                .map(|model| model.selector.clone())
                .collect::<Vec<_>>(),
        )
    };
    let mut loaded = None;

    std::fs::write(&fail_models, "fail").unwrap();
    std::fs::write(&fail_cycle, "fail").unwrap();
    assert!(super::refresh_models(Some(agent.0.as_path()), &mut loaded));
    assert!(loaded.is_none());
    assert_eq!(
        snapshot(),
        (
            vec!["@default".to_owned(), "@smol".to_owned()],
            Vec::<String>::new()
        )
    );

    std::fs::remove_file(&fail_models).unwrap();
    std::fs::remove_file(&fail_cycle).unwrap();
    assert!(super::refresh_models(Some(agent.0.as_path()), &mut loaded));
    assert_eq!(
        snapshot(),
        (
            vec![
                "@default".to_owned(),
                "@smol".to_owned(),
                "provider/a".to_owned(),
                "provider/b".to_owned(),
                "provider/recovered".to_owned()
            ],
            vec!["@smol".to_owned(), "@default".to_owned()]
        )
    );

    std::fs::File::options()
        .write(true)
        .open(&config)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + Duration::from_secs(10))
        .unwrap();
    std::fs::write(&fail_cycle, "fail").unwrap();
    assert!(super::refresh_models(Some(agent.0.as_path()), &mut loaded));
    assert!(snapshot().1.is_empty());
    std::fs::remove_file(&fail_cycle).unwrap();
    assert!(super::refresh_models(Some(agent.0.as_path()), &mut loaded));
    assert_eq!(snapshot().1, ["@smol", "@default"]);

    std::fs::write(
        &catalog,
        r#"{"models":[{"selector":"provider/not-reloaded","name":"Stale by design"}]}"#,
    )
    .unwrap();
    assert!(!super::refresh_models(Some(agent.0.as_path()), &mut loaded));
    assert!(snapshot().0.contains(&"provider/recovered".to_owned()));
}
#[test]
fn pane_directories_list_each_directory_once_most_shared_first() {
    assert_eq!(
        super::pane_directories([
            "/srv/b", "/srv/a", "", "/srv/c", "/srv/c", "/srv/b", "/srv/d", "/srv/c"
        ]),
        ["/srv/c", "/srv/b", "/srv/a", "/srv/d"]
    );
}







#[tokio::test]
async fn models_refuse_an_unknown_engine() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let response = super::models(
        axum::extract::State(state(db, None)),
        axum::extract::Query(super::ModelsQuery {
            engine: Some("bogus".to_owned()),
        }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn omp_and_ompsdk_models_name_the_daemon_launch_defaults() {
    let launch = crate::cards::Launch {
        engine: crate::cards::Engine::Ompsdk,
        model: Some("@opus".to_owned()),
        thinking: Some("xhigh".to_owned()),
        executor: Some("provider/executor".to_owned()),
        ..crate::cards::Launch::default()
    };
    let state = state_with(Db::open(Path::new(":memory:")).unwrap(), launch);
    for engine in ["ompsdk", "omp"] {
        let response = super::models(
            axum::extract::State(state.clone()),
            axum::extract::Query(super::ModelsQuery {
                engine: Some(engine.to_owned()),
            }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(body["engine"], engine);
        assert_eq!(body["default"], "@opus", "{engine} names the daemon model");
        assert_eq!(
            body["default_thinking"], "xhigh",
            "{engine} names the daemon level"
        );
        assert_eq!(body["default_mode"], "plan-into", "{engine} default mode");
        assert_eq!(
            body["default_executor"], "provider/executor",
            "{engine} default executor"
        );
    }
}


#[test]
fn engine_switch_between_omp_and_ompsdk_keeps_the_daemon_model_and_level() {
    let mut launch = crate::cards::Launch {
        model: Some("@opus".to_owned()),
        thinking: Some("xhigh".to_owned()),
        ..crate::cards::Launch::default()
    };
    super::apply_launch_choices(&mut launch, Some("ompsdk"), None, None).unwrap();
    assert_eq!(launch.engine, crate::cards::Engine::Ompsdk);
    assert_eq!(launch.model.as_deref(), Some("@opus"));
    assert_eq!(launch.thinking.as_deref(), Some("xhigh"));
}

#[test]
fn engine_switch_to_dsh_drops_the_omp_model_level_and_executor() {
    let mut launch = crate::cards::Launch {
        model: Some("@opus".to_owned()),
        thinking: Some("xhigh".to_owned()),
        executor: Some("@execution".to_owned()),
        ..crate::cards::Launch::default()
    };
    super::apply_launch_choices(&mut launch, Some("dsh"), None, None).unwrap();
    assert_eq!(launch.engine, crate::cards::Engine::Dsh);
    assert_eq!(launch.model, None);
    assert_eq!(launch.thinking, None);
    assert_eq!(launch.executor, None);
}

#[test]
fn engine_switch_refuses_an_unknown_engine() {
    let mut launch = crate::cards::Launch::default();
    assert_eq!(
        super::apply_launch_choices(&mut launch, Some("bogus"), None, None),
        Err("unknown engine bogus".to_owned())
    );
    assert_eq!(launch.engine, crate::cards::Engine::Omp);
}

#[tokio::test]
async fn new_session_refuses_a_bad_mode_before_it_waits_for_the_launch() {
    let db = Db::open(
        &TestDir::new("triage-session-bad-mode")
            .0
            .join("triage.sqlite"),
    )
    .unwrap();
    let state = state(db, None);
    let (address, server) = start_http_server(Arc::clone(&state)).await;
    let response = http_request(
        address,
        "POST",
        "/v1/sessions",
        r#"{"prompt":"Reply pong.","engine":"omp","mode":"plan","executor_thinking":"max"}"#,
    )
    .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        response.body["error"],
        "executor thinking needs mode plan-into"
    );
    server.abort();
}



#[tokio::test]
async fn cli_route_refuses_cards_without_a_session_of_the_daemon() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let mut omp = card_from_event(&event(
        crate::events::T_INFO,
        "urn:test:cli-omp",
        serde_json::json!({"title": "Report"}),
    ))
    .unwrap();
    omp.source.uri = "omp://session/x".to_owned();
    db.insert_card(&omp).unwrap();
    let state = state(db, None);
    let (address, server) = start_http_server(state.clone()).await;
    let plain = http_request(address, "POST", &format!("/v1/cards/{}/cli", omp.id), "{}").await;
    assert_eq!(plain.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(plain.body["error"], "card has no ompsdk or dsh session");
    server.abort();
}

#[tokio::test]
async fn models_serve_the_omp_catalog_for_the_ompsdk_engine() {
    if run_with_fake_tmux_child("server::tests::models_serve_the_omp_catalog_for_the_ompsdk_engine")
    {
        return;
    }
    {
        let mut catalog = super::MODELS.write().unwrap();
        let one = super::Model {
            selector: "provider/one".to_owned(),
            name: "One".to_owned(),
            level: None,
            efforts: None,
        };
        catalog.models = vec![one.clone()];
        catalog.execution_models = vec![one];
    }
    let response = super::models(
        axum::extract::State(state(Db::open(Path::new(":memory:")).unwrap(), None)),
        axum::extract::Query(super::ModelsQuery {
            engine: Some("ompsdk".to_owned()),
        }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["engine"], "ompsdk");
    assert_eq!(body["models"][0]["selector"], "provider/one");
    assert_eq!(body["execution_models"][0]["selector"], "provider/one");
    assert_eq!(
        body["thinking"],
        serde_json::json!(crate::cards::THINKING_LEVELS)
    );
}

#[test]
fn other_engines_keep_their_own_model_selectors() {
    let mut launch = crate::cards::Launch::default();
    super::apply_launch_choices(&mut launch, Some("omp"), Some("bedrock-mantle/openai.gpt-6-luna"), None).unwrap();
    assert_eq!(launch.model.as_deref(), Some("bedrock-mantle/openai.gpt-6-luna"));
}

#[tokio::test]
async fn a_write_whose_client_leaves_still_finishes_and_tells_every_client() {
    use tokio::io::AsyncWriteExt;
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let card = card_from_event(&event(crate::events::T_INFO, "urn:test:gone", serde_json::json!({"title": "Gone"}))).unwrap();
    db.insert_card(&card).unwrap();
    let state = state(db, None);
    let mut updates = state.bus.subscribe();
    let (gate, mut arrived) = prewrite_gate(&card.id);
    let (address, server) = start_http_server_with_prewrite_gate(state.clone(), gate.clone()).await;
    let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
    let request = format!("POST /v1/cards/{}/skip HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n", card.id);
    client.write_all(request.as_bytes()).await.unwrap();
    arrived.recv().await.unwrap();
    drop(client);
    // Lets the server see the closed socket before the write goes on.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    gate.release(1);
    tokio::time::timeout(std::time::Duration::from_secs(5), updates.recv())
        .await
        .expect("no queue update reached the other clients")
        .unwrap();
    assert!(state.db.queue(crate::events::now_ms()).unwrap().is_empty());
    server.abort();
}

