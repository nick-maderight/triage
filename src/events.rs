//! Shared types. These are the contract between modules; change a signature
//! here only together with every caller.

use serde::{Deserialize, Serialize};

/// A CloudEvents 1.0 envelope as accepted by `POST /v1/ingest`.
/// `priority` is a CloudEvents extension attribute (1 high .. 5 low).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudEvent {
    pub specversion: String,
    pub id: String,
    pub source: String,
    #[serde(rename = "type")]
    pub r#type: String,
    pub subject: Option<String>,
    pub time: Option<String>,
    #[serde(default, deserialize_with = "deserialize_priority")]
    pub priority: Option<u8>,
    #[serde(default)]
    pub data: serde_json::Value,
}

fn deserialize_priority<'de, D>(deserializer: D) -> Result<Option<u8>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let priority = Option::<u8>::deserialize(deserializer)?;
    if priority.is_some_and(|priority| !(1..=5).contains(&priority)) {
        return Err(serde::de::Error::custom("priority must be between 1 and 5"));
    }
    Ok(priority)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Ask,
    Finding,
    Info,
    Plan,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Source {
    pub uri: String,
    pub label: String,
    #[serde(default)]
    pub cwd: String,
    /// tmux pane id such as `%12`, when the source is a pane.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// Human tmux target such as `bill:1.0`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Star {
    #[serde(default)]
    pub situation: String,
    #[serde(default)]
    pub task: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub result: String,
}

/// What became of the work a card is about, shown above the card's title. Every card states
/// one. A reader never has to infer the outcome from a title or a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CardStatus {
    /// The run reported `ENVOY_STATUS: complete`, and its remaining checks wait on a later event.
    CompletePendingVerification,
    Complete,
    /// A non-investigation `complete` report with an open action, or `agent-done` with a step still open.
    StepOpen,
    /// The run reported `ENVOY_STATUS: incomplete`.
    Incomplete,
    /// A run that owed a report ended with none, as `Unreported:` and `Ended mid-turn:` do, or
    /// replied without the status line that starts a final report.
    NoFinalReport,
    /// Stored by cards written before a reply without a status line was read as no final
    /// report. Nothing writes it now. The inbox shows it the same way.
    NoStatus,
    /// A reply without a status line from a session that owes no report.
    Reply,
    /// A plan waiting on review.
    PlanReady,
    /// A decision card, which waits on the user and is not complete.
    Waiting,
    /// A card a producer sent, which reports no harness run of its own.
    Notice,
}

/// The answer input a record-only finding option reads. Triage refuses the option while that
/// input is blank, because the producer cannot use the answer without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Needs {
    /// The answer's `text`, the Your text box.
    Text,
    /// The answer's `text`, or its `note` when the text is blank.
    TextOrNote,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CardOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Finding only. Extra direction appended to the brief when this option is picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    #[serde(default)]
    pub recommended: bool,
    /// Record-only findings only. The input this option reads. Triage refuses it while that input is blank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<Needs>,
    /// Record-only findings only. The words this option sends. The Emacs client edits them in a
    /// buffer and answers this option with the edit as `draft`. The web inbox ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
}

/// The Dagu gate run a record-only finding answers. `decisions[i]` is the decision for `options[i]`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Gate {
    pub dag: String,
    pub run: String,
    pub step: String,
    pub decisions: Vec<String>,
}

