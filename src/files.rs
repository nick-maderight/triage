//! Files a card hands the user to look over. A card stores their paths only. The daemon reads a
//! file when a client asks for it, writes nothing and keeps no copy.

use std::fs::OpenOptions;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const MAX_FILES: usize = 8;
pub const MAX_BYTES: u64 = 10 * 1024 * 1024;

pub fn resolve(raw: &[String], cwd: &str) -> Vec<String> {
    let home = std::env::var("HOME").ok();
    let cwd = Path::new(cwd);
    let mut out = Vec::new();
    for value in raw {
        let value = value.trim().trim_matches(|c| matches!(c, '`' | '"' | '\'')).trim();
        if value.is_empty() {
            continue;
        }
        let path = if let Some(rest) = value.strip_prefix("~/") {
            let Some(home) = home.as_deref() else { continue; };
            PathBuf::from(home).join(rest)
        } else {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                path
            } else if cwd.is_absolute() {
                // A bare value counts only when a file is there. It may be prose such as `none.`.
                let path = cwd.join(path);
                if !path.is_file() {
                    continue;
                }
                path
            } else {
                continue;
            }
        };
        if is_work_log(&path) {
            continue;
        }
        let text = path.to_string_lossy().into_owned();
        if !out.iter().any(|have: &String| have == &text) {
            out.push(text);
            if out.len() == MAX_FILES {
                break;
            }
        }
    }
    out
}

/// A work log is a session's own bookkeeping, so no card offers one for review. It is a
/// Markdown, Org or text file whose name holds `worklog` or `work log` as whole words, in any
/// case and with any separator.
fn is_work_log(path: &Path) -> bool {
    let notes = path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
        ["md", "markdown", "org", "txt"].iter().any(|kind| ext.eq_ignore_ascii_case(kind))
    });
    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()).filter(|_| notes) else {
        return false;
    };
    let mut previous = "";
    stem.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).any(|word| {
        let hit = ["worklog", "worklogs"].iter().any(|name| word.eq_ignore_ascii_case(name))
            || (previous.eq_ignore_ascii_case("work")
                && ["log", "logs"].iter().any(|name| word.eq_ignore_ascii_case(name)));
        previous = word;
        hit
    })
}

/// The files a reply hands over with no label. A paragraph that is only the path of a file on
/// disk points the user at that file. A path in a list or a sentence mostly names a changed file.
pub fn lone_paths(reply: &str) -> Vec<String> {
    let lines: Vec<&str> = reply.lines().map(str::trim).collect();
    lines
        .iter()
        .enumerate()
        .filter(|&(at, _)| {
            (at == 0 || lines[at - 1].is_empty()) && lines.get(at + 1).is_none_or(|next| next.is_empty())
        })
        .flat_map(|(_, line)| resolve(&[line.trim_matches('*').to_owned()], ""))
        .filter(|path| Path::new(path).is_file())
        .collect()
}

#[derive(Debug)]
pub struct Preview {
    pub content_type: &'static str,
    pub body: Vec<u8>,
    pub modified_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Missing,
    NotFile,
    Empty,
    TooLarge,
    Unsupported,
}

impl Refusal {
    pub fn status(self) -> axum::http::StatusCode {
        match self {
            Self::Missing => axum::http::StatusCode::NOT_FOUND,
            Self::NotFile | Self::Empty => axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            Self::TooLarge => axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            Self::Unsupported => axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE,
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Missing => "file not found",
            Self::NotFile => "not a regular file",
            Self::Empty => "file is empty",
            Self::TooLarge => "file is larger than 10 MB",
            Self::Unsupported => "no preview for this file type",
        }
    }
}

pub fn read(path: &Path) -> Result<Preview, Refusal> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NONBLOCK);
    let file = options.open(path).map_err(|_| Refusal::Missing)?;
    let meta = file.metadata().map_err(|_| Refusal::Missing)?;
    if !meta.is_file() {
        return Err(Refusal::NotFile);
    }
    if meta.len() == 0 {
        return Err(Refusal::Empty);
    }
    if meta.len() > MAX_BYTES {
        return Err(Refusal::TooLarge);
    }
    let mut body = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut body).map_err(|_| Refusal::Missing)?;
    if body.len() as u64 > MAX_BYTES {
        return Err(Refusal::TooLarge);
    }
    let modified_ms = meta.modified().ok().and_then(|time| {
        time.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as i64)
    });
    let (content_type, body) = classify(path, body)?;
    Ok(Preview { content_type, body, modified_ms })
}

/// Names the type a client is told and returns the body it gets. Only an email's text is changed.
fn classify(path: &Path, bytes: Vec<u8>) -> Result<(&'static str, Vec<u8>), Refusal> {
    if bytes.starts_with(b"%PDF-") {
        return Ok(("application/pdf", bytes));
    }
    if let Some(kind) = crate::uploads::sniff(&bytes) {
        return Ok((kind, bytes));
    }
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return Err(Refusal::Unsupported);
    }
    let text = String::from_utf8(bytes)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned());
    let ext = path.extension().and_then(|ext| ext.to_str()).map(str::to_ascii_lowercase);
    Ok(match ext.as_deref() {
        Some("csv") => ("text/csv; charset=utf-8", text.into_bytes()),
        Some("tsv" | "tab") => ("text/tab-separated-values; charset=utf-8", text.into_bytes()),
        Some("eml") => ("text/plain; charset=utf-8", fold_encoded(&text).into_bytes()),
        _ if is_email(&text) => ("text/plain; charset=utf-8", fold_encoded(&text).into_bytes()),
        _ => ("text/plain; charset=utf-8", text.into_bytes()),
    })
}

