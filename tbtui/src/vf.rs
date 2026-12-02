
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum Generation {
    V1,
    Legacy,
}

#[derive(Debug, Clone)]
pub struct HubEnv {
    pub id: String,
    pub description: String,
    pub version: String,
    pub stars: u64,
    #[allow(dead_code)] // parsed for completeness; the hub row does not show it
    pub tags: Vec<String>,
    pub generation: Generation,
    pub pulled: bool,
    pub installed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct HubPage {
    pub total: usize,
    pub page: usize,
    #[allow(dead_code)] // parsed for completeness; paging uses `page` and `total`
    pub per_page: usize,
    pub environments: Vec<HubEnv>,
    pub cached_age_s: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AnatomyRow {
    pub kind: String,
    pub name: String,
    pub detail: String,
    pub file: String,
    pub line: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Anatomy {
    pub version: String,
    pub generation_v1: bool,
    pub verifiers_req: Option<String>,
    pub rows: Vec<AnatomyRow>,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct VfTask {
    pub idx: usize,
    pub key: String,
    pub summary: String,
    pub prompt: String,
    pub system_prompt: Option<String>,
    pub data_pretty: String,
}

#[derive(Debug, Clone, Default)]
pub struct VfTasks {
    pub tasks: Vec<VfTask>,
    pub truncated: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct HubQuery {
    pub search: String,
    pub v1_only: bool,
    pub sort: usize,
}

pub const SORTS: [&str; 4] = ["stars", "updated_at", "created_at", "name"];

/// Text with every control character but newline and tab removed, so hub,
/// environment and task text cannot drive the terminal.
pub fn clean(s: &str) -> String {
    s.chars().filter(|&c| !c.is_control() || c == '\n' || c == '\t').collect()
}

fn str_of(v: &Value, key: &str) -> String {
    clean(v.get(key).and_then(Value::as_str).unwrap_or(""))
}

fn opt_str(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(clean)
}

fn num_of(v: &Value, key: &str) -> usize {
    v.get(key).and_then(Value::as_u64).unwrap_or(0) as usize
}

fn str_list(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|s| s.as_str().map(clean)).collect())
        .unwrap_or_default()
}

fn parse_object(json: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    if v.is_object() {
        Ok(v)
    } else {
        Err("not a JSON object".to_string())
    }
}

pub fn parse_hub(json: &str) -> Result<HubPage, String> {
    let v = parse_object(json)?;
    let environments = v
        .get("environments")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|r| HubEnv {
                    id: str_of(r, "id"),
                    description: str_of(r, "description"),
                    version: str_of(r, "version"),
                    stars: r.get("stars").and_then(Value::as_u64).unwrap_or(0),
                    tags: str_list(r, "tags"),
                    generation: if r.get("generation").and_then(Value::as_str) == Some("v1") {
                        Generation::V1
                    } else {
                        Generation::Legacy
                    },
                    pulled: r.get("pulled").and_then(Value::as_bool).unwrap_or(false),
                    installed: r.get("installed").and_then(Value::as_bool).unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(HubPage {
        total: num_of(&v, "total"),
        page: num_of(&v, "page"),
        per_page: num_of(&v, "per_page"),
        environments,
        cached_age_s: v
            .get("cached_age_s")
            .and_then(Value::as_f64)
            .filter(|a| *a >= 0.0)
            .map(|a| a as u64),
        error: opt_str(&v, "error"),
    })
}

pub fn parse_anatomy(json: &str) -> Result<Anatomy, String> {
    let v = parse_object(json)?;
    let rows = v
        .get("rows")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|r| AnatomyRow {
                    kind: str_of(r, "kind"),
                    name: str_of(r, "name"),
                    detail: str_of(r, "detail"),
                    file: str_of(r, "file"),
                    line: num_of(r, "line"),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Anatomy {
        version: str_of(&v, "version"),
        generation_v1: v.get("generation").and_then(Value::as_str) == Some("v1"),
        verifiers_req: opt_str(&v, "verifiers_req"),
        rows,
        skipped: str_list(&v, "skipped"),
    })
}

pub fn parse_tasks(json: &str) -> Result<VfTasks, String> {
    let v = parse_object(json)?;
    let tasks = v
        .get("tasks")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|t| VfTask {
                    idx: num_of(t, "idx"),
                    key: str_of(t, "key"),
                    summary: str_of(t, "summary"),
                    prompt: str_of(t, "prompt"),
                    system_prompt: opt_str(t, "system_prompt"),
                    data_pretty: t
                        .get("data")
                        .and_then(|d| serde_json::to_string_pretty(d).ok())
                        .map(|d| clean(&d))
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(VfTasks {
        tasks,
        truncated: v.get("truncated").and_then(Value::as_bool).unwrap_or(false),
        error: opt_str(&v, "error"),
    })
}

pub fn vf_argv(tbrun_py: &Path, args: &[&str]) -> Vec<String> {
    let mut argv = vec![
        "python3".to_string(),
        tbrun_py.display().to_string(),
        "vf".to_string(),
    ];
    argv.extend(args.iter().map(|a| a.to_string()));
    argv
}

pub fn hub_args(q: &HubQuery, page: usize) -> Vec<String> {
    let sort = SORTS.get(q.sort).copied().unwrap_or(SORTS[0]);
    let mut args: Vec<String> = ["hub", "--json", "--sort", sort, "--page"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    args.push(page.to_string());
    if !q.search.is_empty() {
        args.push("--search".to_string());
        args.push(q.search.clone());
    }
    if q.v1_only {
        args.push("--tag".to_string());
        args.push("v1".to_string());
    }
    args
}

pub fn anatomy_args(id: &str) -> Vec<String> {
    vec!["anatomy".to_string(), id.to_string(), "--json".to_string()]
}

pub fn tasks_args(id: &str, consent: bool) -> Vec<String> {
    let mut args = vec!["tasks".to_string(), id.to_string(), "--json".to_string()];
    if consent {
        args.push("-y".to_string());
    }
    args
}

/// Runs `python3 tbrun.py vf <args>`; returns stdout, or the first stderr
/// line when nothing came out on stdout.
fn run_vf(tbrun_py: &Path, args: &[String]) -> Result<String, String> {
    let argv = vf_argv(tbrun_py, &args.iter().map(String::as_str).collect::<Vec<_>>());
    let out = Command::new(&argv[0])
        .args(&argv[1..])
        .output()
        .map_err(|e| format!("could not run python3: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let line = stderr
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with("$ "))
            .unwrap_or("no output from tbrun vf");
        return Err(clean(line));
    }
    Ok(stdout)
}

pub fn fetch_hub(tbrun_py: &Path, q: &HubQuery, page: usize) -> HubPage {
    match run_vf(tbrun_py, &hub_args(q, page)).and_then(|s| parse_hub(&s)) {
        Ok(p) => p,
        Err(e) => HubPage { error: Some(e), ..HubPage::default() },
    }
}

pub fn pull_and_anatomy(tbrun_py: &Path, id: &str) -> Result<(PathBuf, Anatomy), String> {
    let anatomy = parse_anatomy(&run_vf(tbrun_py, &anatomy_args(id))?)?;
    let base = id.split('@').next().unwrap_or(id);
    let dir = src_dir(base, &anatomy.version)
        .ok_or_else(|| format!("{id}: not a valid environment id or version"))?;
    Ok((dir, anatomy))
}

pub fn fetch_tasks(tbrun_py: &Path, id: &str, consent: bool) -> VfTasks {
    match run_vf(tbrun_py, &tasks_args(id, consent)).and_then(|s| parse_tasks(&s)) {
        Ok(t) => t,
        Err(e) => VfTasks { error: Some(e), ..VfTasks::default() },
    }
}

fn cache_root_from(env: Option<String>) -> PathBuf {
    match env {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => dirs::home_dir()
            .unwrap_or_default()
            .join(".cache")
            .join("benchtop")
            .join("vf"),
    }
}

fn cache_root() -> PathBuf {
    cache_root_from(std::env::var("BENCHTOP_VF_CACHE").ok())
}

fn valid_part(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn env_dir_in(root: &Path, id: &str, version: &str) -> Option<PathBuf> {
    let base = id.split('@').next().unwrap_or(id);
    let (owner, name) = base.split_once('/')?;
    if !(valid_part(owner) && valid_part(name) && valid_part(version)) {
        return None;
    }
    Some(root.join("envs").join(format!("{owner}__{name}@{version}")))
}

pub fn src_dir(id: &str, version: &str) -> Option<PathBuf> {
    env_dir_in(&cache_root(), id, version).map(|d| d.join("src"))
}

fn is_installed_in(root: &Path, id: &str, version: &str) -> bool {
    env_dir_in(root, id, version)
        .is_some_and(|d| d.join("venv").join(".installed").exists())
}

pub fn is_installed(id: &str, version: &str) -> bool {
    is_installed_in(&cache_root(), id, version)
}

/// How a `tbrun vf` call is shown on the command tab: the same args it ran
/// with, as a person would type them.
pub fn shown(args: &[String]) -> String {
    let words: Vec<String> = args.iter().map(|a| shell_word(a)).collect();
    format!("tbrun vf {}", words.join(" "))
}

fn shell_word(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '@' | ':' | '=' | '-'));
    if plain {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

pub fn commands_for(
    id: &str,
    _version: &str,
    generation_v1: bool,
    task_key: Option<&str>,
    ran: &[String],
) -> Vec<(String, String)> {
    let name = shell_word(id.split_once('/').map_or(id, |(_, n)| n));
    let id = shell_word(id);
    let mut out = vec![
        ("details and install commands".to_string(), format!("prime env info {id}")),
        ("download the source".to_string(), format!("prime env pull {id}")),
    ];
    out.extend(ran.iter().map(|c| ("what benchtop ran".to_string(), c.clone())));
    if generation_v1 {
        out.push((
            "check the config without running".to_string(),
            format!("vf-run {name} --dry-run"),
        ));
        if let Some(key) = task_key {
            out.push((
                "run just this task (needs a model endpoint)".to_string(),
                format!("vf-run {name} --select.keys {} -m MODEL", shell_word(key)),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HUB: &str = include_str!("../../testdata/vf/hub.json");
    const ANATOMY: &str = include_str!("../../testdata/vf/anatomy.json");
    const TASKS: &str = include_str!("../../testdata/vf/tasks.json");

    #[test]
    fn hub_has_both_generations_and_ids() {
        let page = parse_hub(HUB).unwrap();
        assert!(!page.environments.is_empty());
        assert!(page.environments.iter().all(|e| !e.id.is_empty()));
        assert!(page.environments.iter().any(|e| e.generation == Generation::V1));
        assert!(page.environments.iter().any(|e| e.generation == Generation::Legacy));
        assert_eq!(page.error, None);
    }

    #[test]
    fn hub_rejects_html() {
        assert!(parse_hub("<html>").is_err());
    }

    #[test]
    fn hub_row_missing_fields_defaults() {
        let page = parse_hub(r#"{"environments":[{"id":"a/b"}]}"#).unwrap();
        let e = &page.environments[0];
        assert_eq!(e.stars, 0);
        assert!(e.tags.is_empty());
        assert_eq!(e.generation, Generation::Legacy);
    }

    #[test]
    fn anatomy_has_nine_rows_with_lines() {
        let a = parse_anatomy(ANATOMY).unwrap();
        assert_eq!(a.rows.len(), 9);
        assert!(a.rows.iter().all(|r| r.line > 0));
        assert!(a.generation_v1);
        assert_eq!(a.version, "0.2.0");
        assert_eq!(a.verifiers_req.as_deref(), Some("verifiers>=0.3.1"));
    }

    #[test]
    fn tasks_parse_fixture() {
        let t = parse_tasks(TASKS).unwrap();
        assert_eq!(t.tasks.len(), 3);
        assert_eq!(t.tasks[1].prompt, "What is 1+1?");
        assert_eq!(t.tasks[1].key, "k1");
        assert_eq!(t.tasks[2].data_pretty, "{\n  \"answer\": \"4\"\n}");
        assert!(!t.truncated);
    }

    #[test]
    fn tasks_null_prompt_and_key_become_empty() {
        let t = parse_tasks(
            r#"{"tasks":[{"idx":0,"key":null,"prompt":null,"system_prompt":null,"data":{}}]}"#,
        )
        .unwrap();
        assert_eq!(t.tasks[0].key, "");
        assert_eq!(t.tasks[0].prompt, "");
        assert_eq!(t.tasks[0].system_prompt, None);
    }

    #[test]
    fn tasks_error_is_kept() {
        let t = parse_tasks(r#"{"tasks":[],"error":"x"}"#).unwrap();
        assert_eq!(t.error.as_deref(), Some("x"));
        assert!(t.tasks.is_empty());
    }

    #[test]
    fn hub_args_full_and_minimal() {
        let q = HubQuery { search: "math".into(), v1_only: true, sort: 3 };
        assert_eq!(
            hub_args(&q, 2),
            ["hub", "--json", "--sort", "name", "--page", "2", "--search", "math", "--tag", "v1"]
        );
        assert_eq!(
            hub_args(&HubQuery::default(), 1),
            ["hub", "--json", "--sort", "stars", "--page", "1"]
        );
    }

    #[test]
    fn vf_argv_and_tasks_args() {
        assert_eq!(
            vf_argv(Path::new("/x/tbrun.py"), &["hub", "--json"]),
            ["python3", "/x/tbrun.py", "vf", "hub", "--json"]
        );
        assert_eq!(tasks_args("a/b", false), ["tasks", "a/b", "--json"]);
        assert_eq!(tasks_args("a/b", true), ["tasks", "a/b", "--json", "-y"]);
    }

    #[test]
    fn commands_for_legacy_and_v1() {
        let ran = [shown(&anatomy_args("a/b@1.0"))];
        let legacy = commands_for("a/b", "1.0", false, None, &ran);
        assert_eq!(legacy.len(), 3);
        assert_eq!(legacy[2].1, "tbrun vf anatomy a/b@1.0 --json");
        assert!(legacy.iter().all(|(_, c)| !c.contains("vf-run")));
        let v1 = commands_for("a/b", "1.0", true, Some("k1"), &ran);
        assert_eq!(v1.len(), 5);
        assert_eq!(v1[3].1, "vf-run b --dry-run");
        assert_eq!(v1[4].1, "vf-run b --select.keys k1 -m MODEL");
        assert_eq!(commands_for("a/b", "1.0", true, None, &ran).len(), 4);
    }

    #[test]
    fn every_command_the_ui_ran_is_listed_from_its_argv() {
        let ran = [
            shown(&anatomy_args("a/b@1.0")),
            shown(&tasks_args("a/b@1.0", true)),
        ];
        assert_eq!(ran[1], "tbrun vf tasks a/b@1.0 --json -y");
        let cmds = commands_for("a/b", "1.0", true, None, &ran);
        let listed: Vec<&str> = cmds
            .iter()
            .filter(|(what, _)| what == "what benchtop ran")
            .map(|(_, c)| c.as_str())
            .collect();
        assert_eq!(listed, ["tbrun vf anatomy a/b@1.0 --json", "tbrun vf tasks a/b@1.0 --json -y"]);
    }

    #[test]
    fn clean_drops_escape_and_control_characters_but_keeps_newlines_and_tabs() {
        assert_eq!(clean("a\u{1b}]0;x\u{7}b\u{9b}2J\tc\nd\re\u{7f}"), "a]0;xb2J\tc\nde");
        let hub = parse_hub(
            r#"{"environments":[{"id":"a/b\u001b[2J","description":"x\u001b]52;c;Zm9v\u0007y",
                "version":"1\u009b","tags":["t\u001b"]}],"error":"e\u001b[31m"}"#,
        )
        .unwrap();
        let e = &hub.environments[0];
        for s in [&e.id, &e.description, &e.version, &e.tags[0], hub.error.as_ref().unwrap()] {
            assert!(!s.chars().any(char::is_control), "{s:?}");
        }
        let t = parse_tasks(
            r#"{"tasks":[{"idx":0,"key":"k","summary":"s\u001b]0;t\u0007","prompt":"p\u001b[2J\n\tq",
                "system_prompt":"\u009b","data":{"\u009bk":"\u009bv"}}]}"#,
        )
        .unwrap();
        let task = &t.tasks[0];
        assert_eq!(task.prompt, "p[2J\n\tq");
        assert_eq!(task.summary, "s]0;t");
        assert_eq!(task.system_prompt.as_deref(), Some(""));
        assert!(!task.data_pretty.contains('\u{9b}'), "{:?}", task.data_pretty);
        let a = parse_anatomy(
            r#"{"version":"1","rows":[{"kind":"reward","name":"r\u001b]8;;x\u001b\\","file":"f.py","line":1}]}"#,
        )
        .unwrap();
        assert_eq!(a.rows[0].name, "r]8;;x\\");
    }

    #[test]
    fn cache_root_honours_override() {
        assert_eq!(cache_root_from(Some("/tmp/c".into())), PathBuf::from("/tmp/c"));
        assert!(cache_root_from(Some(String::new())).ends_with(".cache/benchtop/vf"));
        assert!(cache_root_from(None).ends_with(".cache/benchtop/vf"));
    }

    #[test]
    fn env_dir_layout_and_refusals() {
        let root = Path::new("/r");
        assert_eq!(
            env_dir_in(root, "owner/name", "0.2.0"),
            Some(PathBuf::from("/r/envs/owner__name@0.2.0"))
        );
        assert_eq!(
            env_dir_in(root, "owner/name@9", "0.2.0"),
            Some(PathBuf::from("/r/envs/owner__name@0.2.0"))
        );
        for id in ["a/../../x", "a/b/c", "../x/y", "a/..", "", "a", "a/b c"] {
            assert_eq!(env_dir_in(root, id, "1"), None, "{id}");
        }
        for v in ["../z", "1/2", "", ".."] {
            assert_eq!(env_dir_in(root, "a/b", v), None, "{v}");
        }
    }

    #[test]
    fn installed_marker() {
        let root = std::env::temp_dir().join(format!("vf-test-{}", std::process::id()));
        let dir = env_dir_in(&root, "owner/name", "0.2.0").unwrap();
        assert!(!is_installed_in(&root, "owner/name", "0.2.0"));
        std::fs::create_dir_all(dir.join("venv")).unwrap();
        std::fs::write(dir.join("venv").join(".installed"), "").unwrap();
        assert!(is_installed_in(&root, "owner/name", "0.2.0"));
        assert!(!is_installed_in(&root, "a/../../x", "0.2.0"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cached_age_accepts_float_and_drops_negative() {
        assert_eq!(parse_hub(r#"{"cached_age_s":12.7}"#).unwrap().cached_age_s, Some(12));
        assert_eq!(parse_hub(r#"{"cached_age_s":5}"#).unwrap().cached_age_s, Some(5));
        assert_eq!(parse_hub(r#"{"cached_age_s":-3}"#).unwrap().cached_age_s, None);
    }

    #[test]
    fn commands_quote_unsafe_values() {
        let v1 = commands_for("a/b", "1", true, Some("my key"), &["ran".to_string()]);
        assert_eq!(v1[4].1, "vf-run b --select.keys 'my key' -m MODEL");
        let q = commands_for("a/b", "1", true, Some("it's"), &["ran".to_string()]);
        assert!(q[4].1.contains("'it'\\''s'"));
    }

    #[test]
    fn failure_before_json_reports_stderr_line() {
        let err = run_vf(Path::new("/nonexistent/tbrun.py"), &["hub".to_string()]).unwrap_err();
        assert!(!err.is_empty());
        let page = fetch_hub(Path::new("/nonexistent/tbrun.py"), &HubQuery::default(), 1);
        assert!(page.error.is_some());
    }
}