/// What the inbox shows. Serialized as-is by `GET /v1/queue`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    pub kind: Kind,
    pub priority: u8,
    pub created_ms: i64,
    pub source: Source,
    pub title: String,
    #[serde(default)]
    pub star: Star,
    #[serde(default)]
    pub options: Vec<CardOption>,
    /// Ask cards whose dialog offers "Other (type your own)".
    pub allow_other: bool,
    /// Ask cards with more than one question, or with one multi-select question. Holds every
    /// question, first included.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<CardQuestion>,
    /// Info cards: the final reply text of an agent turn, or a report body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default)]
    pub refs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    /// Ask cards: the omp tool call id, used to notice an answer given in the pane.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Info replies without a status line can request a final report.
    #[serde(default)]
    pub report_due: bool,
    /// Harness of the card's session when it is not omp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// The card's own outcome, shown above its title. A card stored before this field existed
    /// carries none. The inbox then reads its title prefix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<CardStatus>,
    /// Finding only. An option answer on a record-only finding is only recorded, and the producer
    /// reads it back from history. Dispatch launches a session from it like any other finding.
    #[serde(default, skip_serializing_if = "is_false")]
    pub record_only: bool,
    /// Finding only. The Dagu gate run this card answers. Triage completes its human task
    /// with the option's decision. Omitted for a card that answers no gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<Gate>,
    /// Pending verification items for a completed report. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<String>,
    /// Files the card hands the user to look over, as absolute paths. The inbox previews each
    /// through `GET /v1/cards/{id}/files/{index}`. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}
/// One question of a card that asks several, or that asks one multi-select question.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CardQuestion {
    pub label: String,
    pub question: String,
    #[serde(default)]
    pub options: Vec<CardOption>,
    /// Whether the dialog offers custom text ("Other"). Legacy asks always do.
    #[serde(default = "default_allow_other")]
    pub allow_other: bool,
    /// The question's own STAR, shown on its step in place of the card's. Finding questions and
    /// HTML ask questions carry one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub star: Option<Star>,
    /// Multi-select: the question takes several picks, answered in `Answer.options`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub multi: bool,
}

fn default_allow_other() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !value
}

/// The user's verdict on a card. Stored as an event of type `swipe`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Swipe {
    pub card: String,
    /// `done`, `skipped`, or `later`.
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub option: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Record-only answers only. The user's edit of the chosen option's `draft`, which the
    /// producer sends in place of that draft. It stays apart from `text`, the Your text box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    /// `later` only. Unix ms when the card returns to the queue.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<i64>,
    /// Free-text reasons include `answered in pane` and `resumed in pane`.
    /// Other examples include `pane exited`, `superseded` or `launched %41`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub at_ms: i64,
}

/// One answer of a card with `questions`. It holds the chosen option index or custom text. A
/// multi-select question takes every picked index in `options`, and any custom text beside them.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Answer {
    pub option: Option<usize>,
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<usize>,
}

/// Request body of `POST /v1/cards/{id}/answer`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AnswerReq {
    pub option: Option<usize>,
    pub text: Option<String>,
    pub note: Option<String>,
    /// Record-only findings only. The user's edit of the chosen option's `draft`.
    #[serde(default)]
    pub draft: Option<String>,
    /// The task preset whose direction a finding answer's brief carries. Unset, an option answer
    /// takes the task its label implies and question answers take act.
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub thinking: Option<String>,
    #[serde(default)]
    pub executor: Option<String>,
    /// Effort the execution model takes in a Plan into launch or approval. Empty keeps the
    /// planner's level.
    #[serde(default)]
    pub executor_thinking: Option<String>,
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub answers: Vec<Answer>,
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Event type names used for internally generated events.
pub const T_CARD_ASK: &str = "card.ask";
pub const T_CARD_FINDING: &str = "card.finding";
pub const T_CARD_INFO: &str = "card.info";
pub const T_CARD_PLAN: &str = "card.plan";
pub const T_SWIPE: &str = "swipe";
pub const T_FINDING: &str = "triage.finding";
pub const T_INFO: &str = "triage.info";

impl Card {
    pub fn card_event_type(&self) -> &'static str {
        match self.kind {
            Kind::Ask => T_CARD_ASK,
            Kind::Finding => T_CARD_FINDING,
            Kind::Info => T_CARD_INFO,
            Kind::Plan => T_CARD_PLAN,
        }
    }
}
