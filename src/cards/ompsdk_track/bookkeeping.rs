use super::*;
use std::io;
use std::sync::LazyLock;

const DAY: Duration = Duration::from_secs(86_400);

#[derive(Default)]
struct Observations {
    boots: Vec<(PathBuf, String)>,
    entries: HashMap<String, (Vec<u8>, Instant)>,
}

// After a service restart, measure a fresh day before changing the tracker.
static SEEN: LazyLock<Mutex<HashMap<PathBuf, Observations>>> = LazyLock::new(Mutex::default);

pub(super) fn reset(db: &Db) {
    SEEN.lock().unwrap_or_else(|p| p.into_inner()).remove(db.path());
}

impl Observations {
    fn ready(&mut self, sid: &str, fingerprint: &[u8], now: Instant) -> bool {
        let saved = self.entries.entry(sid.to_owned()).or_insert_with(|| (fingerprint.to_vec(), now));
        if saved.0 != fingerprint {
            *saved = (fingerprint.to_vec(), now);
        }
        now.duration_since(saved.1) >= DAY
    }
}

type Inventory = (Vec<(PathBuf, String)>, HashSet<String>);

fn inventory(sockets: &[PathBuf]) -> Result<Inventory, String> {
    if sockets.is_empty() { return Err("no daemon socket inventory".into()); }
    let mut boots = Vec::with_capacity(sockets.len());
    let mut held = HashSet::new();
    for socket in sockets {
        let (boot, rows) = ompsdk::admin_inventory(socket)?;
        boots.push((socket.clone(), boot));
        held.extend(rows.into_iter().map(|row| row.sid));
    }
    boots.sort();
    Ok((boots, held))
}

fn recoverable(entry: &Entry) -> bool {
    entry.parked || entry.cut || entry.closing || entry.forget || entry.plan_into.is_some() || entry.planning ||
        entry.executor.is_some() || entry.cuts != 0 || entry.revived_ms != 0 || !entry.answers.is_empty() ||
        !entry.brief.is_empty() || entry.sid.is_empty() || entry.sid.contains('/')
}

fn transcript_exists(root: &Path, sid: &str) -> io::Result<bool> {
    let suffix = format!("_{sid}.jsonl");
    for dir in fs::read_dir(root)? {
        let dir = dir?;
        let kind = dir.file_type()?;
        if kind.is_symlink() { return Err(io::Error::other("cannot attribute a linked session directory")); }
        if !kind.is_dir() { continue; }
        for file in fs::read_dir(dir.path())? {
            if file?.file_name().as_encoded_bytes().ends_with(suffix.as_bytes()) { return Ok(true); }
        }
    }
    Ok(false)
}

fn protected(db: &Db, entry: &Entry, root: &Path) -> Result<bool, String> {
    if recoverable(entry) || transcript_exists(root, &entry.sid).map_err(|e| format!("transcript inventory: {e}"))? {
        return Ok(true);
    }
    let uri = card_source(entry).uri;
    if db.unresolved_cards().map_err(|e| e.to_string())?.iter().any(|c| c.source.uri == uri) { return Ok(true); }
    lease_held(&entry.sid)?.ok_or_else(|| "lease inventory incomplete".to_owned())
}

pub(super) fn sweep(db: &Db, sockets: &[PathBuf], dry_run: bool) -> Result<(), String> {
    if dry_run { return Ok(()); }
    let result = sweep_inner(db, sockets);
    if result.is_err() { reset(db); }
    result
}

fn sweep_inner(db: &Db, sockets: &[PathBuf]) -> Result<(), String> {
    let state = load(db)?;
    if state.sessions.iter().all(recoverable) { reset(db); return Ok(()); }
    let (boots, held) = inventory(sockets)?;
    let mut all = SEEN.lock().unwrap_or_else(|p| p.into_inner());
    let observed = all.entry(db.path().to_owned()).or_default();
    if observed.boots != boots {
        observed.entries.clear();
        observed.boots = boots;
    }
    observed.entries.retain(|sid, _| state.sessions.iter().any(|entry| &entry.sid == sid));
    let root = PathBuf::from(std::env::var_os("HOME").ok_or("no transcript home")?).join(".omp/agent/sessions");
    for old in state.sessions {
        let sid = &old.sid;
        if recoverable(&old) || held.contains(sid) || state.intents.iter().any(|i| &i.sid == sid) {
            observed.entries.remove(sid);
            continue;
        }
        let lock = db.answer_lock(&format!("ompsdk:{sid}"));
        let Ok(_lock) = lock.try_lock() else { observed.entries.remove(sid); continue };
        let current = load(db)?;
        if current.intents.iter().any(|i| &i.sid == sid) { observed.entries.remove(sid); continue; }
        let Some(entry) = current.sessions.into_iter().find(|e| &e.sid == sid) else {
            observed.entries.remove(sid);
            continue;
        };
        if protected(db, &entry, &root)? {
            observed.entries.remove(sid);
            continue;
        }
        let fingerprint = serde_json::to_vec(&entry).map_err(|e| e.to_string())?;
        if !observed.ready(sid, &fingerprint, Instant::now()) { continue; }
        let (final_boots, held) = inventory(sockets)?;
        if observed.boots != final_boots { observed.entries.clear(); break; }
        if !held.contains(sid) && !protected(db, &entry, &root)? {
            edit(db, |s| s.sessions.retain(|e| &e.sid != sid || serde_json::to_vec(e).ok().as_ref() != Some(&fingerprint)))?;
        }
        observed.entries.remove(sid);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ompsdk_missing_sid_needs_a_whole_day_with_the_same_tracker_entry() {
        let now = Instant::now();
        let mut obs = Observations::default();
        assert!(!obs.ready("sid", b"a", now));
        assert!(!obs.ready("sid", b"a", now + DAY - Duration::from_secs(1)));
        assert!(!obs.ready("sid", b"b", now + DAY));
        assert!(obs.ready("sid", b"b", now + DAY + DAY));
        assert!(!Observations::default().ready("sid", b"b", now + DAY + DAY));
    }
}
