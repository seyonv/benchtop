//! Everything tbtui knows about the outside world: cached tasks, harnesses,
//! models, job directories, and the harbor processes it spawns.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::SystemTime;

// ------------------------------------------------------------------- tasks

#[derive(Debug, Clone)]
pub struct TaskMeta {
    pub name: String,
    pub description: String,
    /// One-line gloss for the task list. Falls back to instruction.md when the
    /// manifest has no description - see `derive_summary`.
    pub summary: String,
    pub difficulty: String, // easy | medium | hard | ""
    pub category: String,
    pub tags: Vec<String>,
    pub expert_min: Option<f64>,
    pub junior_min: Option<f64>,
    pub cpus: Option<i64>,
    pub memory_mb: Option<i64>,
    pub allow_internet: Option<bool>,
    pub instruction: String,
    pub dir: PathBuf,
}

/// The opening line of a function definition and the name it declares, or
/// None.
///
/// humanevalfix ships no `[task] description` and no docstrings, so the
/// signature embedded in instruction.md - `def max_fill(grid, capacity)` - is
/// the only text that tells one of its 164 tasks from another.
fn signature(line: &str) -> Option<(String, String)> {
    let t = line.trim();
    let kw = ["def ", "fn ", "func ", "function "]
        .into_iter()
        .find(|k| t.starts_with(k))?;
    let rest = &t[kw.len()..];
    let name_end = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    if name_end == 0 || !rest[name_end..].trim_start().starts_with('(') {
        return None;
    }
    let sig = t.trim_end_matches([':', '{', ' ']).to_string();
    Some((sig, rest[..name_end].to_string()))
}

/// True when `name` is called somewhere in `s` - the bare identifier followed
/// by an open paren, so `fill` does not match `max_fill(`.
fn calls(s: &str, name: &str) -> bool {
    s.match_indices(name)
        .filter(|(i, _)| {
            s[..*i]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
        })
        .any(|(i, _)| s[i + name.len()..].trim_start().starts_with('('))
}

/// Walks `s` tracking bracket nesting outside string literals. Returns the
/// depth left open at the end, and the byte offset of the first comma seen at
/// depth zero.
fn scan_brackets(s: &str) -> (i32, Option<usize>) {
    let (mut depth, mut quote, mut comma) = (0i32, None::<char>, None);
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 && comma.is_none() => comma = Some(i),
            _ => {}
        }
    }
    (depth, comma)
}

/// Everything up to the first comma that is not inside brackets or a string.
///
/// Test lines carry a debugging message - `assert max_fill(grid, 1) == 6,
/// "Error"` - and only the assertion itself is worth the column.
fn before_trailing_message(s: &str) -> &str {
    match scan_brackets(s) {
        (_, Some(i)) => &s[..i],
        (_, None) => s,
    }
}

/// The first assertion in `instruction` that exercises `name`, stripped of the
/// `assert` keyword and any trailing failure message.
///
/// On a dataset like humanevalfix the prose is the same sentence on every
/// task, so a worked example - `max_fill([[0,0,1,0]], 1) == 6` - is the only
/// thing that can say what the function is for. 161 of the 164 tasks have one.
fn worked_example(instruction: &str, name: &str) -> Option<String> {
    /// A long list literal is written across several lines; an assertion cut
    /// at the first newline reads as `== [` and says nothing.
    const MAX_CONTINUATION_LINES: usize = 4;

    let lines: Vec<&str> = instruction.lines().collect();
    lines.iter().enumerate().find_map(|(i, line)| {
        let body = line.trim().strip_prefix("assert ")?;
        if !calls(body, name) {
            return None;
        }
        let mut whole = body.to_string();
        for next in lines[i + 1..].iter().take(MAX_CONTINUATION_LINES) {
            if scan_brackets(&whole).0 <= 0 {
                break;
            }
            whole.push(' ');
            whole.push_str(next.trim());
        }
        let example = collapse_ws(before_trailing_message(&whole));
        (!example.is_empty()).then_some(example)
    })
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first run of prose lines: blanks, markdown headings and code-ish lines
/// before it are skipped, and it ends at the next blank line.
fn first_paragraph(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if out.is_empty() {
            let code_ish = t.is_empty()
                || t.starts_with('#')
                || line.starts_with([' ', '\t'])
                || signature(line).is_some();
            if code_ish {
                continue;
            }
        } else if t.is_empty() {
            break;
        }
        out.push(t);
    }
    collapse_ws(&out.join(" "))
}

/// The gloss shown in the task list: the manifest description when there is
/// one, else whatever instruction.md can be made to say.
///
/// The signature leads rather than trails because the list column truncates
/// from the right. What follows it is a worked example from the task's own
/// tests where there is one, because a dataset that ships no description
/// usually ships no per-task prose either - on humanevalfix the paragraph is
/// the same sentence 164 times, and only the example says what the function
/// does. Prose is the fallback for the tasks with no assertion to show.
pub fn derive_summary(description: &str, instruction: &str) -> String {
    let described = collapse_ws(description);
    if !described.is_empty() {
        return described;
    }
    let Some((sig, name)) = instruction.lines().find_map(signature) else {
        return first_paragraph(instruction);
    };
    let gloss = worked_example(instruction, &name)
        .unwrap_or_else(|| first_paragraph(instruction));
    if gloss.is_empty() {
        return sig;
    }
    format!("{sig} — {gloss}")
}

/// `'2G'` -> 2048, `'512M'` -> 512, `'2048'` -> 2048.
pub fn parse_size_mb(s: &str) -> Option<i64> {
    let s = s.trim().trim_end_matches(['b', 'B', 'i']);
    let (num, mult) = match s.chars().last()? {
        'g' | 'G' => (&s[..s.len() - 1], 1024.0),
        'm' | 'M' => (&s[..s.len() - 1], 1.0),
        _ => (s, 1.0),
    };
    num.trim().parse::<f64>().ok().map(|n| (n * mult) as i64)
}

/// RAM the task asks for. humanevalfix writes `memory = '2G'` where
/// terminal-bench writes `memory_mb = 2048`; both have to read as MB or the
/// env line shows "? MB ram" on a whole benchmark.
pub fn parse_memory_mb(env: Option<&toml::Value>) -> Option<i64> {
    let env = env?;
    if let Some(n) = env.get("memory_mb").and_then(|x| x.as_integer()) {
        return Some(n);
    }
    let raw = env.get("memory")?;
    raw.as_integer().or_else(|| parse_size_mb(raw.as_str()?))
}

pub fn difficulty_rank(difficulty: &str) -> u8 {
    match difficulty {
        "easy" => 0,
        "medium" => 1,
        "hard" => 2,
        _ => 1, // unknown sorts with medium; the badge shows "?"
    }
}

/// Least complex first: difficulty, then expert time estimate, then name.
pub fn complexity_sort(tasks: &mut [TaskMeta]) {
    tasks.sort_by(|a, b| {
        difficulty_rank(&a.difficulty)
            .cmp(&difficulty_rank(&b.difficulty))
            .then(
                a.expert_min
                    .unwrap_or(f64::MAX)
                    .total_cmp(&b.expert_min.unwrap_or(f64::MAX)),
            )
            .then(a.name.cmp(&b.name))
    });
}

/// Where harbor keeps downloaded tasks.
pub fn cache_root() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".cache/harbor/tasks/packages")
}

/// Directory names harbor might have cached `dataset` under.
///
/// Harbor stores `terminal-bench/terminal-bench-2-1` under `terminal-bench`
/// but `humanevalfix` under `humanevalfix`, so both the leaf and the org part
/// are worth trying. Matching is exact: `swe-bench-2-1` must never resolve to
/// a directory called `swe-bench`. Mirrors `cache_candidates` in tbrun.py.
pub fn cache_candidates(dataset: &str) -> Vec<String> {
    let name = dataset.split('@').next().unwrap_or(dataset);
    let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty()).collect();
    let Some(leaf) = parts.last() else {
        return Vec::new();
    };
    let mut out = vec![leaf.to_string()];
    if parts.len() > 1 && parts[0] != *leaf {
        out.push(parts[0].to_string());
    }
    out
}