fn is_email(text: &str) -> bool {
    let mut count = 0usize;
    for line in text.lines().take(200) {
        if line.is_empty() {
            break;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        let Some((name, _)) = line.split_once(':') else { return false; };
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return false;
        }
        if matches!(name.to_ascii_lowercase().as_str(), "from" | "to" | "subject" | "date" | "message-id" | "mime-version") {
            count += 1;
        }
    }
    count >= 2
}

// shortcut: an email shows as its source, so quoted-printable and HTML-only mail read as written;
// add a MIME parser when such mail needs review.
fn fold_encoded(text: &str) -> String {
    fn alphabet(line: &str) -> bool {
        !line.is_empty() && line.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
    }
    fn encoded(line: &str) -> bool {
        line.len() >= 60 && alphabet(line)
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i].trim_end_matches('\r');
        if encoded(line) {
            let start = i;
            i += 1;
            while i < lines.len() {
                let next = lines[i].trim_end_matches('\r');
                if encoded(next) {
                    i += 1;
                    continue;
                }
                if alphabet(next) {
                    i += 1;
                }
                break;
            }
            let count = i - start;
            if count >= 2 {
                out.push_str(&format!("[encoded content, {count} lines]"));
            } else {
                out.push_str(line);
            }
        } else {
            out.push_str(line);
            i += 1;
        }
        if i < lines.len() {
            out.push('\n');
        }
    }
    if text.ends_with('\n') && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn dir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("triage-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn resolve_never_offers_a_work_log() {
        let logs = [
            "/p/worklog.md",
            "/p/Work Log.MD",
            "/p/WORKLOG.INTERNAL.org",
            "/p/triage-worklog.md",
            "/p/work_log.markdown",
            "/p/worklog.sync-conflict-20261118-141752-3YTVGFU.md",
            "/p/work-logs.txt",
        ];
        let kept = [
            "/p/work-logistics.md",
            "/p/network-log.md",
            "/p/worklog.csv",
            "/p/leads.csv",
            "/p/worklog/notes.md",
        ];
        let raw: Vec<String> = logs.iter().chain(&kept).map(|path| (*path).to_owned()).collect();
        assert_eq!(resolve(&raw, "/p"), kept);
    }

    #[test]
    fn resolve_expands_home_joins_cwd_dedupes_and_caps() {
        let root = dir("resolve");
        std::fs::write(root.join("c.csv"), "x").unwrap();
        let home = std::env::var("HOME").unwrap();
        let raw: Vec<String> = [
            "/abs/a.csv",
            "~/b.csv",
            "c.csv",
            " ./c.csv ",
            "`/abs/a.csv`",
            "/d.csv",
            "/e.csv",
            "/f.csv",
            "/g.csv",
            "/h.csv",
            "/i.csv",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let got = resolve(&raw, root.to_str().unwrap());
        assert_eq!(got[0], "/abs/a.csv");
        assert_eq!(got[1], format!("{home}/b.csv"));
        assert_eq!(got[2], root.join("c.csv").to_string_lossy());
        assert_eq!(got.len(), 8);
        assert_eq!(resolve(&["x.csv".to_owned()], ""), Vec::<String>::new());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn resolve_takes_a_bare_value_only_when_a_file_is_there() {
        let root = dir("bare");
        std::fs::write(root.join("leads.csv"), "x").unwrap();
        let raw = ["none.", "None", "n/a", "No file", "leads.csv", "/gone/draft.eml"].map(str::to_owned);
        let leads = root.join("leads.csv").to_string_lossy().into_owned();
        assert_eq!(resolve(&raw, root.to_str().unwrap()), [leads, "/gone/draft.eml".to_owned()]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_path_alone_in_its_paragraph_is_handed_over() {
        let root = dir("lone");
        std::fs::write(root.join("scope.md"), "x").unwrap();
        std::fs::write(root.join("worklog.md"), "x").unwrap();
        let scope = root.join("scope.md").to_string_lossy().into_owned();
        let missing = root.join("missing.md").to_string_lossy().into_owned();
        let log = root.join("worklog.md").to_string_lossy().into_owned();
        let dir_path = root.to_string_lossy().into_owned();
        assert_eq!(lone_paths(&format!("{scope}\n\nIt has eight items.")), [scope.clone()]);
        assert_eq!(lone_paths(&format!("Written.\n\n`{scope}`\n\nMore.")), [scope.clone()]);
        assert_eq!(lone_paths(&format!("Written.\n\n**{scope}**")), [scope.clone()]);
        assert_eq!(lone_paths(&format!("- {scope}\n- {log}")), Vec::<String>::new());
        assert_eq!(lone_paths(&format!("See {scope} for the scope.")), Vec::<String>::new());
        assert_eq!(lone_paths(&missing), Vec::<String>::new());
        assert_eq!(lone_paths(&dir_path), Vec::<String>::new());
        assert_eq!(lone_paths(&log), Vec::<String>::new());
        assert_eq!(lone_paths("/to-triage closes the CLI."), Vec::<String>::new());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn read_refuses_a_missing_path_a_directory_an_empty_file_and_an_oversized_one() {
        let root = dir("refuse");
        assert_eq!(read(&root.join("missing.csv")).unwrap_err(), Refusal::Missing);
        assert_eq!(read(&root).unwrap_err(), Refusal::NotFile);
        let empty = root.join("empty.txt");
        std::fs::write(&empty, b"").unwrap();
        assert_eq!(read(&empty).unwrap_err(), Refusal::Empty);
        let big = root.join("big.bin");
        let file = std::fs::File::create(&big).unwrap();
        file.set_len(MAX_BYTES + 1).unwrap();
        assert_eq!(read(&big).unwrap_err(), Refusal::TooLarge);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn read_refuses_a_fifo_without_waiting() {
        let root = dir("fifo");
        let fifo = root.join("pipe");
        std::ffi::CString::new(fifo.to_str().unwrap()).map(|name| unsafe {
            libc::mkfifo(name.as_ptr(), 0o600);
        }).unwrap();
        assert_eq!(read(&fifo).unwrap_err(), Refusal::NotFile);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn read_names_each_type_from_content_and_extension() {
        let root = dir("types");
        let pdf = root.join("x.bin");
        std::fs::write(&pdf, b"%PDF-1.4 hello").unwrap();
        assert_eq!(read(&pdf).unwrap().content_type, "application/pdf");
        let png = root.join("x.png");
        std::fs::write(&png, [137, 80, 78, 71, 13, 10, 26, 10, 0]).unwrap();
        assert_eq!(read(&png).unwrap().content_type, "image/png");
        let csv = root.join("x.csv");
        std::fs::write(&csv, "a,b\n1,2\n").unwrap();
        assert_eq!(read(&csv).unwrap().content_type, "text/csv; charset=utf-8");
        let tsv = root.join("x.tsv");
        std::fs::write(&tsv, "a\tb\n").unwrap();
        assert_eq!(read(&tsv).unwrap().content_type, "text/tab-separated-values; charset=utf-8");
        let txt = root.join("x.txt");
        std::fs::write(&txt, "hello").unwrap();
        assert_eq!(read(&txt).unwrap().content_type, "text/plain; charset=utf-8");
        let bin = root.join("x.zip");
        std::fs::write(&bin, [b'P', b'K', 3, 4, 0, 0]).unwrap();
        assert_eq!(read(&bin).unwrap_err(), Refusal::Unsupported);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_script_file_is_served_as_plain_text() {
        let root = dir("html");
        let path = root.join("page.html");
        std::fs::write(&path, "<script>window.__pwned=1</script>\n").unwrap();
        let preview = read(&path).unwrap();
        assert_eq!(preview.content_type, "text/plain; charset=utf-8");
        assert!(String::from_utf8(preview.body).unwrap().contains("<script>"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_email_folds_its_encoded_lines() {
        let root = dir("eml");
        let body = "From: a@example.com\nTo: b@example.com\nSubject: hi\nMIME-Version: 1.0\n\nHello\n".to_owned()
            + &"A".repeat(76)
            + "\n"
            + &"B".repeat(76)
            + "\n";
        let path = root.join("draft.eml");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(body.as_bytes()).unwrap();
        let preview = read(&path).unwrap();
        let text = String::from_utf8(preview.body).unwrap();
        assert!(text.contains("[encoded content, 2 lines]"));
        assert!(!text.contains(&"A".repeat(76)));
        let lone = root.join("lone.eml");
        std::fs::write(&lone, "A".repeat(64) + "\n").unwrap();
        let lone = String::from_utf8(read(&lone).unwrap().body).unwrap();
        assert!(lone.contains(&"A".repeat(64)));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn folding_an_email_keeps_the_line_after_an_encoded_run() {
        let run = "A".repeat(76);
        assert_eq!(
            fold_encoded(&format!("{run}\n{run}\nQUJD\n\nBye\n")),
            "[encoded content, 3 lines]\n\nBye\n"
        );
        assert_eq!(
            fold_encoded(&format!("{run}\n{run}\n--boundary--\n")),
            "[encoded content, 2 lines]\n--boundary--\n"
        );
    }

    #[test]
    fn a_csv_and_a_plain_text_file_keep_their_long_encoded_looking_lines() {
        let root = dir("unfolded");
        let text = format!("{}\n{}\n", "A".repeat(76), "B".repeat(76));
        for name in ["keys.csv", "keys.txt"] {
            let path = root.join(name);
            std::fs::write(&path, &text).unwrap();
            assert_eq!(String::from_utf8(read(&path).unwrap().body).unwrap(), text);
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
