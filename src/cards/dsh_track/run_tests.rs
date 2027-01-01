//! Runs against fake dsh children, which are shell scripts that speak the frames a test needs.

use super::*;
use crate::cards::{Engine, Start};

const PLAN: &str = "Step one.\nStep two.\nTRIAGE_PLAN_READY";
const REPORT: &str = "ENVOY_STATUS: complete\nR: All done.\nRecommended action: none";
const QUESTIONS: &str = r#"[{"id":"color","header":"Color","question":"Which color?","options":[{"label":"Red"},{"label":"Blue"}]}]"#;

/// Write the route overlay every phase starts with. The fake children ignore its contents.
fn overlays(dir: &Path) {
    std::fs::write(
        dir.join(OVERLAY),
        r#"[{"id":"llm-pi-ai","config":{"providers":{
            "magpie":{"models":[{"id":"group/deepseek-v4.1-flash","reasoningEfforts":{"low":"low","high":"high","max":"max"}}]},
            "other":{"models":[{"id":"group/second","reasoningEfforts":{"low":"low"}}]}}}}]"#,
    )
    .unwrap();
}

/// The `configOptions` a fake child reports for the models in the overlay above.
fn offered() -> Value {
    json!([
        {"id": "model", "options": [
            {"group": "other", "name": "other", "options": [
                {"value": "[\"other\",\"group/first\"]", "name": "First"},
                {"value": "[\"other\",\"group/second\"]", "name": "Second"}]},
            {"group": "magpie", "name": "magpie", "options": [
                {"value": "[\"magpie\",\"group/deepseek-v4.1-flash\"]", "name": "DeepSeek"}]},
        ]},
        {"id": "reasoning_effort", "options": [{"value": "low"}, {"value": "high"}, {"value": "max"}]},
    ])
}

fn choice(provider: &str, model: &str, effort: Option<&str>) -> PhaseChoice {
    PhaseChoice {
        selector: format!("{provider}/{model}"),
        provider: provider.to_owned(),
        model: model.to_owned(),
        effort: effort.map(str::to_owned),
    }
}

/// One run at a time. The fake children share session ids, and a session serves one run at a time.
fn serial() -> MutexGuard<'static, ()> {
    static RUN: Mutex<()> = Mutex::new(());
    RUN.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("triage-dsh-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn logged(dir: &Path, log: &str) -> Vec<String> {
    std::fs::read_to_string(dir.join(log)).unwrap_or_default().lines().map(str::to_owned).collect()
}

// This child logs each configId it is asked to set and answers it with `value` as the current one.
fn setting_child(dir: &Path, value: &str) -> DshChild {
    let script = r#"#!/bin/sh
while read -r line; do
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
cfg=$(printf '%s' "$line" | sed 's/.*"configId":"\([^"]*\)".*/\1/')
val=$(printf '%s' "$line" | sed -E 's/.*"value":"((\\.|[^"\\])*)".*/\1/')
printf '%s\n' "$cfg" >> '@DIR@/config.log'
printf '{"jsonrpc":"2.0","id":%s,"result":{"configOptions":[{"id":"%s","currentValue":"%s"},{"id":"reasoning_effort","currentValue":"high","options":[{"value":"low"},{"value":"high"}]}]}}\n' "$id" "$cfg" "@VALUE@"
done"#;
    let path = dir.join("fake-dsh");
    dsh::write_script(&path, &script.replace("@DIR@", &dir.display().to_string()).replace("@VALUE@", value));
    dsh::spawn(&path, dir, &[], &[]).unwrap()
}

#[test]
fn configure_sets_model_then_effort() {
    let _serial = serial();
    let dir = scratch("configure-order");
    let picked = choice("magpie", "group/deepseek-v4.1-flash", Some("low"));
    assert_eq!(configure(&setting_child(&dir, "$val"), "sid", &picked, &offered()).unwrap().as_deref(), Some("low"));
    assert_eq!(logged(&dir, "config.log"), ["model", "reasoning_effort"]);
}

#[test]
fn configure_picks_the_model_row_not_the_first_in_its_group() {
    let _serial = serial();
    let dir = scratch("configure-second");
    configure(&setting_child(&dir, "$val"), "sid", &choice("other", "group/second", None), &offered()).unwrap();
    assert_eq!(logged(&dir, "config.log"), ["model"], "an unset effort sends no effort");
}

#[test]
fn configure_refuses_a_read_back_that_differs() {
    let _serial = serial();
    let dir = scratch("configure-mismatch");
    let picked = choice("other", "group/second", None);
    let error = configure(&setting_child(&dir, "something-else"), "sid", &picked, &offered()).unwrap_err();
    assert!(error.contains("did not take model"), "{error}");
}

#[test]
fn configure_refuses_an_effort_the_reply_lacks_before_sending_it() {
    let _serial = serial();
    let dir = scratch("configure-no-effort");
    let picked = choice("other", "group/second", Some("max"));
    let error = configure(&setting_child(&dir, "$val"), "sid", &picked, &offered()).unwrap_err();
    assert!(error.contains("offers no effort max"), "{error}");
    assert_eq!(logged(&dir, "config.log"), ["model"], "the effort was sent");
}

#[test]
fn configure_refuses_a_missing_model_before_any_request() {
    let _serial = serial();
    let dir = scratch("configure-missing");
    let picked = choice("other", "group/second", None);
    let error = configure(&setting_child(&dir, "$val"), "sid", &picked, &json!([])).unwrap_err();
    assert_eq!(error, "dsh offers no model other/group/second");
    assert!(logged(&dir, "config.log").is_empty());
}