/// Find the cached package dir for a dataset like "terminal-bench/terminal-bench-2-1".
pub fn package_dir(dataset: &str) -> Option<PathBuf> {
    let root = cache_root();
    cache_candidates(dataset)
        .into_iter()
        .map(|n| root.join(n))
        .find(|p| p.is_dir())
}

/// `harbor download` exports into the current working directory unless `-o`
/// says otherwise, which is how 164 task directories once landed in a repo
/// root. The output dir is therefore not optional here.
pub fn download_argv(dataset: &str, cache: &Path) -> Vec<String> {
    vec![
        "harbor".into(),
        "download".into(),
        dataset.into(),
        "-o".into(),
        cache.to_string_lossy().into_owned(),
    ]
}

pub fn scan_tasks(dataset: &str) -> Vec<TaskMeta> {
    let Some(pkg) = package_dir(dataset) else {
        return Vec::new();
    };
    let mut tasks: Vec<TaskMeta> = Vec::new();
    let Ok(entries) = fs::read_dir(&pkg) else {
        return tasks;
    };
    for entry in entries.flatten() {
        let task_dir = entry.path();
        if !task_dir.is_dir() {
            continue;
        }
        // Prefer the newest hash dir that holds a task.toml; fall back to the
        // task dir itself for flat layouts.
        let mut versions: Vec<(SystemTime, PathBuf)> = fs::read_dir(&task_dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && p.join("task.toml").is_file())
            .map(|p| {
                let t = fs::metadata(&p)
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                (t, p)
            })
            .collect();
        versions.sort();
        let dir = match versions.pop() {
            Some((_, p)) => p,
            None if task_dir.join("task.toml").is_file() => task_dir.clone(),
            None => continue,
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(meta) = parse_task(&dir, &name) {
            tasks.push(meta);
        }
    }
    complexity_sort(&mut tasks);
    tasks
}

fn parse_task(dir: &Path, name: &str) -> Option<TaskMeta> {
    let text = fs::read_to_string(dir.join("task.toml")).ok()?;
    let doc: toml::Value = text.parse().ok()?;
    let task = doc.get("task");
    let meta = doc.get("metadata");
    let env = doc.get("environment");
    let get_str = |v: Option<&toml::Value>, key: &str| -> String {
        v.and_then(|t| t.get(key))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string()
    };
    let get_f64 = |v: Option<&toml::Value>, key: &str| -> Option<f64> {
        v.and_then(|t| t.get(key)).and_then(|x| {
            x.as_float().or_else(|| x.as_integer().map(|i| i as f64))
        })
    };
    let mut tags: Vec<String> = meta
        .and_then(|m| m.get("tags"))
        .and_then(|t| t.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if tags.is_empty() {
        tags = task
            .and_then(|t| t.get("keywords"))
            .and_then(|t| t.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
    }
    let instruction = ["instruction.md", "instructions.md", "task.md", "prompt.md"]
        .iter()
        .find_map(|f| fs::read_to_string(dir.join(f)).ok())
        .unwrap_or_default();
    let description = get_str(task, "description");
    Some(TaskMeta {
        name: name.to_string(),
        summary: derive_summary(&description, &instruction),
        description,
        difficulty: get_str(meta, "difficulty").to_lowercase(),
        category: get_str(meta, "category"),
        tags,
        expert_min: get_f64(meta, "expert_time_estimate_min"),
        junior_min: get_f64(meta, "junior_time_estimate_min"),
        cpus: env
            .and_then(|e| e.get("cpus"))
            .and_then(|x| x.as_integer()),
        memory_mb: parse_memory_mb(env),
        allow_internet: env
            .and_then(|e| e.get("allow_internet"))
            .and_then(|x| x.as_bool()),
        instruction,
        dir: dir.to_path_buf(),
    })
}

// --------------------------------------------------------------- task files

#[derive(Debug, Clone, Default)]
pub struct TaskFiles {
    pub listing: Vec<(String, u64)>, // every file in the task dir: relpath, size
}

const MAX_FILE_BYTES: u64 = 200_000;

/// Reading order: what the task asks for, then what it declares, then the
/// rest alphabetically.
fn listing_rank(rel: &str) -> u8 {
    match rel {
        "instruction.md" | "instructions.md" | "task.md" | "prompt.md" => 0,
        "task.toml" | "task.yaml" | "task.yml" => 1,
        "README.md" => 2,
        _ => 3,
    }
}

/// A verifiers environment reads from its README, then what it declares.
fn vf_listing_rank(rel: &str) -> u8 {
    match rel {
        "README.md" => 0,
        "pyproject.toml" => 1,
        _ => 2,
    }
}

/// Index every file in the task (or, with `verifiers`, the environment's
/// source). Called lazily per task and cached by the app.
/// Bodies are not read here - the files tab reads the one file it is showing.
pub fn load_task_files(dir: &Path, verifiers: bool) -> TaskFiles {
    let rank = if verifiers { vf_listing_rank } else { listing_rank };
    let mut tf = TaskFiles::default();
    build_listing(dir, dir, &mut tf.listing);
    tf.listing.sort_by(|a, b| rank(&a.0).cmp(&rank(&b.0)).then(a.0.cmp(&b.0)));
    tf
}

/// Contents of one task file, for the file browser. Same size/binary rules
/// as the tab loaders.
pub fn read_task_file(task_dir: &Path, rel: &str) -> String {
    let path = task_dir.join(rel);
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if size > MAX_FILE_BYTES {
        return format!("({} KB - too large to show here)", size / 1024);
    }
    match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(_) => format!("(binary file, {size} bytes)"),
    }
}

fn build_listing(root: &Path, dir: &Path, out: &mut Vec<(String, u64)>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            build_listing(root, &p, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            out.push((rel.display().to_string(), size));
        }
    }
}

pub fn human_size(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{} KB", bytes / 1024),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

// ---------------------------------------------------------------- harnesses

#[derive(Debug, Clone)]
pub struct HarnessInfo {
    pub name: String,
    pub summary: String,
    pub uses_llm: bool,
}

pub const NO_MODEL_AGENTS: [(&str, &str); 2] = [
    ("oracle", "runs the task's own reference solution - the score ceiling, $0"),
    ("nop", "does nothing at all - the score floor, $0"),
];

pub const KNOWN_AGENTS: [(&str, &str); 8] = [
    ("terminus-2", "Terminal-Bench's own reference harness"),
    ("terminus-1", "Terminal-Bench's older reference harness"),
    ("mini-swe-agent", "~100-line minimal harness - the classic reading reference"),
    ("swe-agent", "the SWE-agent harness"),
    ("claude-code", "Claude Code driving the container"),
    ("codex", "OpenAI Codex CLI"),
    ("openhands", "OpenHands"),
    ("aider", "aider"),
];

/// The enum from `harbor run --help`, captured 2026-09-01. Used when the live
/// parse fails (harbor missing, help format changed).
pub const FALLBACK_AGENTS: &str = "aider|antigravity-cli|antigravity-sdk|claude-code|cline-cli|codex|computer-1|copilot-cli|cortex-code|cursor-cli|deerflow|devin|dspy-rlm|eve|fx|gemini-cli|goose|grok-build|hermes|junie|kimi-cli|kimi-code|langgraph|mcode|mimo|mini-swe-agent|nemo-agent|nop|openclaw|opencode|openhands|openhands-sdk|oracle|pi|qwen-coder|rovodev-cli|swe-agent|terminus|terminus-1|terminus-2|trae-agent|vibe";

fn summary_for(name: &str) -> (String, bool) {
    for (n, s) in NO_MODEL_AGENTS {
        if n == name {
            return (s.to_string(), false);
        }
    }
    for (n, s) in KNOWN_AGENTS {
        if n == name {
            return (s.to_string(), true);
        }
    }
    ("harbor built-in agent".to_string(), true)
}

/// Extract the -a enum from `harbor run --help`. The help wraps the enum in a
/// fixed-width column with prose to the right, so read that column only.
pub fn parse_agent_enum(help: &str) -> Option<Vec<String>> {
    let lines: Vec<&str> = help.lines().collect();
    let start_line = lines.iter().position(|l| l.contains("--agent"))?;
    // Char index, not byte index: the help's box-drawing chars are multi-byte.
    let col = lines[start_line].chars().position(|c| c == '[')?;
    let mut buf = String::new();
    for line in &lines[start_line..] {
        let chars: Vec<char> = line.chars().collect();
        if col >= chars.len() {
            continue;
        }
        let field: String = chars[col..].iter().collect();
        // The enum column ends at the first run of two spaces.
        let chunk = match field.find("  ") {
            Some(i) => &field[..i],
            None => field.trim_end_matches(['│', ' ']),
        };
        let done = chunk.contains(']');
        buf.push_str(chunk.trim_end_matches([']', '│', ' ']));
        if done {
            break;
        }
    }
    let names: Vec<String> = buf
        .trim_start_matches('[')
        .split('|')
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
        .map(str::to_string)
        .collect();
    if names.len() >= 5 {
        Some(names)
    } else {
        None
    }
}

/// Full harness list, recommended ones first, then the rest alphabetically.
// ---------------------------------------------------------------- datasets

#[derive(Debug, Clone)]
pub struct DatasetInfo {
    pub name: String,
    /// Task count from the catalog. Only a hint - it sizes a benchmark you
    /// have not downloaded yet.
    pub tasks: usize,
    pub what: String,
    /// Tasks actually on disk. `None` means it has not been downloaded.
    pub cached: Option<usize>,
}

impl DatasetInfo {
    pub fn is_ready(&self) -> bool {
        self.cached.is_some()
    }

    /// What to show in the STATUS column.
    pub fn status(&self) -> String {
        match self.cached {
            Some(n) => format!("{n} ready"),
            None => "not downloaded".into(),
        }
    }
}

/// `tools/datasets.json`, shared with tbrun.py so the menu and this UI can
/// never disagree about which benchmarks exist.
pub fn shipped_catalog_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../datasets.json")
}

fn catalog_path(tbrun_py: Option<&Path>) -> PathBuf {
    tbrun_py
        .and_then(|p| p.parent())
        .map(|d| d.join("datasets.json"))
        .filter(|p| p.is_file())
        .unwrap_or_else(shipped_catalog_path)
}

pub fn parse_catalog(text: &str) -> Vec<DatasetInfo> {
    let Ok(doc) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let Some(items) = doc.get("datasets").and_then(|d| d.as_array()) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|d| {
            let name = d.get("name")?.as_str()?.to_string();
            Some(DatasetInfo {
                name,
                tasks: d.get("tasks").and_then(|t| t.as_u64()).unwrap_or(0) as usize,
                what: d.get("what").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                cached: None,
            })
        })
        .collect()
}

