use super::*;
use std::io::{BufRead, BufReader};

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Intent {
    pub(super) sid: String,
    id: String,
    socket: PathBuf,
    pool: String,
    #[serde(default)]
    stale: bool,
    token: String,
    boot: String,
    prompt: String,
    incarnation: String,
    revision: u64,
    quiet_s: u64,
    observed_ms: i64,
    entry: Option<Entry>,
}

pub(super) fn available(db: &Db, sid: &str) -> Result<(), String> {
    if load(db)?.intents.iter().any(|i| i.sid == sid) { return Err("session has an unresolved cut receipt".into()); }
    Ok(())
}

pub(super) fn poll_entry(db: &Db, sid: &str) -> Result<Option<Entry>, String> {
    let state = load(db)?;
    if state.intents.iter().any(|i| i.sid == sid) { return Ok(None); }
    Ok(state.sessions.into_iter().find(|e| e.sid == sid && e.polled()))
}

fn same(a: Option<&Entry>, b: Option<&Entry>) -> bool {
    serde_json::to_value(a).expect("serializable entry") == serde_json::to_value(b).expect("serializable entry")
}

fn allowed(db: &Db, intent: &Intent, current: Option<&Entry>) -> Result<bool, String> {
    if !same(intent.entry.as_ref(), current) { return Ok(false); }
    let last_work = intent.observed_ms.saturating_sub(i64::try_from(intent.quiet_s.saturating_mul(1000)).unwrap_or(i64::MAX));
    if let Some(entry) = current {
        if !entry.loaded || entry.cut || entry.parked || entry.closing || entry.forget || entry.answers.iter().any(|a| a.queued.is_some()) || entry.revived_ms > last_work { return Ok(false); }
        if !entry.brief.is_empty() {
            let modified = fs::metadata(&entry.brief).and_then(|m| m.modified()).map_err(|e| format!("brief inventory: {e}"))?;
            let ms = modified.duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_millis();
            if ms > last_work.max(0) as u128 { return Ok(false); }
        }
        if db.pane_launch_since(&format!("ompsdk:{}",intent.sid), last_work).map_err(|e| e.to_string())?.is_some() { return Ok(false); }
    }
    Ok(!db.unresolved_cards().map_err(|e| e.to_string())?.iter().any(|card| ompsdk::session_id(card) == Some(&intent.sid) && matches!(card.kind,Kind::Ask|Kind::Plan)))
}

fn original_task(path: &Path) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|e| format!("saved transcript: {e}"))?;
    let mut task = None;
    for line in BufReader::new(file).lines() {
        let row: Value = serde_json::from_str(&line.map_err(|e| e.to_string())?).map_err(|e| format!("saved transcript: {e}"))?;
        if row.pointer("/message/role").and_then(Value::as_str) != Some("user") { continue; }
        let content = &row["message"]["content"];
        if let Some(text) = content.as_str().or_else(|| content.as_array()?.iter().find_map(|p| p["text"].as_str())) {
            task = Some(text.trim().chars().take(300).collect());
        }
    }
    Ok(task.unwrap_or_else(|| format!("See the saved prompt in {}", path.display())))
}

fn clear(db: &Db, id: &str) -> Result<(), String> {
    edit_state(db,true,|s| s.intents.retain(|i| i.id != id))
}

fn rpc(i: &Intent, dry: bool) -> Result<ompsdk::AuditCut,String> {
    let r = ompsdk::admin_retire_stalled(&i.socket,&i.pool,&i.sid,&i.token,&i.id,dry)?;
    if r.sid != i.sid || r.cut_id != i.id { return Err("cut identity mismatch".into()); }
    Ok(r)
}

fn report(db: &Db, i: &Intent, receipt: ompsdk::AuditCut, can_park: bool) -> Result<usize,String> {
    if receipt.prompt_id.as_ref() != Some(&i.prompt) || receipt.incarnation.as_ref() != Some(&i.incarnation) || receipt.revision != Some(i.revision) { return Err("receipt does not match the original prompt".into()); }
    let transcript = receipt.transcript.as_deref().filter(|s| Path::new(s).is_absolute()).ok_or("no saved transcript")?;
    let at = receipt.cut_at.as_deref().filter(|s| !s.is_empty()).ok_or("missing cut time")?;
    let can_park = can_park && same(i.entry.as_ref(),load(db)?.sessions.iter().find(|e| e.sid == i.sid));
    let fallback = Entry {sid:i.sid.clone(),title:i.pool.clone(),..Entry::default()};
    let entry = i.entry.as_ref().unwrap_or(&fallback);
    let task = if entry.brief.is_empty() { original_task(Path::new(transcript))? } else { format!("{} ({})",entry.title,entry.brief) };
    let generation = if i.stale { "previous" } else { "current" };
    let text = format!("The {generation} {} worker finished prompt {}, but its owner never received the reply. The daemon observed {} seconds without work before the audit. The worker confirmed that execution had stopped and saved the transcript before retirement at {}. No prompt was replayed.",i.pool,i.prompt,i.quiet_s,at);
    let mut card = report_card(db,entry,&format!("audit-{}",i.id),transcript,text.clone(),None,true);
    card.title = format!("Review stopped session: {}",entry.title);
    card.star.task = task;
    card.body = Some(text);
    if !can_park {
        card.source.uri = format!("ompsdk-audit://{}/{}",i.pool,i.sid);
        card.engine = None;
    }
    // Keep the intent until both the card and tracker state have committed.
    let inserted = db.insert_card(&card).map_err(|e| e.to_string())?;
    edit_state(db,true,|s| {
        if can_park && let Some(e) = s.sessions.iter_mut().find(|e| e.sid == i.sid) && same(i.entry.as_ref(),Some(e)) {
            e.cut = true; e.parked = true; e.loaded = false; e.closing = false; e.forget = false; e.audit_cut = Some(i.id.clone());
        }
        s.intents.retain(|j| j.id != i.id);
    })?;
    Ok(usize::from(inserted))
}