// A fake dsh with the bridge in it. Its nth prompt gets the nth reply, and every later one the
// last. The logs hold the prompts, the settings, each child's permission mode, and what it heard
// while a question was open. Files in `dir` change a turn. `ask` holds questions it asks once,
// `delay` the seconds it takes, `stop` its stop reason and `end` the reason dsh records. A prompt
// that carries the text in `hangup` makes it exit with no reply.
fn fake_dsh(dir: &Path, replies: &[&str]) -> PathBuf {
    for (index, reply) in replies.iter().enumerate() {
        let reply = json!(reply).to_string();
        std::fs::write(dir.join(format!("reply-{}", index + 1)), &reply).unwrap();
        std::fs::write(dir.join("reply"), &reply).unwrap();
    }
    overlays(dir);
    std::fs::write(dir.join("brief.md"), "# Act: Fix the parser\n\nFix the parser.\n").unwrap();
    let script = r#"#!/bin/sh
printf '%s\n' "$DSH_PERMISSION_MODE" >> '@DIR@/modes.log'
frame() { printf '{"jsonrpc":"2.0",%s}\n' "$1"; }
field() { printf '%s' "$2" | sed -E 's/.*"'"$1"'":"((\\.|[^"\\])*)".*/\1/'; }
number() { printf '%s' "$2" | sed 's/.*"'"$1"'":\([0-9]*\).*/\1/'; }
held() { cat "@DIR@/$1" 2>/dev/null; }
listen() {
  while read -r heard; do
    printf '%s\n' "$heard" >> '@DIR@/heard.log'
    case "$heard" in
    *'"_triage/steer"'*) frame "\"id\":$(number replyTo "$heard"),\"result\":{\"steered\":true}"; return ;;
    *'"session/cancel"'*) stop=cancelled; return ;;
    *'"id":"q1"'*) return ;;
    esac
  done
}
while read -r line; do
id=$(number id "$line")
case "$line" in
*'"method":"initialize"'*) frame "\"id\":$id,\"result\":{\"protocolVersion\":1}" ;;
*'"method":"session/new"'*)
  count=$(($(held sessions || echo 0) + 1))
  echo "$count" > '@DIR@/sessions'
  frame "\"id\":$id,\"result\":{\"sessionId\":\"sid-$count\",\"configOptions\":"'@OFFERED@'"}" ;;
*'"method":"session/resume"'*) frame "\"id\":$id,\"result\":{\"configOptions\":"'@OFFERED@'"}" ;;
*'"method":"session/set_config_option"'*)
  cfg=$(field configId "$line") val=$(field value "$line")
  printf '%s=%s\n' "$cfg" "$val" >> '@DIR@/config.log'
  frame "\"id\":$id,\"result\":{\"configOptions\":[{\"id\":\"$cfg\",\"currentValue\":\"$val\"},{\"id\":\"reasoning_effort\",\"currentValue\":\"high\",\"options\":[{\"value\":\"low\"},{\"value\":\"high\"},{\"value\":\"max\"}]}]}" ;;
*'"method":"session/prompt"'*)
  printf '%s\n' "$line" >> '@DIR@/prompts.log'
  turn=$(($(wc -l < '@DIR@/prompts.log')))
  sid=$(field sessionId "$line")
  stop=$(held stop || echo end_turn)
  hangup=$(held hangup)
  if [ -n "$hangup" ]; then case "$line" in *"$hangup"*) exit 0 ;; esac; fi
  frame '"method":"_triage/ready","params":{}'
  if [ -f '@DIR@/ask' ]; then
    frame "\"method\":\"_triage/ask\",\"id\":\"q1\",\"params\":{\"id\":\"q1\",\"sessionId\":\"$sid\",\"questions\":$(held ask)}"
    rm '@DIR@/ask'
    listen
    frame "\"method\":\"_triage/closed\",\"params\":{\"id\":\"q1\",\"sessionId\":\"$sid\"}"
  fi
  sleep "$(held delay || echo 0)"
  frame "\"method\":\"session/update\",\"params\":{\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"messageId\":\"m$turn\",\"content\":{\"type\":\"text\",\"text\":$(held "reply-$turn" || held reply)}}}"
  if [ -f '@DIR@/end' ]; then frame "\"method\":\"_triage/turn-end\",\"params\":{\"sessionId\":\"$sid\",\"reason\":$(held end)}"; fi
  frame "\"id\":$id,\"result\":{\"stopReason\":\"$stop\"}" ;;
esac
done
"#;
    let path = dir.join("fake-dsh");
    dsh::write_script(&path, &script.replace("@DIR@", &dir.display().to_string()).replace("@OFFERED@", &offered().to_string()));
    path
}

fn host(dir: &Path, bin: &Path) -> Host {
    Host { db_path: dir.join("triage.sqlite"), bin: bin.to_owned(), routes: dir.to_owned() }
}

fn picks(mode: &str) -> Choices {
    let executor = choice("magpie", "group/deepseek-v4.1-flash", Some(EXECUTION_EFFORT));
    let planner = (mode != "goal").then(|| choice("magpie", "group/deepseek-v4.1-flash", Some(PLANNER_EFFORT)));
    Choices { planner, executor, review: mode == "plan" }
}