/// Catalog order first, then anything else already in the cache. `count` maps
/// a dataset name to how many tasks are on disk.
pub fn merge_catalog(
    catalog: Vec<DatasetInfo>,
    on_disk: &[String],
    count: impl Fn(&str) -> Option<usize>,
) -> Vec<DatasetInfo> {
    let mut out: Vec<DatasetInfo> = catalog
        .into_iter()
        .map(|d| DatasetInfo { cached: count(&d.name), ..d })
        .collect();
    // A catalog entry can be cached under its org (terminal-bench/... lives in
    // packages/terminal-bench), so match on every directory it could occupy.
    let claimed: Vec<String> = out
        .iter()
        .flat_map(|d| cache_candidates(&d.name))
        .collect();
    for dir in on_disk {
        if claimed.iter().any(|c| c == dir) {
            continue;
        }
        out.push(DatasetInfo {
            name: dir.clone(),
            tasks: 0,
            what: "already downloaded on this machine".into(),
            cached: count(dir),
        });
    }
    out
}

/// `tbrun native` argv. SWE-bench's harbor packages pin amd64 images, which
/// docker refuses outright on an arm64 host, so those tasks do not run at all
/// until they are pointed at the native builds. tbrun.py owns that decision -
/// it is all-or-nothing over the run's tasks and it asks the registry which
/// builds exist - because duplicating it here would be a third divergent copy
/// of cache logic. `task` scopes the decision to a single task, exactly as
/// `-i` does for tbrun itself.
pub fn native_argv(tbrun_py: &Path, dataset: &str, task: Option<&str>,
                   print_source: bool) -> Vec<String> {
    let mut argv = vec![
        "python3".into(),
        tbrun_py.display().to_string(),
        "native".into(),
        dataset.into(),
    ];
    if let Some(task) = task {
        argv.push("-i".into());
        argv.push(task.into());
    }
    if print_source {
        argv.push("--print-source".into());
    }
    argv
}

fn run_native(tbrun_py: Option<&Path>, dataset: &str, task: Option<&str>,
              print_source: bool) -> Option<String> {
    let argv = native_argv(tbrun_py?, dataset, task, print_source);
    let out = Command::new(&argv[0]).args(&argv[1..]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Some(text).filter(|t| !t.is_empty())
}

/// Point a freshly downloaded dataset at native images, returning what tbrun
/// said. `None` when there is no tbrun.py to ask.
pub fn retarget_native(tbrun_py: Option<&Path>, dataset: &str) -> Option<String> {
    run_native(tbrun_py, dataset, None, false)
}

/// The directory harbor must build from for this task, if the plain dataset
/// name would resolve to the wrong images. `harbor run -d NAME` re-resolves
/// the dataset into a cache of its own, so a retargeted Dockerfile is only
/// honoured via `-p`.
pub fn native_source(tbrun_py: Option<&Path>, dataset: &str,
                     task: Option<&str>) -> Option<String> {
    run_native(tbrun_py, dataset, task, true)
}

/// Task dirs harbor has downloaded for `dataset`, if any.
pub fn count_cached_tasks(dataset: &str) -> Option<usize> {
    let pkg = package_dir(dataset)?;
    let n = fs::read_dir(&pkg)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && has_task_manifest(p))
        .count();
    (n > 0).then_some(n)
}

fn has_task_manifest(dir: &Path) -> bool {
    if ["task.toml", "task.yaml", "task.yml"]
        .iter()
        .any(|m| dir.join(m).is_file())
    {
        return true;
    }
    // Versioned layout: <task>/<hash>/task.toml
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| e.path().is_dir() && e.path().join("task.toml").is_file())
}

fn cached_dataset_dirs() -> Vec<String> {
    let mut dirs: Vec<String> = fs::read_dir(cache_root())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter_map(|p| p.file_name()?.to_str().map(str::to_string))
        .collect();
    dirs.sort();
    dirs
}

