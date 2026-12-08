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

fn truncate(s: &str, max: usize) -> String {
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
        "{}  {}  {}  {}  {}",
        pad("STATUS", w_status),
        pad("ID", w_id),
        pad("GROUP", w_group),
        pad("PROVIDER", w_kind),
        "ACTION"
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