// Run a launch to its end and return its record.
fn started(dir: &Path, bin: &Path, mode: &str) -> Session {
    launch(&host(dir, bin), dir, &dir.join("brief.md"), None, "run", &picks(mode), false);
    recorded(dir)
}

fn recorded(dir: &Path) -> Session {
    Store::load(&dir.join("triage.sqlite")).unwrap().find("run").unwrap().clone()
}

fn opened(dir: &Path) -> Db {
    Db::open(&dir.join("triage.sqlite")).unwrap()
}

fn dsh_launch(dir: &Path, bin: PathBuf) -> Launch {
    Launch { engine: Engine::Dsh, dsh_bin: Some(bin), dsh_route_dir: Some(dir.to_owned()), ..Launch::default() }
}

fn dsh_card(dir: &Path, sid: &str) -> Card {
    let mut card = reply_card(Some(sid), dir, Star::default(), "Earlier reply", false, false, None);
    card.id = format!("done:{sid}:earlier");
    card
}

fn unresolved(db: &Db, wanted: impl Fn(&Card) -> bool) -> Vec<Card> {
    db.unresolved_cards().unwrap().into_iter().filter(wanted).collect()
}

// The report cards session `sid` has open.
fn reports(db: &Db, sid: &str) -> Vec<Card> {
    let prefix = format!("done:dsh:{sid}:");
    unresolved(db, |card| card.id.starts_with(&prefix))
}

// The card another thread's run posts, once it is there.
fn awaited(db: &Db, wanted: impl Fn(&Card) -> bool) -> Card {
    (0..500)
        .find_map(|_| {
            thread::sleep(Duration::from_millis(20));
            unresolved(db, &wanted).pop()
        })
        .expect("the run posted no card")
}

fn awaited_report(db: &Db, sid: &str) -> Card {
    let prefix = format!("done:dsh:{sid}:");
    awaited(db, |card| card.id.starts_with(&prefix))
}

fn picked(option: usize) -> AnswerReq {
    AnswerReq { option: Some(option), ..AnswerReq::default() }
}

#[test]
fn plan_into_hands_the_saved_plan_to_a_fresh_executor() {
    let _serial = serial();
    let dir = scratch("handoff");
    let session = started(&dir, &fake_dsh(&dir, &[PLAN, REPORT]), "plan-into");
    assert_eq!(session.planner_sid.as_deref(), Some("sid-1"));
    assert_eq!(session.executor_sid.as_deref(), Some("sid-2"));
    assert_eq!(session.plan.as_deref(), Some("Step one.\nStep two."));
    assert_eq!(session.delivery, Some(Delivery::Ended));
    let prompts = logged(&dir, "prompts.log");
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    assert!(prompts[1].contains("Step two."), "executor got no plan: {}", prompts[1]);
    assert!(!prompts[1].contains("TRIAGE_PLAN_READY"), "marker leaked into the executor: {}", prompts[1]);
    // The executor may change files. The planner only reads.
    assert_eq!(logged(&dir, "modes.log"), ["read-only", "workspace-write"]);
    assert_eq!(reports(&opened(&dir), "sid-2").len(), 1);
    assert_eq!(planner_of(&dir.join("triage.sqlite"), "sid-2").as_deref(), Some("sid-1"));
}

#[test]
fn an_investigation_keeps_the_executor_read_only() {
    let _serial = serial();
    let dir = scratch("investigate");
    let bin = fake_dsh(&dir, &[PLAN, REPORT]);
    launch(&host(&dir, &bin), &dir, &dir.join("brief.md"), None, "run", &picks("plan-into"), true);
    assert_eq!(logged(&dir, "modes.log"), ["read-only", "read-only"]);
}

#[test]
fn plan_into_applies_each_phase_its_own_model_and_effort() {
    let _serial = serial();
    let dir = scratch("choices");
    let bin = fake_dsh(&dir, &[PLAN, REPORT]);
    let rows = catalog(&dir).unwrap();
    let choices = choices(&rows, "plan-into", Some("other/group/second"), Some("low"), Some(ROUTE), Some("max")).unwrap();
    launch(&host(&dir, &bin), &dir, &dir.join("brief.md"), None, "run", &choices, false);
    assert_eq!(
        logged(&dir, "config.log"),
        [
            r#"model=[\"other\",\"group/second\"]"#,
            "reasoning_effort=low",
            r#"model=[\"magpie\",\"group/deepseek-v4.1-flash\"]"#,
            "reasoning_effort=max",
        ]
    );
}

#[test]
fn a_planner_reply_without_the_marker_hands_off_nothing() {
    let _serial = serial();
    let dir = scratch("no-marker");
    let session = started(&dir, &fake_dsh(&dir, &["Step one only."]), "plan-into");
    assert!(session.executor_sid.is_none());
    assert!(session.plan.is_none());
    assert_eq!(logged(&dir, "prompts.log").len(), 1, "only the planner may prompt");
    let posted = reports(&opened(&dir), "sid-1");
    assert_eq!(posted.len(), 1, "{posted:?}");
    assert_eq!(posted[0].body.as_deref(), Some(format!("Step one only.\n\n{UNPLANNED}").as_str()));
    assert_eq!(posted[0].level.as_deref(), Some("warn"));
}