fn decide(db: &Db, i: &Intent, dry: bool, recovering: bool, successor: bool) -> Result<usize,String> {
    if recovering {
        let probe = rpc(i,true)?;
        match (probe.outcome.as_str(),probe.reason.as_deref()) {
            ("refused",Some("already_retired")) => (),
            ("refused",Some(_)) => { if !dry { clear(db,&i.id)?; } return Ok(0); }
            ("eligible",_) if !successor && allowed(db,i,load(db)?.sessions.iter().find(|e| e.sid == i.sid))? => (),
            ("eligible",_) => { if !dry { clear(db,&i.id)?; } return Ok(0); }
            _ => return Err("unconfirmed audit probe".into()),
        }
        if dry { return Ok(0); }
    }
    let reply = rpc(i,dry)?;
    match reply.outcome.as_str() {
        "retired" if !dry => report(db,i,reply,!successor && i.entry.is_some()),
        "refused" if reply.reason.is_some() => { if !dry { clear(db,&i.id)?; } Ok(0) }
        "eligible" if dry => Ok(0),
        _ => Err("unconfirmed audit outcome".into()),
    }
}

fn sockets(launch: &Launch) -> Result<Vec<PathBuf>, String> {
    let mut sockets = vec![socket(launch)?.to_owned()];
    let draft = super::super::draft::socket();
    let config = PathBuf::from(std::env::var_os("HOME").ok_or("no home for draft pool inventory")?).join(".config/triage/draft-pool.toml");
    if draft != sockets[0] && (config.try_exists().map_err(|e| e.to_string())? || draft.try_exists().map_err(|e| e.to_string())? || draft.parent().is_some_and(Path::exists)) { sockets.push(draft); }
    Ok(sockets)
}

pub(crate) fn run_audit(db: &Db, launch: &Launch, dry: bool) -> Result<usize,String> {
    let result = sockets(launch).and_then(|paths| scan_sockets(db,&paths,dry));
    if !dry && result.is_err() { bookkeeping::reset(db); }
    let cut = result?;
    Ok(cut + stalled::stalled_sessions(db, events::now_ms(), dry)?)
}

fn scan_sockets(db: &Db, sockets: &[PathBuf], dry: bool) -> Result<usize,String> {
    let deadline = Instant::now() + Duration::from_secs(235);
    let before = load(db)?;
    let observed_ms = events::now_ms();
    let mut rows = Vec::new();
    let mut counts = HashMap::new();
    for socket in sockets {
        for row in ompsdk::admin_audit_sessions(socket)? {
            *counts.entry(row.sid.clone()).or_insert(0) += 1;
            rows.push((socket, row));
        }
    }
    let mut written = 0;
    for intent in &before.intents {
        if Instant::now() > deadline { return Err("audit deadline".into()); }
        if !sockets.contains(&intent.socket) { return Err("missing original daemon socket".into()); }
        let lock = db.answer_lock(&format!("ompsdk:{}",intent.sid));
        let Ok(_guard) = lock.try_lock() else { continue; };
        if !load(db)?.intents.iter().any(|i| i.id == intent.id) { continue; }
        let successor = rows.iter().any(|(s,r)| r.sid == intent.sid && (*s != &intent.socket || r.token.as_ref() != Some(&intent.token)));
        written += decide(db,intent,dry,true,successor)?;
    }
    for (sock,row) in rows {
        if Instant::now() > deadline { return Err("audit deadline".into()); }
        let Some(token) = row.token else { continue; };
        if counts[&row.sid] != 1 || before.intents.iter().any(|i| i.sid == row.sid) { continue; }
        let lock = db.answer_lock(&format!("ompsdk:{}",row.sid));
        let Ok(_guard) = lock.try_lock() else { continue; };
        let state = load(db)?;
        if state.intents.iter().any(|i| i.sid == row.sid) { continue; }
        let original = before.sessions.iter().find(|e| e.sid == row.sid);
        if original.is_some() && (row.pool != "triage" || sock != &sockets[0]) { continue; }
        let intent = Intent { sid:row.sid, id:Uuid::new_v4().to_string(), socket:sock.clone(), pool:row.pool, stale:row.stale, token,
            boot:row.boot, prompt:row.prompt_id.ok_or("unknown prompt")?, incarnation:row.incarnation.ok_or("unknown incarnation")?,
            revision:row.revision.ok_or("unknown revision")?, quiet_s:row.quiet_s.filter(|s| *s>=86_400).ok_or("unproven quiet period")?, observed_ms,entry:original.cloned() };
        if !allowed(db,&intent,state.sessions.iter().find(|e| e.sid == intent.sid))? { continue; }
        if !dry { edit_state(db,true,|s| s.intents.push(intent.clone()))?; }
        written += decide(db,&intent,dry,false,false)?;
    }
    bookkeeping::sweep(db,sockets,dry)?;
    Ok(written)
}

#[cfg(test)]
mod tests;

mod stalled;
