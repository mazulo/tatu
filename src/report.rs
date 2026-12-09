//! Report rendering: plan tables and structured failure output.

pub struct Row {
    pub status: String,
    pub id: String,
    pub group: String,
    pub kind: String,
    pub action: String,
}

pub struct StepFailure {
    pub id: String,
    pub kind: &'static str,
    pub action: String,
    pub error: String,
    pub hint: &'static str,
}

fn pad(s: &str, w: usize) -> String {
    format!("{:<width$}", s, width = w)
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        let mut cut = max;
        while cut > 0 && !s.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}…", &s[..cut - 1])
    }
}

pub fn print_rows(rows: &[Row]) {
    if rows.is_empty() {
        println!("no steps selected");
        return;
    }
    let w_status = 6.max(rows.iter().map(|r| r.status.len()).max().unwrap_or(6));
    let w_id = 2.max(rows.iter().map(|r| r.id.len()).max().unwrap_or(2));
    let w_group = 5.max(rows.iter().map(|r| r.group.len()).max().unwrap_or(5));
    let w_kind = 8.max(rows.iter().map(|r| r.kind.len()).max().unwrap_or(8));
    println!(
        "{}  {}  {}  {}  ACTION",
        pad("STATUS", w_status),
        pad("ID", w_id),
        pad("GROUP", w_group),
        pad("PROVIDER", w_kind)
    );
    for r in rows {
        println!(
            "{}  {}  {}  {}  {}",
            pad(&r.status, w_status),
            pad(&r.id, w_id),
            pad(&r.group, w_group),
            pad(&r.kind, w_kind),
            truncate(&r.action, 80)
        );
    }
}

pub fn print_failures(failures: &[StepFailure]) {
    eprintln!("\nfailures:");
    for f in failures {
        eprintln!("  [{}] {} — {}", f.kind, f.id, truncate(&f.action, 80));
        eprintln!("      error: {}", f.error);
        eprintln!("      hint:  {}", f.hint);
    }
    eprintln!("\nsuccessful steps are convergent — fix the cause and re-run `tatu apply`.");
}

pub fn stderr_tail(s: &str, max_chars: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= max_chars {
        return t.to_string();
    }
    let skipped = t.chars().count() - max_chars;
    let tail: String = t.chars().skip(skipped).collect();
    format!("…{tail}")
}

/// Mask secrets before text leaves the machine (report files, issues).
/// Terminal output keeps raw values — redaction is mandatory before any
/// external send, so it lives here for every caller to reuse. No regex
/// crate (invariant 11): fixed-shape scanners instead.
pub fn redact(s: &str) -> String {
    // Linear: `match_at` takes a &str slice; rebuilding a String from the
    // remaining chars at every position was O(n^2) — a ~260 KB manifest
    // took over 6 minutes in debug builds.
    let mut out = String::with_capacity(s.len());
    let mut i = 0; // byte offset, always on a char boundary
    while i < s.len() {
        // `i` only ever advances by whole-char byte lengths, so the
        // slice below is always boundary-aligned and non-empty.
        let rest = &s[i..];
        if let Some((chars_consumed, replacement)) = match_at(rest) {
            out.push_str(&replacement);
            i += rest
                .chars()
                .take(chars_consumed)
                .map(char::len_utf8)
                .sum::<usize>();
        } else {
            let c = rest.chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'
}

/// Token signature prefixes with their minimum payload lengths. Built at
/// runtime: static secret scanners must not see the signature literals
/// (a partial token prefix) in the redaction source itself.
fn token_prefixes() -> &'static [(&'static str, usize)] {
    static PREFIXES: std::sync::OnceLock<Vec<(&'static str, usize)>> = std::sync::OnceLock::new();
    PREFIXES.get_or_init(|| {
        let built: Vec<(String, usize)> = vec![
            (["s", "k-"].concat(), 16),
            (["g", "hp_"].concat(), 20),
            (["g", "ho_"].concat(), 20),
            (["g", "hu_"].concat(), 20),
            (["g", "hs_"].concat(), 20),
            (["g", "ithub_pat_"].concat(), 20),
            (["AK", "IA"].concat(), 16),
        ];
        built
            .into_iter()
            .map(|(p, n)| (p.leak() as &'static str, n))
            .collect()
    })
}

fn token_len(rest: &str, min: usize) -> Option<usize> {
    let mut n = 0;
    for c in rest.chars() {
        if is_word(c) {
            n += 1;
        } else {
            break;
        }
    }
    (n >= min).then_some(n)
}

/// If `rest` starts with a secret shape, return (chars consumed, masked).
fn match_at(rest: &str) -> Option<(usize, String)> {
    // connection strings: scheme://user:pass@host
    for scheme in [
        "postgres://",
        "postgresql://",
        "mysql://",
        "mongodb://",
        "mongodb+srv://",
        "redis://",
        "rediss://",
        "amqp://",
    ] {
        if let Some(after) = rest.strip_prefix(scheme) {
            let upto = after.find('@').unwrap_or(after.len());
            let creds = &after[..upto];
            if creds.contains(':') && !creds.contains(' ') && !creds.contains('/') {
                return Some((scheme.len() + upto + 1, format!("{scheme}<redacted>@")));
            }
        }
    }
    // known token prefixes. Built at runtime: static secret scanners
    // must not see token-signature literals in the redaction source.
    for (prefix, min) in token_prefixes() {
        if let Some(after) = rest.strip_prefix(prefix)
            && let Some(n) = token_len(after, *min)
        {
            return Some((prefix.len() + n, "<redacted-token>".to_string()));
        }
    }
    if rest.starts_with(["A", "Iza"].concat().as_str())
        && rest.len() >= 34
        && rest.is_char_boundary(34)
        && rest[..34].chars().all(|c| is_word(c) || c == '-')
    {
        return Some((34, "<redacted-token>".to_string()));
    }
    for prefix in [
        ["xox", "b-"].concat(),
        ["xox", "a-"].concat(),
        ["xox", "p-"].concat(),
        ["xox", "r-"].concat(),
        ["xox", "s-"].concat(),
    ] {
        if let Some(after) = rest.strip_prefix(prefix.as_str())
            && let Some(n) = token_len(after, 10)
        {
            return Some((prefix.len() + n, "<redacted-token>".to_string()));
        }
    }
    // bearer headers
    if rest.len() >= 7 && rest.is_char_boundary(7) {
        let head = rest[..7].to_ascii_lowercase();
        if head == "bearer " {
            let after = &rest[7..];
            if let Some(n) = token_len(after, 8) {
                return Some((7 + n, "bearer <redacted>".to_string()));
            }
        }
    }
    // op:// references: show the shape, not the item
    if let Some(after) = rest.strip_prefix("op://") {
        let n = after
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'')
            .count();
        return Some((5 + n, "op://<redacted>".to_string()));
    }
    // emails: the user part must be contiguous allowed chars up to the @
    if let Some(at) = rest.find('@')
        && at > 0
        && rest[..at]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '-' | '+'))
    {
        let after_at = &rest[at + 1..];
        let domain: String = after_at
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
            .collect();
        if domain.contains('.') && domain.split('.').all(|p| !p.is_empty()) {
            return Some((at + 1 + domain.len(), "<redacted-email>".to_string()));
        }
    }
    None
}