#[test]
fn a_reviewed_plan_waits_for_approval_and_then_runs() {
    let _serial = serial();
    let dir = scratch("approve");
    let bin = fake_dsh(&dir, &[PLAN, REPORT]);
    let session = started(&dir, &bin, "plan");
    assert!(session.executor_sid.is_none(), "the plan ran before its approval");
    let db = opened(&dir);
    assert!(Store::load(db.path()).unwrap().recover().is_empty(), "a restart runs the plan");
    let card = awaited(&db, |card| card.kind == Kind::Plan);
    assert_eq!(card.title, "Plan ready: Fix the parser");
    assert_eq!(card.body.as_deref(), Some("Step one.\nStep two."));
    assert_eq!(card.status, Some(CardStatus::PlanReady));
    let approve = AnswerReq { executor_thinking: Some("max".to_owned()), ..picked(0) };
    let launch = dsh_launch(&dir, bin);
    crate::cards::answer(&db, &card, &approve, &launch, None).unwrap();
    awaited_report(&db, "sid-2");
    assert!(logged(&dir, "prompts.log")[1].contains("Step two."));
    assert_eq!(logged(&dir, "modes.log"), ["read-only", "workspace-write"]);
    assert_eq!(recorded(&dir).effort.as_deref(), Some("max"));
    assert!(unresolved(&db, |open| open.id == card.id).is_empty(), "the plan card stayed open");
    let again = answer_plan(&db, &card, "sid-1", &approve, None, None, None, &launch);
    assert_eq!(again, Err("no plan waits for this answer".to_owned()));
}

#[test]
fn a_refined_plan_goes_back_to_its_planner() {
    let _serial = serial();
    let dir = scratch("refine");
    let bin = fake_dsh(&dir, &[PLAN, "Only step two.\nTRIAGE_PLAN_READY"]);
    started(&dir, &bin, "plan");
    let db = opened(&dir);
    let first = awaited(&db, |card| card.kind == Kind::Plan);
    let refine = AnswerReq { text: Some("Drop step one.".to_owned()), ..picked(1) };
    crate::cards::answer(&db, &first, &refine, &dsh_launch(&dir, bin), None).unwrap();
    let second = awaited(&db, |card| card.kind == Kind::Plan && card.id != first.id);
    assert_eq!(second.source.uri, first.source.uri, "the refinement left its planner");
    assert_eq!(second.body.as_deref(), Some("Only step two."));
    assert!(logged(&dir, "prompts.log")[1].contains("Drop step one."));
    assert!(logged(&dir, "prompts.log").iter().all(|prompt| prompt.contains(PLAN_MARKER)), "a planner never hears how a finished plan ends");
    assert_eq!(logged(&dir, "modes.log"), ["read-only", "read-only"]);
    assert!(unresolved(&db, |open| open.id == first.id).is_empty(), "the old plan stayed open");
}