/// Fetch a dataset into the harbor cache. Blocking - callers run it on a
/// background thread.
pub fn download_dataset(dataset: &str) -> Result<(), String> {
    let cache = cache_root();
    if let Err(e) = fs::create_dir_all(&cache) {
        return Err(format!("cannot use {}: {e}", cache.display()));
    }
    let argv = download_argv(dataset, &cache);
    let out = Command::new(&argv[0])
        .args(&argv[1..])
        .output()
        .map_err(|e| format!("could not run harbor download: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let detail = strip_ansi(stderr.trim())
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    Err(format!("download of {dataset} failed: {detail}"))
}

/// The picker's rows: the catalog, marked ready or not, plus any other
/// dataset already sitting in the harbor cache.
pub fn dataset_list(tbrun_py: Option<&Path>) -> Vec<DatasetInfo> {
    let catalog = fs::read_to_string(catalog_path(tbrun_py))
        .map(|t| parse_catalog(&t))
        .unwrap_or_default();
    merge_catalog(catalog, &cached_dataset_dirs(), count_cached_tasks)
}

// ---------------------------------------------------------------- harnesses

pub fn harness_list() -> Vec<HarnessInfo> {
    let live = Command::new("harbor")
        .args(["run", "--help"])
        .env("NO_COLOR", "1")
        .env("TERM", "dumb")
        .env("COLUMNS", "200")
        .output()
        .ok()
        .and_then(|o| parse_agent_enum(&String::from_utf8_lossy(&o.stdout)));
    let mut names: Vec<String> = live.unwrap_or_else(|| {
        FALLBACK_AGENTS.split('|').map(str::to_string).collect()
    });
    let recommended = [
        "terminus-2", "claude-code", "mini-swe-agent", "codex", "oracle", "nop",
    ];
    names.sort();
    names.dedup();
    let mut out: Vec<HarnessInfo> = Vec::new();
    for r in recommended {
        if let Some(pos) = names.iter().position(|n| n == r) {
            names.remove(pos);
            let (summary, uses_llm) = summary_for(r);
            out.push(HarnessInfo { name: r.to_string(), summary, uses_llm });
        }
    }
    for n in names {
        let (summary, uses_llm) = summary_for(&n);
        out.push(HarnessInfo { name: n, summary, uses_llm });
    }
    out
}

// ------------------------------------------------------------------- models

#[derive(Debug, Clone)]
pub struct ModelChoice {
    pub name: String,
    pub provider: String,
}

pub fn model_list() -> Vec<ModelChoice> {
    let m = |name: &str, provider: &str| ModelChoice {
        name: name.to_string(),
        provider: provider.to_string(),
    };
    vec![
        m("claude-haiku-4-5", "Anthropic"),
        m("claude-sonnet-5", "Anthropic"),
        m("claude-opus-5", "Anthropic"),
        m("gpt-5-mini", "OpenAI"),
        m("gpt-5", "OpenAI"),
        m("gemini-2.5-flash", "Google"),
        m("gemini-3-pro-preview", "Google"),
    ]
}

/// Models downloaded into the local Ollama daemon, as `ollama/{name}` ids.
/// `None` = daemon unreachable; `Some(vec![])` = daemon up, nothing pulled.
pub fn ollama_models() -> Option<Vec<ModelChoice>> {
    let out = Command::new("curl")
        .args(["-s", "-m", "2", "http://localhost:11434/api/tags"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_ollama_tags(&String::from_utf8_lossy(&out.stdout))
}

pub fn parse_ollama_tags(json: &str) -> Option<Vec<ModelChoice>> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let models = v.get("models")?.as_array()?;
    Some(
        models
            .iter()
            .filter_map(|m| m.get("name")?.as_str().map(String::from))
            .map(|name| ModelChoice {
                name: format!("ollama/{name}"),
                provider: "Ollama".into(),
            })
            .collect(),
    )
}

/// Harnesses whose LLM loop runs host-side through litellm, which speaks to a
/// local Ollama daemon directly. Not exhaustive - the "custom…" row accepts a
/// typed `ollama/…` id for any harness, so this list only gates the picker rows.
///
/// mini-swe-agent looks like it belongs here and does not. harbor's
/// `MiniSweAgent` is a `BaseInstalledAgent`: it installs itself into the task
/// container and runs litellm there, not on the host. Picking an Ollama model
/// for it fails outright - "No API key found for model 'ollama/…'. Please set
/// MSWEA_API_KEY" - so offering the rows only wastes a container build. See
/// TODOS.md for what it would take to make them real.
pub const LITELLM_HARNESSES: [&str; 2] = ["terminus-2", "terminus-1"];

pub fn model_visible(harness: &str, model: &str) -> bool {
    !model.starts_with("ollama/") || LITELLM_HARNESSES.contains(&harness)
}

pub fn key_var_for(model: &str) -> Option<&'static str> {
    // Before the substring table: `ollama/gpt-oss:20b` must not match "gpt".
    if model.starts_with("ollama/") {
        return None;
    }
    let low = model.to_lowercase();
    for (needle, var) in [
        ("claude", "ANTHROPIC_API_KEY"),
        ("gpt", "OPENAI_API_KEY"),
        ("o1", "OPENAI_API_KEY"),
        ("o3", "OPENAI_API_KEY"),
        ("gemini", "GOOGLE_API_KEY"),
    ] {
        if low.contains(needle) {
            return Some(var);
        }
    }
    None
}

// ---------------------------------------------------------------------- auth

/// What credentials exist right now. Captured once when the model picker or
/// confirm screen opens - never per frame - and read by the picker rows,
/// preflight, and launch_env, so all three always agree.
#[derive(Debug, Clone, Default)]
pub struct AuthSnapshot {
    pub anthropic_key: bool,
    pub openai_key: bool,
    pub google_key: bool,
    /// CLAUDE_CODE_OAUTH_TOKEN from `claude setup-token` (subscription).
    pub claude_oauth: bool,
    /// ~/.codex/auth.json from `codex login` (ChatGPT subscription).
    pub codex_login: bool,
}

impl AuthSnapshot {
    pub fn capture() -> Self {
        let set = |var: &str| std::env::var(var).map(|v| !v.is_empty()).unwrap_or(false);
        AuthSnapshot {
            anthropic_key: set("ANTHROPIC_API_KEY"),
            openai_key: set("OPENAI_API_KEY"),
            google_key: set("GOOGLE_API_KEY"),
            claude_oauth: set("CLAUDE_CODE_OAUTH_TOKEN"),
            codex_login: dirs::home_dir()
                .map(|h| h.join(".codex").join("auth.json").is_file())
                .unwrap_or(false),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AuthStatus {
    pub ok: bool,
    pub label: String,
}

/// How a (harness, model) pair will authenticate; None for unknown providers,
/// which harbor validates itself.
pub fn auth_status(snap: &AuthSnapshot, harness: &str, model: &str) -> Option<AuthStatus> {
    let st = |ok, label: &str| Some(AuthStatus { ok, label: label.into() });
    if model.starts_with("ollama/") {
        return st(true, "local, free");
    }
    match key_var_for(model) {
        Some("ANTHROPIC_API_KEY") => {
            if harness == "claude-code" && snap.claude_oauth {
                st(true, "subscription (oauth)")
            } else if snap.anthropic_key {
                st(true, "API key")
            } else {
                st(false, "no auth - ANTHROPIC_API_KEY or `claude setup-token`")
            }
        }
        Some("OPENAI_API_KEY") => {
            if harness == "codex" && snap.codex_login {
                st(true, "codex login (subscription)")
            } else if snap.openai_key {
                st(true, "API key")
            } else {
                st(false, "no auth - OPENAI_API_KEY or `codex login`")
            }
        }
        Some("GOOGLE_API_KEY") => {
            if snap.google_key {
                st(true, "API key")
            } else {
                st(false, "no auth - GOOGLE_API_KEY not set")
            }
        }
        _ => None,
    }
}

/// Env vars to set on the spawned harbor process so subscription logins are
/// used instead of per-call API billing.
pub fn launch_env(snap: &AuthSnapshot, harness: &str) -> Vec<(String, String)> {
    let mut env = Vec::new();
    // Subscription preferred over a per-call key when both exist - the whole
    // point of the login is not being billed per token.
    if harness == "codex" && snap.codex_login {
        env.push(("CODEX_FORCE_AUTH_JSON".into(), "1".into()));
    }
    if harness == "claude-code" && snap.claude_oauth && !snap.anthropic_key {
        env.push(("CLAUDE_FORCE_OAUTH".into(), "1".into()));
    }
    env
}

// ----------------------------------------------------------------- preflight

#[derive(Debug, Clone)]
pub struct Check {
    pub label: String,
    pub ok: bool,
    pub detail: String,
}

pub fn preflight(harness: &str, harness_uses_llm: bool, model: Option<&str>) -> Vec<Check> {
    let mut checks = Vec::new();
    let harbor = which("harbor");
    checks.push(Check {
        label: "harbor".into(),
        ok: harbor.is_some(),
        detail: harbor.unwrap_or_else(|| "not on PATH (uv tool install harbor)".into()),
    });
    let docker_ok = Command::new("docker")
        .arg("info")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    checks.push(Check {
        label: "docker".into(),
        ok: docker_ok,
        detail: if docker_ok { "running".into() } else { "not usable".into() },
    });
    if harness_uses_llm {
        match model {
            None => checks.push(Check {
                label: "model".into(),
                ok: false,
                detail: "this harness needs a model; none picked".into(),
            }),
            Some(m) => {
                let snap = AuthSnapshot::capture();
                if let Some(st) = auth_status(&snap, harness, m) {
                    let mut detail = st.label;
                    for (k, v) in launch_env(&snap, harness) {
                        detail.push_str(&format!(" - will set {k}={v}"));
                    }
                    checks.push(Check { label: "auth".into(), ok: st.ok, detail });
                }
                if m.starts_with("ollama/") {
                    let up = ollama_models().is_some();
                    checks.push(Check {
                        label: "ollama".into(),
                        ok: up,
                        detail: if up {
                            "daemon reachable at localhost:11434".into()
                        } else {
                            "daemon not reachable - is `ollama serve` running?".into()
                        },
                    });
                }
            }
        }
    }
    checks
}

fn which(bin: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|p| p.join(bin))
        .find(|p| p.is_file())
        .map(|p| p.display().to_string())
}

// --------------------------------------------------------------------- jobs

#[derive(Debug, Clone, PartialEq)]
pub enum JobStatus {
    Running,
    Complete,
    Interrupted,
    Empty, // directory exists but no result.json and nothing we started
}

#[derive(Debug, Clone)]
pub struct JobRow {
    pub name: String,
    pub dir: PathBuf,
    pub agent: String,
    pub model: String,
    pub status: JobStatus,
    pub mean: Option<f64>,
    pub completed: i64,
    pub total: i64,
    pub cost_usd: Option<f64>,
}

pub fn scan_jobs(jobs_dir: &Path, running_names: &[String]) -> Vec<JobRow> {
    let mut rows = Vec::new();
    let Ok(entries) = fs::read_dir(jobs_dir) else {
        return rows;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !dir.is_dir() || name.starts_with('.') {
            continue;
        }
        let is_running = running_names.contains(&name);
        let result = fs::read_to_string(dir.join("result.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
        let mut row = JobRow {
            name,
            dir,
            agent: String::new(),
            model: String::new(),
            status: if is_running { JobStatus::Running } else { JobStatus::Empty },
            mean: None,
            completed: 0,
            total: 0,
            cost_usd: None,
        };
        if let Some(r) = result {
            let stats = &r["stats"];
            row.total = r["n_total_trials"].as_i64().unwrap_or(0);
            row.completed = stats["n_completed_trials"].as_i64().unwrap_or(0);
            row.cost_usd = stats["cost_usd"].as_f64();
            if let Some(evals) = stats["evals"].as_object() {
                if let Some((key, ev)) = evals.iter().next() {
                    row.agent = key.split("__").next().unwrap_or("").to_string();
                    row.mean = ev["metrics"][0]["mean"].as_f64();
                }
            }
            if row.agent.is_empty() {
                if let Some(agents) = r["agents"].as_array() {
                    row.agent = agents
                        .first()
                        .and_then(|a| a["name"].as_str())
                        .unwrap_or("")
                        .to_string();
                    row.model = agents
                        .first()
                        .and_then(|a| a["model"].as_str())
                        .unwrap_or("")
                        .to_string();
                }
            }
            if !is_running {
                row.status = if r["finished_at"].is_null() {
                    JobStatus::Interrupted
                } else {
                    JobStatus::Complete
                };
            }
        }
        rows.push(row);
    }
    rows.sort_by(|a, b| b.name.cmp(&a.name)); // newest first
    rows
}

// ----------------------------------------------------------- spawning harbor

pub struct RunningJob {
    pub job_name: String,
    pub child: Child,
}

pub struct RunSpec {
    pub dataset: String,
    pub task: Option<String>, // None = whole dataset
    pub harness: String,
    pub model: Option<String>,
    pub n_concurrent: u32,
    /// Set when the task's images were retargeted: harbor must build from this
    /// directory rather than re-resolve the dataset by name.
    pub source_dir: Option<String>,
}

pub fn harbor_argv(spec: &RunSpec, jobs_dir: &Path, job_name: &str) -> Vec<String> {
    let source = match &spec.source_dir {
        Some(dir) => vec!["-p".to_string(), dir.clone()],
        None => vec!["-d".to_string(), spec.dataset.clone()],
    };
    let mut argv: Vec<String> = vec!["harbor".into(), "run".into()];
    argv.extend(source);
    if let Some(task) = &spec.task {
        argv.push("-i".into());
        argv.push(task.clone());
    }
    argv.push("-a".into());
    argv.push(spec.harness.clone());
    if let Some(model) = &spec.model {
        argv.push("-m".into());
        argv.push(model.clone());
    }
    argv.push("-n".into());
    argv.push(spec.n_concurrent.to_string());
    argv.push("-o".into());
    argv.push(jobs_dir.display().to_string());
    argv.push("--job-name".into());
    argv.push(job_name.to_string());
    argv
}

pub fn spawn_run(spec: &RunSpec, jobs_dir: &Path) -> std::io::Result<RunningJob> {
    let job_name = timestamp_name();
    let log_dir = jobs_dir.join(".logs");
    fs::create_dir_all(&log_dir)?;
    let log = log_dir.join(format!("{job_name}.log"));
    let log_file = fs::File::create(&log)?;
    let argv = harbor_argv(spec, jobs_dir, &job_name);
    let mut cmd = Command::new(&argv[0]);
    for (k, v) in launch_env(&AuthSnapshot::capture(), &spec.harness) {
        cmd.env(k, v);
    }
    let child = cmd
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_file.try_clone()?))
        .stderr(Stdio::from(log_file))
        .spawn()?;
    Ok(RunningJob { job_name, child })
}

pub fn timestamp_name() -> String {
    // Matches harbor's own default job-name format: 2026-09-01__12-12-51
    let out = Command::new("date")
        .arg("+%Y-%m-%d__%H-%M-%S")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    if out.is_empty() {
        format!("job-{}", std::process::id())
    } else {
        out
    }
}

/// Read the tail of a log file with ANSI escapes stripped.
pub fn read_log_tail(path: &Path, max_lines: usize) -> Vec<String> {
    let Ok(text) = fs::read_to_string(path) else {
        return vec!["(no log yet)".into()];
    };
    let clean = strip_ansi(&text);
    let lines: Vec<&str> = clean.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].iter().map(|s| s.to_string()).collect()
}

pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for n in chars.by_ref() {
                    if n.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                chars.next();
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

// -------------------------------------------------------------- harbor view

/// Spawn `harbor view` on the jobs dir, wait for its URL to appear in the
/// log, and open the browser. Returns the URL if the server printed one.
pub fn start_harbor_view(jobs_dir: &Path) -> std::io::Result<(Child, PathBuf)> {
    let log_dir = jobs_dir.join(".logs");
    fs::create_dir_all(&log_dir)?;
    let log = log_dir.join("harbor-view.log");
    let log_file = fs::File::create(&log)?;
    let child = Command::new("harbor")
        .arg("view")
        .arg(jobs_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_file.try_clone()?))
        .stderr(Stdio::from(log_file))
        .spawn()?;
    Ok((child, log))
}

pub fn find_view_url(log: &Path) -> Option<String> {
    let text = fs::read_to_string(log).ok()?;
    let clean = strip_ansi(&text);
    let idx = clean.find("http://")?;
    let url: String = clean[idx..]
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'')
        .collect();
    Some(url)
}

pub fn open_in_browser(url: &str) {
    let _ = Command::new("open")
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

// -------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn task(name: &str, diff: &str, expert: Option<f64>) -> TaskMeta {
        TaskMeta {
            name: name.into(),
            description: String::new(),
            summary: String::new(),
            difficulty: diff.into(),
            category: String::new(),
            tags: vec![],
            expert_min: expert,
            junior_min: None,
            cpus: None,
            memory_mb: None,
            allow_internet: None,
            instruction: String::new(),
            dir: PathBuf::new(),
        }
    }

    /// Verbatim shape of a humanevalfix instruction.md, which is the case the
    /// whole summary fallback exists for.
    const HUMANEVALFIX_INSTRUCTION: &str = "\
Please fix the function in Python__115.py such that all test cases pass.
Environment has been set up for you to start working.

# Problem Statement
def max_fill(grid, capacity):
    import math
    return sum([math.floor(sum(arr)/capacity) for arr in grid])

def check(max_fill):
    assert True, \"This prints if this assert fails 1 (good for debugging!)\"
    assert max_fill([[0,0,1,0], [0,1,0,0]], 1) == 6, \"Error\"
";

    #[test]
    fn summary_prefers_the_manifest_description() {
        let got = derive_summary("  Implement an adaptive\n  rejection sampler. ", "ignored");
        assert_eq!(got, "Implement an adaptive rejection sampler.");
    }

    #[test]
    fn summary_leads_with_the_signature_when_there_is_no_description() {
        // The prose is identical on all 164 humanevalfix tasks; the signature
        // is the only distinguishing text, so it must come first - the list
        // column truncates from the right.
        let got = derive_summary("", HUMANEVALFIX_INSTRUCTION);
        assert!(got.starts_with("def max_fill(grid, capacity)"), "{got}");
    }

    #[test]
    fn summary_shows_a_worked_example_rather_than_boilerplate() {
        // What the function is for comes from the test, not from the sentence
        // every task in the dataset repeats.
        let got = derive_summary("", HUMANEVALFIX_INSTRUCTION);
        assert_eq!(
            got,
            "def max_fill(grid, capacity) — max_fill([[0,0,1,0], [0,1,0,0]], 1) == 6"
        );
        assert!(!got.contains("Please fix"), "boilerplate must not survive: {got}");
    }

    #[test]
    fn worked_example_skips_asserts_about_other_functions() {
        // `assert True` and a helper's assertion are not this task's example,
        // and `fill(` must not match inside `max_fill(`.
        let instruction = "def max_fill(grid):\n\nassert True, \"noise\"\n\
            assert helper(3) == 1\nassert max_fill([[1]]) == 1\n";
        assert_eq!(
            derive_summary("", instruction),
            "def max_fill(grid) — max_fill([[1]]) == 1"
        );
        assert!(!calls("max_fill(x)", "fill"), "must not match mid-identifier");
    }

    #[test]
    fn worked_example_follows_an_assertion_across_lines() {
        // humanevalfix wraps its long list literals, and the first physical
        // line of one of those asserts ends at "== [".
        let instruction = "def f(xs):\n\nassert f('a') == [\n  'a',\n  'b',\n]\n";
        assert_eq!(derive_summary("", instruction), "def f(xs) — f('a') == [ 'a', 'b', ]");
    }

    #[test]
    fn trailing_failure_message_is_cut_but_inner_commas_are_kept() {
        assert_eq!(
            before_trailing_message("f([1, 2], \"a,b\") == 3, \"Error, really\""),
            "f([1, 2], \"a,b\") == 3"
        );
        assert_eq!(before_trailing_message("f(1) == 2"), "f(1) == 2");
    }

    #[test]
    fn summary_falls_back_to_the_first_prose_paragraph() {
        let instruction = "# Heading\n\nBuild a widget that hums.\nIt must hum in C.\n\nLater prose.";
        assert_eq!(
            derive_summary("", instruction),
            "Build a widget that hums. It must hum in C."
        );
        assert_eq!(derive_summary("", ""), "");
    }

    #[test]
    fn summary_ignores_a_bare_def_keyword() {
        // "define the protocol" must not be mistaken for a signature.
        let got = derive_summary("", "define the protocol below\n");
        assert_eq!(got, "define the protocol below");
    }

    #[test]
    fn memory_reads_both_spellings() {
        let toml_env = |s: &str| s.parse::<toml::Value>().expect("valid toml");
        // terminal-bench
        assert_eq!(parse_memory_mb(Some(&toml_env("memory_mb = 2048"))), Some(2048));
        // humanevalfix - a string with a unit suffix, which used to read "? MB"
        assert_eq!(parse_memory_mb(Some(&toml_env("memory = '2G'"))), Some(2048));
        assert_eq!(parse_memory_mb(Some(&toml_env("memory = '512M'"))), Some(512));
        assert_eq!(parse_memory_mb(Some(&toml_env("memory = '5Gi'"))), Some(5120));
        assert_eq!(parse_memory_mb(Some(&toml_env("memory = 1024"))), Some(1024));
        assert_eq!(parse_memory_mb(Some(&toml_env("cpus = 1"))), None);
        assert_eq!(parse_memory_mb(None), None);
        assert_eq!(parse_size_mb("nonsense"), None);
    }

    #[test]
    fn listing_puts_the_instruction_and_manifest_first() {
        let mut listing = [
            ("tests/test.sh".to_string(), 1u64),
            ("task.toml".to_string(), 1),
            ("environment/Dockerfile".to_string(), 1),
            ("instruction.md".to_string(), 1),
            ("README.md".to_string(), 1),
        ];
        listing.sort_by(|a, b| listing_rank(&a.0).cmp(&listing_rank(&b.0)).then(a.0.cmp(&b.0)));
        let names: Vec<&str> = listing.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "instruction.md",
                "task.toml",
                "README.md",
                "environment/Dockerfile",
                "tests/test.sh"
            ]
        );
    }

    #[test]
    fn files_listing_puts_readme_then_pyproject_first_only_for_verifiers() {
        let dir = std::env::temp_dir().join(format!("tbtui-vf-listing-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("pkg")).unwrap();
        for f in ["README.md", "pyproject.toml", "instruction.md", "pkg/a.py"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let names = |tf: TaskFiles| tf.listing.into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(
            names(load_task_files(&dir, true)),
            ["README.md", "pyproject.toml", "instruction.md", "pkg/a.py"]
        );
        assert_eq!(
            names(load_task_files(&dir, false)),
            ["instruction.md", "README.md", "pkg/a.py", "pyproject.toml"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ranks_least_to_most_complex() {
        let mut ts = vec![
            task("h-slow", "hard", Some(120.0)),
            task("e-slow", "easy", Some(60.0)),
            task("m", "medium", Some(30.0)),
            task("e-fast", "easy", Some(5.0)),
            task("h-fast", "hard", Some(15.0)),
            task("e-unknown", "easy", None),
        ];
        complexity_sort(&mut ts);
        let names: Vec<&str> = ts.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["e-fast", "e-slow", "e-unknown", "m", "h-fast", "h-slow"]);
    }

    #[test]
    fn unknown_difficulty_sorts_with_medium() {
        let mut ts = vec![
            task("hard", "hard", Some(1.0)),
            task("mystery", "", Some(1.0)),
            task("easy", "easy", Some(1.0)),
        ];
        complexity_sort(&mut ts);
        let names: Vec<&str> = ts.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["easy", "mystery", "hard"]);
    }

    #[test]
    fn parses_agent_enum_from_wrapped_help() {
        let help = "\
│ --agent               -a      [aider|antigravity-cli  Agent to run, or a     │
│                               |claude-code|codex|min  custom agent import    │
│                               i-swe-agent|nop|oracle  path                   │
│                               |terminus-2]            (module.path:ClassNa…  │
";
        let names = parse_agent_enum(help).expect("should parse");
        assert!(names.contains(&"aider".to_string()));
        assert!(names.contains(&"mini-swe-agent".to_string()));
        assert!(names.contains(&"terminus-2".to_string()));
        assert!(names.contains(&"oracle".to_string()));
        assert!(!names.iter().any(|n| n.contains(' ')));
    }

    #[test]
    fn fallback_agent_list_is_well_formed() {
        let names: Vec<&str> = FALLBACK_AGENTS.split('|').collect();
        assert!(names.len() > 30);
        for n in names {
            assert!(n
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'));
        }
    }

    #[test]
    fn harbor_argv_single_task_with_model() {
        let spec = RunSpec {
            dataset: "terminal-bench/terminal-bench-2-1".into(),
            task: Some("fix-code-vulnerability".into()),
            harness: "terminus-2".into(),
            model: Some("claude-haiku-4-5".into()),
            n_concurrent: 1,
            source_dir: None,
        };
        let argv = harbor_argv(&spec, Path::new("/tmp/jobs"), "j1");
        assert_eq!(
            argv,
            vec![
                "harbor", "run", "-d", "terminal-bench/terminal-bench-2-1",
                "-i", "fix-code-vulnerability", "-a", "terminus-2",
                "-m", "claude-haiku-4-5", "-n", "1", "-o", "/tmp/jobs",
                "--job-name", "j1",
            ]
        );
    }

    #[test]
    fn harbor_argv_whole_dataset_no_model() {
        let spec = RunSpec {
            dataset: "d".into(),
            task: None,
            harness: "oracle".into(),
            model: None,
            n_concurrent: 4,
            source_dir: None,
        };
        let argv = harbor_argv(&spec, Path::new("jobs"), "j2");
        assert!(!argv.contains(&"-i".to_string()));
        assert!(!argv.contains(&"-m".to_string()));
        assert!(argv.contains(&"4".to_string()));
    }

    #[test]
    fn cache_candidates_prefers_the_leaf_then_the_org() {
        assert_eq!(
            cache_candidates("terminal-bench/terminal-bench-2-1"),
            vec!["terminal-bench-2-1", "terminal-bench"]
        );
        assert_eq!(cache_candidates("humanevalfix"), vec!["humanevalfix"]);
    }

    #[test]
    fn cache_candidates_ignores_a_version_suffix() {
        assert_eq!(cache_candidates("humanevalfix@1.0"), vec!["humanevalfix"]);
    }

    #[test]
    fn cache_candidates_never_truncates_a_real_name() {
        // The old rule trimmed trailing digits, so `swe-bench-2-1` could
        // resolve to a cached `swe-bench`. It must not.
        assert_eq!(cache_candidates("swe-bench-2-1"), vec!["swe-bench-2-1"]);
    }

    #[test]
    fn harbor_argv_builds_from_the_retargeted_dir_when_there_is_one() {
        // -d would re-resolve the dataset and lose the arm64 images.
        let spec = RunSpec {
            dataset: "swebench-verified".into(),
            task: Some("astropy__astropy-13579".into()),
            harness: "oracle".into(),
            model: None,
            n_concurrent: 1,
            source_dir: Some("/c/packages/swebench-verified".into()),
        };
        let argv = harbor_argv(&spec, Path::new("jobs"), "j3");
        assert_eq!(argv[2..4], ["-p", "/c/packages/swebench-verified"]);
        assert!(!argv.contains(&"-d".to_string()));
    }

    #[test]
    fn native_argv_asks_tbrun_not_harbor() {
        // The all-or-nothing image decision lives in tbrun.py; tbtui only asks.
        let argv = native_argv(Path::new("/r/tools/tbrun.py"), "swebench-verified",
                               None, false);
        assert_eq!(
            argv,
            vec!["python3", "/r/tools/tbrun.py", "native", "swebench-verified"]
        );
    }

    #[test]
    fn native_argv_scopes_to_one_task_when_asked() {
        let argv = native_argv(Path::new("/r/tbrun.py"), "swebench-verified",
                               Some("astropy__astropy-13579"), true);
        assert_eq!(
            argv,
            vec!["python3", "/r/tbrun.py", "native", "swebench-verified", "-i",
                 "astropy__astropy-13579", "--print-source"]
        );
    }

    #[test]
    fn download_argv_always_names_the_cache_dir() {
        // `harbor download` exports into the CWD without -o, which is how 164
        // task directories once landed in the repo root.
        let argv = download_argv("humanevalfix", Path::new("/c/packages"));
        assert_eq!(
            argv,
            vec!["harbor", "download", "humanevalfix", "-o", "/c/packages"]
        );
    }

    #[test]
    fn catalog_parses_name_count_and_explanation() {
        let json = r#"{"datasets":[
            {"name":"humanevalfix","tasks":164,"what":"repair a function"},
            {"name":"gso","tasks":102,"what":"make repos faster"}
        ]}"#;
        let got = parse_catalog(json);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].name, "humanevalfix");
        assert_eq!(got[0].tasks, 164);
        assert_eq!(got[1].what, "make repos faster");
    }

    #[test]
    fn catalog_survives_a_missing_or_broken_file() {
        assert!(parse_catalog("not json at all").is_empty());
        assert!(parse_catalog(r#"{"datasets":[]}"#).is_empty());
    }

    #[test]
    fn the_shipped_catalog_is_well_formed() {
        let text = std::fs::read_to_string(shipped_catalog_path())
            .expect("tools/datasets.json should ship with tbtui");
        let got = parse_catalog(&text);
        assert!(got.len() > 5, "got {} datasets", got.len());
        for d in &got {
            assert!(!d.name.is_empty());
            assert!(!d.what.is_empty(), "{} has no explanation", d.name);
            assert!(d.tasks > 0, "{} has no task count", d.name);
        }
        assert!(got.iter().any(|d| d.name == "humanevalfix"));
        assert!(got.iter().any(|d| d.name.contains("terminal-bench")));
    }

    #[test]
    fn merge_marks_cached_datasets_ready_and_keeps_catalog_order() {
        let catalog = parse_catalog(
            r#"{"datasets":[
                {"name":"humanevalfix","tasks":164,"what":"a"},
                {"name":"gso","tasks":102,"what":"b"}
            ]}"#,
        );
        let cached = |n: &str| match n {
            "humanevalfix" => Some(164usize),
            _ => None,
        };
        let merged = merge_catalog(catalog, &[], cached);
        assert_eq!(merged[0].name, "humanevalfix");
        assert_eq!(merged[0].cached, Some(164));
        assert_eq!(merged[1].name, "gso");
        assert_eq!(merged[1].cached, None);
    }

    #[test]
    fn merge_appends_cached_datasets_missing_from_the_catalog() {
        let catalog = parse_catalog(
            r#"{"datasets":[{"name":"gso","tasks":102,"what":"b"}]}"#,
        );
        let on_disk = vec!["gso".to_string(), "some-private-bench".to_string()];
        let merged = merge_catalog(catalog, &on_disk, |_| Some(7));
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[1].name, "some-private-bench");
        assert_eq!(merged[1].cached, Some(7));
        assert!(merged[1].what.contains("downloaded"));
    }

    #[test]
    fn merge_does_not_duplicate_a_catalog_entry_cached_under_its_org() {
        let catalog = parse_catalog(
            r#"{"datasets":[{"name":"terminal-bench/terminal-bench-2-1","tasks":89,
                "focus":"terminal","what":"c"}]}"#,
        );
        let merged = merge_catalog(catalog, &["terminal-bench".to_string()], |_| Some(89));
        assert_eq!(merged.len(), 1, "org dir should not appear as its own row");
    }

    #[test]
    fn strips_ansi_sequences() {
        assert_eq!(strip_ansi("\u{1b}[1;32mok\u{1b}[0m done"), "ok done");
    }

    #[test]
    fn key_vars() {
        assert_eq!(key_var_for("claude-opus-5"), Some("ANTHROPIC_API_KEY"));
        assert_eq!(key_var_for("gpt-5"), Some("OPENAI_API_KEY"));
        assert_eq!(key_var_for("mystery-model"), None);
        // Local models never demand an API key, even when the name would
        // substring-match a vendor ("gpt" in gpt-oss).
        assert_eq!(key_var_for("ollama/qwen3:4b"), None);
        assert_eq!(key_var_for("ollama/gpt-oss:20b"), None);
    }

    #[test]
    fn parses_ollama_tags() {
        let json = r#"{"models":[{"name":"qwen3:4b","size":1},{"name":"gpt-oss:20b"}]}"#;
        let models = parse_ollama_tags(json).unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].name, "ollama/qwen3:4b");
        assert_eq!(models[0].provider, "Ollama");
        assert!(parse_ollama_tags("not json").is_none());
        assert!(parse_ollama_tags("{}").is_none());
        assert_eq!(parse_ollama_tags(r#"{"models":[]}"#).unwrap().len(), 0);
    }

    #[test]
    fn ollama_models_visible_only_for_litellm_harnesses() {
        assert!(model_visible("terminus-2", "ollama/qwen3:4b"));
        // Verified against a real run: mini-swe-agent's loop lives in the
        // container, so an Ollama row for it is a dead end, not a free run.
        assert!(!model_visible("mini-swe-agent", "ollama/qwen3:4b"));
        assert!(!model_visible("claude-code", "ollama/qwen3:4b"));
        assert!(!model_visible("codex", "ollama/qwen3:4b"));
        // Non-local models are visible everywhere.
        assert!(model_visible("claude-code", "claude-opus-5"));
        assert!(model_visible("terminus-2", "gpt-5"));
    }

    fn snap(
        anthropic: bool,
        openai: bool,
        claude_oauth: bool,
        codex_login: bool,
    ) -> AuthSnapshot {
        AuthSnapshot {
            anthropic_key: anthropic,
            openai_key: openai,
            google_key: false,
            claude_oauth,
            codex_login,
        }
    }

    #[test]
    fn auth_status_prefers_subscription_logins() {
        let s = snap(false, false, true, true);
        let claude = auth_status(&s, "claude-code", "claude-opus-5").unwrap();
        assert!(claude.ok && claude.label.contains("subscription"));
        let codex = auth_status(&s, "codex", "gpt-5").unwrap();
        assert!(codex.ok && codex.label.contains("codex login"));
        // The same logins do nothing for harnesses that can't use them.
        assert!(!auth_status(&s, "terminus-2", "claude-opus-5").unwrap().ok);
        assert!(!auth_status(&s, "terminus-2", "gpt-5").unwrap().ok);
    }

    #[test]
    fn auth_status_falls_back_to_api_keys_and_fails_plainly() {
        let keys = snap(true, true, false, false);
        assert_eq!(auth_status(&keys, "terminus-2", "claude-opus-5").unwrap().label, "API key");
        assert_eq!(auth_status(&keys, "terminus-2", "gpt-5").unwrap().label, "API key");
        let none = snap(false, false, false, false);
        let st = auth_status(&none, "claude-code", "claude-opus-5").unwrap();
        assert!(!st.ok && st.label.contains("claude setup-token"));
        // Local and unknown models don't get key checks.
        assert!(auth_status(&none, "terminus-2", "ollama/qwen3:4b").unwrap().ok);
        assert!(auth_status(&none, "terminus-2", "mystery-model").is_none());
    }

    #[test]
    fn launch_env_sets_subscription_vars() {
        let both = snap(false, false, true, true);
        assert_eq!(
            launch_env(&both, "codex"),
            vec![("CODEX_FORCE_AUTH_JSON".to_string(), "1".to_string())]
        );
        assert_eq!(
            launch_env(&both, "claude-code"),
            vec![("CLAUDE_FORCE_OAUTH".to_string(), "1".to_string())]
        );
        assert!(launch_env(&both, "terminus-2").is_empty());
        // An explicit ANTHROPIC_API_KEY wins over oauth for claude-code…
        assert!(launch_env(&snap(true, false, true, false), "claude-code").is_empty());
        // …but codex prefers the subscription even when a key is set.
        assert_eq!(launch_env(&snap(false, true, false, true), "codex").len(), 1);
        assert!(launch_env(&snap(false, false, false, false), "codex").is_empty());
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;

    #[test]
    #[ignore = "needs a running ollama daemon on this machine"]
    fn live_ollama_models_lists_downloaded_models() {
        let models = ollama_models().expect("daemon should be reachable");
        assert!(models.iter().all(|m| m.name.starts_with("ollama/")));
        assert!(models.iter().all(|m| m.provider == "Ollama"));
    }

    #[test]
    #[ignore = "needs a cached dataset on this machine"]
    fn live_dataset_list_marks_what_is_downloaded() {
        let datasets = dataset_list(None);
        assert!(datasets.len() > 5, "got {} datasets", datasets.len());
        let tb = datasets
            .iter()
            .find(|d| d.name.contains("terminal-bench"))
            .expect("terminal-bench should be in the catalog");
        assert!(tb.is_ready(), "terminal-bench should be cached: {tb:?}");
        assert!(tb.cached.unwrap() > 50, "{tb:?}");
        // Cached under packages/terminal-bench, catalogued as
        // terminal-bench/terminal-bench-2-1 - it must not appear twice.
        let n_tb = datasets
            .iter()
            .filter(|d| d.name.contains("terminal-bench"))
            .count();
        assert_eq!(n_tb, 1, "terminal-bench listed twice");
        assert!(
            datasets.iter().any(|d| !d.is_ready()),
            "nothing is offered for download"
        );
    }

    #[test]
    #[ignore = "needs harbor + a cached dataset on this machine"]
    fn live_switching_dataset_scans_a_different_task_set() {
        let tb = scan_tasks("terminal-bench/terminal-bench-2-1");
        let hef = scan_tasks("humanevalfix");
        assert!(tb.len() > 50 && hef.len() > 100, "{} / {}", tb.len(), hef.len());
        assert!(hef.iter().all(|t| t.name.starts_with("python-")));
        assert!(!hef.first().unwrap().instruction.is_empty());
    }

    #[test]
    #[ignore = "needs harbor + a cached dataset on this machine"]
    fn live_harness_list_and_task_scan() {
        let harnesses = harness_list();
        assert!(harnesses.len() > 10, "got {} harnesses", harnesses.len());
        assert_eq!(harnesses[0].name, "terminus-2");
        assert!(harnesses.iter().any(|h| h.name == "oracle" && !h.uses_llm));

        let tasks = scan_tasks("terminal-bench/terminal-bench-2-1");
        assert!(tasks.len() > 50, "got {} tasks", tasks.len());
        assert!(tasks.first().unwrap().expert_min.is_some());
        assert!(!tasks.first().unwrap().instruction.is_empty());
        let ranks: Vec<u8> = tasks.iter().map(|t| difficulty_rank(&t.difficulty)).collect();
        assert!(ranks.windows(2).all(|w| w[0] <= w[1]), "not sorted by difficulty");
    }
}