#[test]
fn a_question_card_carries_its_answer_to_the_waiting_turn() {
    let _serial = serial();
    let dir = scratch("question");
    let bin = fake_dsh(&dir, &[REPORT]);
    std::fs::write(dir.join("ask"), QUESTIONS).unwrap();
    thread::scope(|scope| {
        scope.spawn(|| started(&dir, &bin, "goal"));
        let db = opened(&dir);
        let card = awaited(&db, |card| card.kind == Kind::Ask);
        assert_eq!(card.id, "ask:dsh:sid-1:q1");
        assert_eq!(card.title, "Which color?");
        assert!(working(&db).is_empty(), "a session that waits on a person counts as at work");
        assert_eq!(peek(&db, "sid-1").unwrap().state, omp::PaneState::Asking);
        crate::cards::answer(&db, &card, &picked(1), &Launch::default(), None).unwrap();
        awaited_report(&db, "sid-1");
        let heard = logged(&dir, "heard.log");
        assert!(heard[0].contains(r#""answers":[{"selected":["Blue"]}]"#), "{heard:?}");
        let answer = db.card(&card.id).unwrap().unwrap().1.unwrap();
        assert_eq!((answer.option, answer.reason.as_deref()), (Some(1), Some("sent to dsh")));
    });
}

#[test]
fn words_sent_to_a_running_turn_steer_it_and_close_its_question() {
    let _serial = serial();
    let dir = scratch("steer");
    let bin = fake_dsh(&dir, &[REPORT]);
    std::fs::write(dir.join("ask"), QUESTIONS).unwrap();
    thread::scope(|scope| {
        scope.spawn(|| started(&dir, &bin, "goal"));
        let db = opened(&dir);
        awaited(&db, |card| card.kind == Kind::Ask);
        crate::cards::peek_send(&db, &dsh_launch(&dir, bin.clone()), "dsh:sid-1", "Use blue paint.").unwrap();
        awaited_report(&db, "sid-1");
        assert!(logged(&dir, "heard.log")[0].contains("Use blue paint."));
        assert_eq!(logged(&dir, "prompts.log").len(), 1, "the words started a second turn");
        assert!(unresolved(&db, waits).is_empty(), "the question stayed open");
    });
}

#[test]
fn a_closed_session_stops_its_turn_and_posts_no_card() {
    let _serial = serial();
    let dir = scratch("close");
    let bin = fake_dsh(&dir, &[REPORT]);
    std::fs::write(dir.join("ask"), QUESTIONS).unwrap();
    thread::scope(|scope| {
        let run = scope.spawn(|| started(&dir, &bin, "goal"));
        let db = opened(&dir);
        awaited(&db, |card| card.kind == Kind::Ask);
        let earlier = dsh_card(&dir, "sid-1");
        db.insert_card(&earlier).unwrap();
        crate::cards::close(&db, &earlier, None).unwrap();
        assert_eq!(run.join().unwrap().stop_reason.as_deref(), Some("closed"));
        assert!(logged(&dir, "heard.log")[0].contains("session/cancel"));
        assert!(unresolved(&db, |_| true).is_empty(), "the question or a report stayed open");
        assert_eq!(db.card(&earlier.id).unwrap().unwrap().1.unwrap().reason.as_deref(), Some("closed dsh:sid-1"));
    });
}

#[test]
fn an_image_reaches_the_first_prompt_of_each_phase() {
    let _serial = serial();
    let dir = scratch("image");
    let bin = fake_dsh(&dir, &[PLAN, "Halfway.", REPORT]);
    let image = dir.join("shot.png");
    std::fs::write(&image, b"\x89PNG\r\n\x1a\nrest").unwrap();
    launch(&host(&dir, &bin), &dir, &dir.join("brief.md"), Some(&image), "run", &picks("plan-into"), false);
    let prompts = logged(&dir, "prompts.log");
    let carried: Vec<bool> = prompts.iter().map(|prompt| prompt.contains(r#""mimeType":"image/png""#)).collect();
    assert_eq!(carried, [true, true, false], "the image goes once to each session");
}

#[test]
fn a_run_whose_prompt_went_out_never_starts_again() {
    let _serial = serial();
    let dir = scratch("resend");
    let bin = fake_dsh(&dir, &[PLAN, REPORT]);
    started(&dir, &bin, "plan-into");
    started(&dir, &bin, "plan-into");
    assert_eq!(logged(&dir, "prompts.log").len(), 2, "a second launch sent a prompt again");
}

// Save a record as a restart finds it. Its prompt went out and its turn never ended.
fn cut(dir: &Path, phase: Phase, sid: &str, plan: Option<&str>) {
    let mut store = Store::default();
    *store.entry("run") = Session {
        run: "run".to_owned(),
        cwd: dir.display().to_string(),
        brief: Some(dir.join("brief.md").display().to_string()),
        choices: Some(picks("plan-into")),
        phase: Some(phase),
        sid: Some(sid.to_owned()),
        planner_sid: Some("sid-planner".to_owned()),
        executor_sid: (phase == Phase::Executor).then(|| sid.to_owned()),
        plan: plan.map(str::to_owned),
        delivery: Some(Delivery::Sent),
        ..Session::default()
    };
    store.save(&dir.join("triage.sqlite")).unwrap();
}

#[test]
fn a_cut_planner_resumes_its_saved_session() {
    let _serial = serial();
    let dir = scratch("resume-planner");
    let bin = fake_dsh(&dir, &["Step one.\nTRIAGE_PLAN_READY", REPORT]);
    cut(&dir, Phase::Planner, "sid-planner", None);
    let db = opened(&dir);
    assert_eq!(recover(&db, &dsh_launch(&dir, bin)), Ok(1));
    awaited_report(&db, "sid-1");
    let done = recorded(&dir);
    assert_eq!(done.planner_sid.as_deref(), Some("sid-planner"), "the planner opened a new session");
    assert_eq!(done.executor_sid.as_deref(), Some("sid-1"));
    assert_eq!(done.plan.as_deref(), Some("Step one."));
    let prompts = logged(&dir, "prompts.log");
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    assert!(prompts[0].contains(RESTART_NOTE) && prompts[0].contains("Keep planning"), "{}", prompts[0]);
    assert!(prompts[1].contains("Carry out the approved plan"), "{}", prompts[1]);
}

#[test]
fn a_cut_executor_resumes_its_own_session() {
    let _serial = serial();
    let dir = scratch("resume-executor");
    let bin = fake_dsh(&dir, &[REPORT]);
    cut(&dir, Phase::Executor, "sid-9", Some("Step one."));
    let db = opened(&dir);
    assert_eq!(recover(&db, &dsh_launch(&dir, bin)), Ok(1));
    awaited_report(&db, "sid-9");
    assert_eq!(recorded(&dir).executor_sid.as_deref(), Some("sid-9"), "the executor opened a new session");
    let prompts = logged(&dir, "prompts.log");
    assert_eq!(prompts.len(), 1, "{prompts:?}");
    assert!(prompts[0].contains(RESTART_NOTE) && prompts[0].contains("approved plan"), "{}", prompts[0]);
}

#[test]
fn a_plan_saved_without_an_executor_goes_to_a_new_executor() {
    let _serial = serial();
    let dir = scratch("handoff-cut");
    let bin = fake_dsh(&dir, &[REPORT]);
    cut(&dir, Phase::Planner, "sid-planner", Some("Step one."));
    let db = opened(&dir);
    let mut store = Store::load(db.path()).unwrap();
    store.entry("run").delivery = Some(Delivery::Ended);
    store.save(db.path()).unwrap();
    assert_eq!(recover(&db, &dsh_launch(&dir, bin)), Ok(1));
    awaited_report(&db, "sid-1");
    let prompts = logged(&dir, "prompts.log");
    assert_eq!(prompts.len(), 1, "the saved plan was planned again: {prompts:?}");
    assert!(prompts[0].contains("Carry out the approved plan") && prompts[0].contains("Step one."), "{}", prompts[0]);
}

#[test]
fn a_restart_starts_a_run_whose_first_prompt_never_went_out() {
    let _serial = serial();
    let dir = scratch("unsent");
    let bin = fake_dsh(&dir, &[REPORT]);
    record(&host(&dir, &bin), &dir, &dir.join("brief.md"), None, "run", &picks("goal"), false).unwrap();
    let db = opened(&dir);
    assert_eq!(recover(&db, &dsh_launch(&dir, bin)), Ok(1));
    awaited_report(&db, "sid-1");
    assert!(logged(&dir, "prompts.log")[0].contains("Carry out the triage brief"));
}

#[test]
fn a_goal_ends_on_its_marker_and_records_the_turn() {
    let _serial = serial();
    let dir = scratch("goal");
    let session = started(&dir, &fake_dsh(&dir, &["done TRIAGE_GOAL_DONE"]), "goal");
    assert_eq!(session.sid.as_deref(), Some("sid-1"));
    assert_eq!(session.delivery, Some(Delivery::Ended));
    assert_eq!(session.stop_reason.as_deref(), Some("end_turn"));
    assert_eq!(session.route.as_deref(), Some(ROUTE));
    assert_eq!(logged(&dir, "prompts.log").len(), 1);
    assert_eq!(reports(&opened(&dir), "sid-1")[0].body.as_deref(), Some("done"));
}

#[test]
fn a_goal_without_a_report_goes_back_to_its_brief_up_to_the_cap() {
    let _serial = serial();
    let dir = scratch("cap");
    started(&dir, &fake_dsh(&dir, &["still working"]), "goal");
    let prompts = logged(&dir, "prompts.log");
    assert_eq!(prompts.len(), 1 + ompsdk_track::MAX_CONTINUES as usize);
    assert!(prompts.last().unwrap().contains("Keep going"), "no continuation prompt was sent");
    let posted = reports(&opened(&dir), "sid-1");
    assert_eq!(posted.len(), 1, "{posted:?}");
    assert_eq!(posted[0].status, Some(CardStatus::NoFinalReport));
    assert!(posted[0].report_due, "the card offers no report request");
}

#[test]
fn a_report_that_leaves_a_step_of_the_plan_open_goes_back_once() {
    let _serial = serial();
    let dir = scratch("recheck");
    let open = "ENVOY_STATUS: complete\nR: Built.\nRecommended action: Push the branch.";
    assert!(started(&dir, &fake_dsh(&dir, &[PLAN, open]), "plan-into").rechecked);
    assert_eq!(logged(&dir, "prompts.log").len(), 3, "the executor was not sent back exactly once");
    assert_eq!(reports(&opened(&dir), "sid-2").len(), 1);
}

#[test]
fn a_failed_turn_closes_its_record_and_a_restart_posts_no_second_card() {
    let _serial = serial();
    // Each case names the prompt text at which the fake hangs up, which fails that phase.
    for (case, mode, hangup, sid) in [
        ("goal", "goal", "session/prompt", "sid-1"),
        ("planner", "plan-into", "Plan this task", "sid-1"),
        ("executor", "plan-into", "Carry out the approved plan", "sid-2"),
    ] {
        let dir = scratch(&format!("failed-{case}"));
        let bin = fake_dsh(&dir, &[PLAN]);
        std::fs::write(dir.join("hangup"), hangup).unwrap();
        let session = started(&dir, &bin, mode);
        assert_eq!(session.delivery, Some(Delivery::Ended), "{case}");
        assert_eq!(session.stop_reason.as_deref(), Some("error"), "{case}");
        let db = opened(&dir);
        assert_eq!(reports(&db, sid).len(), 1, "{case}");
        assert_eq!(recover(&db, &dsh_launch(&dir, bin)), Ok(0), "{case}");
        assert_eq!(reports(&db, sid).len(), 1, "{case}");
    }
}

#[test]
fn a_turn_that_stops_early_posts_its_reason_as_a_warning() {
    let _serial = serial();
    // ACP says that a turn dsh failed ended on its own. The bridge sends the recorded reason.
    for (case, file, text, reason) in [
        ("refusal", "stop", "refusal", "Stopped with refusal."),
        ("route", "end", r#"{"kind":"error","error":{"message":"no route"}}"#, "Stopped with error: no route"),
    ] {
        let dir = scratch(case);
        let bin = fake_dsh(&dir, &["I cannot do that."]);
        std::fs::write(dir.join(file), text).unwrap();
        started(&dir, &bin, "goal");
        assert_eq!(logged(&dir, "prompts.log").len(), 1, "a stopped goal ran on");
        let posted = reports(&opened(&dir), "sid-1");
        assert_eq!(posted.len(), 1, "{posted:?}");
        assert_eq!(posted[0].body.as_deref(), Some(format!("I cannot do that.\n\n{reason}").as_str()));
        assert_eq!(posted[0].level.as_deref(), Some("warn"));
    }
}

#[test]
fn a_run_that_cannot_start_posts_the_error_and_ends_its_record() {
    let _serial = serial();
    let dir = scratch("no-binary");
    fake_dsh(&dir, &[REPORT]);
    let session = started(&dir, &dir.join("missing-dsh"), "goal");
    assert_eq!(session.delivery, Some(Delivery::Ended));
    let posted = unresolved(&opened(&dir), |_| true);
    assert_eq!(posted.len(), 1, "{posted:?}");
    assert_eq!(posted[0].source.uri, "triage://launch");
    let error = format!("Stopped with error: could not start dsh in {}", dir.display());
    assert!(posted[0].title.starts_with(&error), "{}", posted[0].title);
}

#[test]
fn a_card_dispatch_starts_dsh_at_once_and_the_run_posts_its_report() {
    let _serial = serial();
    let dir = scratch("dispatch");
    let db = opened(&dir);
    let bin = fake_dsh(&dir, &["All done.\nTRIAGE_GOAL_DONE"]);
    std::fs::write(dir.join("delay"), "1").unwrap();
    let card = dsh_card(&dir, "sid-old");
    db.insert_card(&card).unwrap();
    crate::cards::dispatch(&db, &card, Start::Goal, Task::Act, None, &dsh_launch(&dir, bin), None, true).unwrap();
    // The dispatch answered while the turn was still running, and the card left the queue.
    assert!(reports(&db, "sid-1").is_empty(), "the dispatch waited for the run");
    let reason = db.card(&card.id).unwrap().unwrap().1.and_then(|swipe| swipe.reason).unwrap();
    assert!(reason.starts_with("launched dsh:"), "{reason}");
    let report = awaited_report(&db, "sid-1");
    assert_eq!(report.body.as_deref(), Some("All done."));
    // The clients key their dsh actions on the engine, and the next turn resumes in this cwd.
    assert_eq!(report.engine.as_deref(), Some("dsh"));
    assert_eq!(report.source.uri, "dsh://session/sid-1");
    assert_eq!(report.source.cwd, dir.display().to_string());
    assert_eq!(report.star.situation, card.title);
    // A reply that states no status still owes its report.
    assert!(report.report_due);
}

#[test]
fn a_next_prompt_resumes_the_session_and_sends_the_text_once() {
    let _serial = serial();
    let dir = scratch("next");
    let db = opened(&dir);
    let bin = fake_dsh(&dir, &["ok"]);
    std::fs::write(dir.join("delay"), "1").unwrap();
    let card = dsh_card(&dir, "sid-next");
    db.insert_card(&card).unwrap();
    crate::cards::next_prompt(&db, &card, &dsh_launch(&dir, bin), "Keep both lines.", None).unwrap();
    // The card resolved while the turn was still running.
    assert!(reports(&db, "sid-next").is_empty(), "the next prompt waited for the turn");
    assert_eq!(working(&db).len(), 1, "the follow-up is not in flight");
    let reason = db.card(&card.id).unwrap().unwrap().1.and_then(|swipe| swipe.reason);
    assert_eq!(reason.as_deref(), Some("prompted dsh:sid-next"));
    let reply = awaited_report(&db, "sid-next");
    assert_eq!(reply.body.as_deref(), Some("ok"));
    // The card it answers owes no report. The answer is a plain reply.
    assert_eq!(reply.status, Some(CardStatus::Reply));
    assert_eq!(reply.engine.as_deref(), Some("dsh"));
    assert_eq!(reply.source.cwd, dir.display().to_string());
    let prompts = logged(&dir, "prompts.log");
    assert_eq!(prompts.len(), 1, "the text is sent once");
    assert!(prompts[0].contains("Keep both lines."), "the exact text reaches the session");
    assert!(logged(&dir, "config.log").is_empty(), "the session lost the model or effort it had");
}

#[test]
fn a_next_prompt_with_a_model_moves_the_session_to_it() {
    let _serial = serial();
    // A plan under review revises on the planner's model. A finished goal runs on the executor's.
    for (mode, reply) in [("goal", "All done.\nTRIAGE_GOAL_DONE"), ("plan", PLAN)] {
        let dir = scratch(&format!("switch-{mode}"));
        let bin = fake_dsh(&dir, &[reply]);
        started(&dir, &bin, mode);
        let (db, launch) = (opened(&dir), dsh_launch(&dir, bin));
        let mut posted = unresolved(&db, |_| true);
        assert_eq!(posted.len(), 1, "{mode}: {posted:?}");
        let card = posted.remove(0);
        let model = |card: &Card| crate::cards::session_model(&db, card);
        assert_eq!(model(&card).as_deref(), Some(ROUTE), "{mode}");

        let missing = crate::cards::next_prompt(&db, &card, &launch, "Go on.", Some("other/group/none"));
        assert_eq!(missing, Err("dsh has no model other/group/none".to_owned()), "{mode}");
        assert_eq!(logged(&dir, "prompts.log").len(), 1, "{mode}: the refused text reached the session");

        crate::cards::next_prompt(&db, &card, &launch, "Go on.", Some("other/group/second")).unwrap();
        let answer = awaited(&db, |next| next.id != card.id);
        assert_eq!(model(&answer).as_deref(), Some("other/group/second"), "{mode}");
        let set: Vec<String> = logged(&dir, "config.log").into_iter().filter(|line| line.starts_with("model=")).collect();
        assert_eq!(set.last().map(String::as_str), Some(r#"model=[\"other\",\"group/second\"]"#), "{mode}: {set:?}");
        assert!(logged(&dir, "prompts.log")[1].contains("Go on."), "{mode}");
    }
}

#[test]
fn a_report_request_starts_a_turn_that_asks_for_the_report() {
    let _serial = serial();
    let dir = scratch("report-request");
    let db = opened(&dir);
    let bin = fake_dsh(&dir, &[REPORT]);
    let mut card = dsh_card(&dir, "sid-owes");
    card.report_due = true;
    card.status = Some(CardStatus::NoFinalReport);
    db.insert_card(&card).unwrap();
    crate::cards::request_report(&db, &card, &dsh_launch(&dir, bin)).unwrap();
    assert_eq!(awaited_report(&db, "sid-owes").status, Some(CardStatus::Complete));
    assert!(logged(&dir, "prompts.log")[0].contains("needs a final report"));
}

#[test]
fn the_cli_window_gives_each_typed_line_its_own_turn() {
    let _serial = serial();
    let dir = scratch("cli");
    let bin = dir.join("dsh bin");
    dsh::write_script(&bin, &format!("#!/bin/sh\nprintf '%s: %s\\n' \"$*\" \"$(cat)\" >> '{}/turns.log'\n", dir.display()));
    for (running, first) in [(false, None), (true, Some(ompsdk_track::CUT_PROMPT))] {
        let _ = std::fs::remove_file(dir.join("turns.log"));
        let mut shell = std::process::Command::new("sh")
            .args(["-c", &cli_command(&bin, "sid-1", running)])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        shell.stdin.take().unwrap().write_all(b"it's one\n\ntwo\n").unwrap();
        shell.wait().unwrap();
        let expected: Vec<String> =
            first.into_iter().chain(["it's one", "two"]).map(|line| format!("--profile headless --session-id sid-1: {line}")).collect();
        assert_eq!(logged(&dir, "turns.log"), expected);
    }
}

// A fake dsh that announces a write tool and then asks to run it. It logs the permission answer
// it receives. `announced` adds the tool call the request names.
fn fake_dsh_asking(dir: &Path, announced: bool) -> PathBuf {
    let call = if announced {
        r#"printf '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"write","rawInput":{"path":"sentinel.txt"}}}}\n'"#
    } else {
        ""
    };
    let script = r#"#!/bin/sh
while read -r line; do
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
case "$line" in
*'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id" ;;
*'"method":"session/resume"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"configOptions":[]}}\n' "$id" ;;
*'"method":"session/prompt"'*)
  @CALL@
  printf '{"jsonrpc":"2.0","method":"_triage/ready","params":{}}\n'
  printf '{"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{"sessionId":"sid-perm","toolCall":{"toolCallId":"t1"},"options":[{"optionId":"allow-once","name":"Allow once","kind":"allow_once"},{"optionId":"reject-once","name":"Reject","kind":"reject_once"}]}}\n'
  while read -r answer; do
    case "$answer" in
    *'"_triage/allow_bash"'*)
      printf '%s\n' "$answer" >> '@DIR@/allow-bash.log'
      reply=$(printf '%s' "$answer" | sed 's/.*"replyTo":\([0-9]*\).*/\1/')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"allowed":true}}\n' "$reply" ;;
    *)
      printf '%s\n' "$answer" >> '@DIR@/answers.log'
      break ;;
    esac
  done
  printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
esac
done"#;
    let path = dir.join("fake-dsh");
    dsh::write_script(&path, &script.replace("@CALL@", call).replace("@DIR@", &dir.display().to_string()));
    path
}

// Send a prompt that makes the fake ask, answer its card with `option`, and return the card and
// what the fake heard.
fn permitted(name: &str, announced: bool, option: Option<usize>) -> (Card, String, String) {
    let dir = scratch(&format!("permission-{name}"));
    let db = opened(&dir);
    let card = dsh_card(&dir, "sid-perm");
    db.insert_card(&card).unwrap();
    let launch = dsh_launch(&dir, fake_dsh_asking(&dir, announced));
    crate::cards::next_prompt(&db, &card, &launch, "write it", None).unwrap();
    let shown = match option {
        Some(option) => {
            let shown = awaited(&db, waits);
            crate::cards::answer(&db, &shown, &picked(option), &launch, None).unwrap();
            shown
        }
        None => card,
    };
    awaited_report(&db, "sid-perm");
    (shown, logged(&dir, "answers.log").concat(), logged(&dir, "allow-bash.log").concat())
}

#[test]
fn a_permission_card_answer_grants_only_the_one_shot_allow() {
    let _serial = serial();
    let (shown, answer, allow_bash) = permitted("grant", true, Some(0));
    let labels: Vec<&str> = shown.options.iter().map(|option| option.label.as_str()).collect();
    assert_eq!(labels, ["Allow once", "Allow bash for this session", "Reject"]);
    assert!(answer.contains("allow-once"), "no grant was sent: {answer}");
    assert!(allow_bash.is_empty(), "a one-shot allow changed the session: {allow_bash}");
    let (_, answer, _) = permitted("reject", true, Some(2));
    assert!(answer.contains("reject-once"), "no rejection was sent: {answer}");
}

#[test]
fn a_permission_card_can_allow_bash_for_the_session() {
    let _serial = serial();
    let (_, answer, allow_bash) = permitted("session", true, Some(1));
    assert!(answer.contains("allow-once"), "the current call was not granted: {answer}");
    assert!(allow_bash.contains("_triage/allow_bash"), "no session setting was sent: {allow_bash}");
    assert!(allow_bash.contains("sid-perm"), "the setting named no session: {allow_bash}");
}

// The turn ends although nobody answers, which it cannot do while a card waits.
#[test]
fn a_permission_for_an_unknown_tool_is_refused_without_a_card() {
    let _serial = serial();
    let (_, answer, _) = permitted("unknown", false, None);
    assert!(answer.contains("reject-once"), "no rejection was sent: {answer}");
}
