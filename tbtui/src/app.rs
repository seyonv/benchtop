//! App state and key handling. Rendering lives in ui.rs, IO in data.rs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::data::{
    self, AuthSnapshot, Check, DatasetInfo, HarnessInfo, JobRow, ModelChoice, RunSpec,
    RunningJob, TaskFiles, TaskMeta,
};
use crate::vf;

/// Which world the UI is browsing: Harbor benchmarks or verifiers environments.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Source {
    Harbor,
    Verifiers,
}

/// The verifiers environment chosen from the hub: its anatomy and source
/// once pulled, its tasks once listed.
pub struct VfEnv {
    pub id: String,
    pub anatomy: vf::Anatomy,
    pub src: PathBuf,
    /// `src/README.md`, read once when the environment arrives.
    pub readme: String,
    pub tasks: vf::VfTasks,
    /// What a background thread is doing for it, if anything.
    pub loading: Option<&'static str>,
    /// Every `tbrun vf` command run for it, as shown on the command tab.
    pub ran: Vec<String>,
}

/// A row of the verifiers left list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VfRow {
    /// The environment itself, always row 0.
    Env,
    /// Why there are no tasks, and how to get them.
    Hint,
    /// An index into `VfEnv.tasks.tasks`.
    Task(usize),
    /// More tasks exist than were listed.
    Truncated,
}

/// A pulled environment: its source dir and anatomy, or why not.
type Pulled = Result<(PathBuf, vf::Anatomy), String>;

/// What an environment thread sends back.
pub enum VfLoad {
    Opened(Pulled),
    Tasks(vf::VfTasks),
}

/// What a hub load thread sends back: the query generation it was started
/// under, the page number, and the page.
type HubResult = (u64, usize, vf::HubPage);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DetailTab {
    Describe,
    Files,
    Anatomy,
    Task,
    Command,
}

const HARBOR_TABS: [DetailTab; 2] = [DetailTab::Describe, DetailTab::Files];
const VF_TABS: [DetailTab; 4] =
    [DetailTab::Anatomy, DetailTab::Task, DetailTab::Files, DetailTab::Command];

impl DetailTab {
    pub fn title(self) -> &'static str {
        match self {
            DetailTab::Describe => "describe",
            DetailTab::Files => "files",
            DetailTab::Anatomy => "anatomy",
            DetailTab::Task => "task",
            DetailTab::Command => "command",
        }
    }
}

/// Where you are in the task view. Each source keeps its own, swapped on `s`,
/// so Harbor comes back exactly as it was left.
#[derive(Default)]
struct ViewState {
    task_sel: usize,
    filter: String,
    filter_mode: bool,
    detail_tab: Option<DetailTab>,
    detail_scroll: u16,
    focus: Option<Focus>,
    file_sel: usize,
    file_scroll: u16,
}

/// Which pane the arrow keys drive. The task list owns them until `f` hands
/// them to the detail pane, which is what makes reading a task's files a
/// matter of ↑↓ rather than ^d.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Focus {
    List,
    Detail,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum View {
    Tasks,
    Jobs,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Overlay {
    None,
    Dataset,
    DatasetCustom,
    Harness,
    HarnessCustom,
    Model,
    ModelCustom,
    Confirm,
    Log,
    Files,
    Help,
    Hub,
    HubSearch,
    Consent,
}

pub struct Pending {
    pub task: Option<String>, // None = whole dataset
    pub harness: Option<HarnessInfo>,
    pub model: Option<String>,
    pub n_concurrent: u32,
}

pub const CONCURRENCY_STEPS: [u32; 4] = [1, 2, 4, 8];

/// What the download thread sends back: the dataset it fetched, plus
/// whatever `tbrun native` said about the images it retargeted.
type DownloadResult = Result<(String, Option<String>), String>;

pub struct App {
    pub dataset: String,
    /// Rows for the benchmark picker; rebuilt whenever it opens.
    pub datasets: Vec<DatasetInfo>,
    /// Name of the dataset currently being fetched, if any.
    pub downloading: Option<String>,
    download_rx: Option<mpsc::Receiver<DownloadResult>>,
    pub jobs_dir: PathBuf,
    pub tbrun_py: Option<PathBuf>,

    pub tasks: Vec<TaskMeta>,
    pub harnesses: Vec<HarnessInfo>,
    pub models: Vec<ModelChoice>,
    /// Local Ollama models: None = daemon not detected, Some([]) = none pulled.
    pub ollama: Option<Vec<ModelChoice>>,
    ollama_rx: Option<mpsc::Receiver<Option<Vec<ModelChoice>>>>,
    /// Credentials snapshot; refreshed when the model picker or confirm opens.
    pub auth: AuthSnapshot,

    pub view: View,
    pub overlay: Overlay,
    pub should_quit: bool,

    // tasks view
    pub task_sel: usize, // index into visible_tasks() rows (0 = ALL TASKS)
    pub filter: String,
    pub filter_mode: bool,
    pub detail_tab: DetailTab,
    pub detail_scroll: u16,
    pub focus: Focus,
    files_cache: HashMap<String, TaskFiles>,

    // files tab, shared with the fullscreen browser overlay
    pub file_sel: usize,
    pub file_scroll: u16,
    file_content_cache: HashMap<String, String>,

    // jobs view
    pub jobs: Vec<JobRow>,
    pub job_sel: usize,
    pub report_cache: HashMap<String, (SystemTime, String)>,

    // wizard
    pub pending: Pending,
    pub picker_sel: usize,
    pub input: String,
    pub checks: Option<Vec<Check>>,
    pub checks_rx: Option<mpsc::Receiver<Vec<Check>>>,

    // running processes
    pub running: Vec<RunningJob>,
    pub view_proc: Option<Child>,
    pub view_log: Option<PathBuf>,
    pub view_url: Option<String>,
    pub view_open_pending: bool,

    // log overlay
    pub log_target: Option<PathBuf>,
    pub log_scroll: usize,
    pub log_follow: bool,

    pub status: String,
    pub status_at: Instant,
    last_jobs_refresh: Instant,

    // verifiers
    pub source: Source,
    /// Rows accumulated across every page loaded for the current query.
    pub hub: vf::HubPage,
    pub hub_query: vf::HubQuery,
    pub hub_sel: usize,
    pub hub_loading: bool,
    hub_rx: Option<mpsc::Receiver<HubResult>>,
    /// Bumped by every reload; a result started under an older one is dropped.
    hub_gen: u64,
    /// The hub loader, swappable so tests run without a subprocess.
    hub_fetch: fn(&Path, &vf::HubQuery, usize) -> vf::HubPage,
    pub vf_env: Option<VfEnv>,
    /// The anatomy row under the cursor while the anatomy tab has focus.
    pub anatomy_sel: usize,
    vf_rx: Option<mpsc::Receiver<(u64, VfLoad)>>,
    /// Bumped by every environment opened; older results are dropped.
    vf_gen: u64,
    /// Pull and task loaders, swappable so tests run without a subprocess.
    vf_pull: fn(&Path, &str) -> Pulled,
    vf_tasks_fetch: fn(&Path, &str, bool) -> vf::VfTasks,
    /// Whether an exact `id`, `version` is installed; swappable for tests.
    vf_installed: fn(&str, &str) -> bool,
    /// The task-view state of whichever source is not showing.
    other_view: ViewState,
}

impl App {
    pub fn new(dataset: String, jobs_dir: PathBuf, tbrun_py: Option<PathBuf>) -> Self {
        let tasks = data::scan_tasks(&dataset);
        let harnesses = data::harness_list();
        let models = data::model_list();
        let mut app = App {
            dataset,
            datasets: Vec::new(),
            downloading: None,
            download_rx: None,
            jobs_dir,
            tbrun_py,
            tasks,
            harnesses,
            models,
            ollama: None,
            ollama_rx: None,
            auth: AuthSnapshot::default(),
            view: View::Tasks,
            overlay: Overlay::None,
            should_quit: false,
            task_sel: 1, // start on the first real task, not ALL TASKS
            filter: String::new(),
            filter_mode: false,
            detail_tab: DetailTab::Describe,
            detail_scroll: 0,
            focus: Focus::List,
            files_cache: HashMap::new(),
            file_sel: 0,
            file_scroll: 0,
            file_content_cache: HashMap::new(),
            jobs: Vec::new(),
            job_sel: 0,
            report_cache: HashMap::new(),
            pending: Pending {
                task: None,
                harness: None,
                model: None,
                n_concurrent: 1,
            },
            picker_sel: 0,
            input: String::new(),
            checks: None,
            checks_rx: None,
            running: Vec::new(),
            view_proc: None,
            view_log: None,
            view_url: None,
            view_open_pending: false,
            log_target: None,
            log_scroll: 0,
            log_follow: true,
            status: String::new(),
            status_at: Instant::now(),
            last_jobs_refresh: Instant::now() - Duration::from_secs(60),
            source: Source::Harbor,
            hub: vf::HubPage::default(),
            hub_query: vf::HubQuery::default(),
            hub_sel: 0,
            hub_loading: false,
            hub_rx: None,
            hub_gen: 0,
            hub_fetch: vf::fetch_hub,
            vf_env: None,
            anatomy_sel: 0,
            vf_rx: None,
            vf_gen: 0,
            vf_pull: vf::pull_and_anatomy,
            vf_tasks_fetch: vf::fetch_tasks,
            vf_installed: vf::is_installed,
            other_view: ViewState {
                detail_tab: Some(DetailTab::Anatomy),
                ..ViewState::default()
            },
        };
        if app.tasks.is_empty() {
            app.task_sel = 0;
        }
        app.refresh_jobs();
        app.probe_ollama();
        app
    }

    /// Ask the local Ollama daemon what models it has, off the UI thread.
    /// Re-fired on every model-picker open so a fresh `ollama pull` shows up.
    fn probe_ollama(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.ollama_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(data::ollama_models());
        });
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status = msg.into();
        self.status_at = Instant::now();
    }

    // ------------------------------------------------------------- task list

    /// Indices into self.tasks that pass the filter. Row 0 of the visible
    /// list is the synthetic ALL TASKS entry; rows 1.. map to these.
    pub fn filtered_tasks(&self) -> Vec<usize> {
        let needle = self.filter.to_lowercase();
        self.tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                needle.is_empty()
                    || t.name.to_lowercase().contains(&needle)
                    || t.category.to_lowercase().contains(&needle)
                    || t.difficulty.to_lowercase().contains(&needle)
                    || t.tags.iter().any(|tag| tag.to_lowercase().contains(&needle))
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn visible_rows(&self) -> usize {
        if self.source == Source::Verifiers {
            return self.vf_rows().len();
        }
        self.filtered_tasks().len() + 1 // + ALL TASKS
    }

    pub fn selected_task(&self) -> Option<&TaskMeta> {
        if self.task_sel == 0 {
            return None; // ALL TASKS
        }
        let filtered = self.filtered_tasks();
        filtered.get(self.task_sel - 1).map(|&i| &self.tasks[i])
    }

    // ------------------------------------------------------------------ jobs

    pub fn refresh_jobs(&mut self) {
        let running_names: Vec<String> =
            self.running.iter().map(|r| r.job_name.clone()).collect();
        self.jobs = data::scan_jobs(&self.jobs_dir, &running_names);
        if self.job_sel >= self.jobs.len() {
            self.job_sel = self.jobs.len().saturating_sub(1);
        }
        self.last_jobs_refresh = Instant::now();
    }

    /// Decoded report for the selected job, via `tbrun report` so the scoring
    /// explanation stays in one place. Cached on result.json mtime.
    pub fn report_for(&mut self, idx: usize) -> String {
        let Some(job) = self.jobs.get(idx) else {
            return String::new();
        };
        let result = job.dir.join("result.json");
        let Ok(meta) = std::fs::metadata(&result) else {
            return "  no result.json yet - harbor is still setting up.\n\
                    \n  press l to tail the live log."
                .into();
        };
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if let Some((t, text)) = self.report_cache.get(&job.name) {
            if *t == mtime {
                return text.clone();
            }
        }
        let text = match &self.tbrun_py {
            Some(py) => std::process::Command::new("python3")
                .arg(py)
                .arg("report")
                .arg(&job.dir)
                .output()
                .map(|o| {
                    let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
                    if s.trim().is_empty() {
                        s = String::from_utf8_lossy(&o.stderr).into_owned();
                    }
                    s
                })
                .unwrap_or_else(|e| format!("could not run tbrun report: {e}")),
            None => "tbrun.py not found - raw result.json exists but the \
                     decoder is unavailable"
                .into(),
        };
        let name = job.name.clone();
        self.report_cache.insert(name, (mtime, text.clone()));
        text
    }

    pub fn log_path_for_selected_job(&self) -> Option<PathBuf> {
        let job = self.jobs.get(self.job_sel)?;
        let p = self.jobs_dir.join(".logs").join(format!("{}.log", job.name));
        p.exists().then_some(p)
    }

    // ------------------------------------------------------------------ tick

    pub fn on_tick(&mut self) {
        // Reap finished harbor runs.
        let mut finished: Vec<String> = Vec::new();
        self.running.retain_mut(|r| match r.child.try_wait() {
            Ok(Some(_)) => {
                finished.push(r.job_name.clone());
                false
            }
            _ => true,
        });
        for name in finished {
            self.set_status(format!("job {name} finished"));
            self.refresh_jobs();
        }
        if self.last_jobs_refresh.elapsed() > Duration::from_secs(2)
            && (self.view == View::Jobs || !self.running.is_empty())
        {
            self.refresh_jobs();
        }
        // A dataset download finishing in the background.
        if let Some(rx) = &self.download_rx {
            if let Ok(result) = rx.try_recv() {
                self.download_rx = None;
                self.downloading = None;
                match result {
                    Ok((name, note)) => {
                        self.datasets = data::dataset_list(self.tbrun_py.as_deref());
                        self.switch_dataset(&name);
                        if let Some(note) = note {
                            self.set_status(note);
                        }
                    }
                    Err(msg) => self.set_status(msg),
                }
            }
        }
        // Ollama probe results arriving from the background thread.
        if let Some(rx) = &self.ollama_rx {
            if let Ok(found) = rx.try_recv() {
                self.ollama = found;
                self.ollama_rx = None;
                // The row count may have changed under an open picker.
                if self.overlay == Overlay::Model {
                    self.picker_sel = self.picker_sel.min(self.visible_models().len());
                }
            }
        }
        // A page of the verifiers hub arriving from the background thread.
        if let Some(rx) = &self.hub_rx {
            if let Ok((gen, page, result)) = rx.try_recv() {
                self.hub_rx = None;
                self.receive_hub(gen, page, result);
            }
        }
        // An environment pull or task listing arriving from its thread.
        if let Some(rx) = &self.vf_rx {
            if let Ok((gen, load)) = rx.try_recv() {
                self.vf_rx = None;
                self.receive_vf(gen, load);
            }
        }
        // Preflight results arriving from the background thread.
        if let Some(rx) = &self.checks_rx {
            if let Ok(checks) = rx.try_recv() {
                self.checks = Some(checks);
                self.checks_rx = None;
            }
        }
        // harbor view URL discovery -> open browser once.
        if self.view_open_pending {
            if let Some(log) = &self.view_log {
                if let Some(url) = data::find_view_url(log) {
                    data::open_in_browser(&url);
                    self.set_status(format!("harbor view: {url}"));
                    self.view_url = Some(url);
                    self.view_open_pending = false;
                }
            }
        }
    }

    // ------------------------------------------------------------------ keys

    pub fn on_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.should_quit = true;
            return;
        }
        match self.overlay {
            Overlay::None => self.on_key_main(key),
            Overlay::Dataset => self.on_key_dataset(key),
            Overlay::DatasetCustom => self.on_key_dataset_custom(key),
            Overlay::Harness => self.on_key_harness(key),
            Overlay::HarnessCustom | Overlay::ModelCustom => self.on_key_text_input(key),
            Overlay::Model => self.on_key_model(key),
            Overlay::Confirm => self.on_key_confirm(key),
            Overlay::Log => self.on_key_log(key),
            Overlay::Files => self.on_key_files(key),
            Overlay::Hub => self.on_key_hub(key),
            Overlay::HubSearch => self.on_key_hub_search(key),
            Overlay::Consent => self.on_key_consent(key),
            Overlay::Help => match key.code {
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?') | KeyCode::Enter => {
                    self.overlay = Overlay::None
                }
                _ => {}
            },
        }
    }

    fn on_key_main(&mut self, key: KeyEvent) {
        if self.filter_mode {
            match key.code {
                KeyCode::Esc => {
                    self.filter.clear();
                    self.filter_mode = false;
                    self.clamp_task_sel();
                }
                KeyCode::Enter => self.filter_mode = false,
                KeyCode::Backspace => {
                    self.filter.pop();
                    self.clamp_task_sel();
                }
                KeyCode::Char(c) => {
                    self.filter.push(c);
                    self.clamp_task_sel();
                }
                _ => {}
            }
            return;
        }
        // esc means "back out of where I am" before it means "quit": with the
        // detail pane focused it hands the arrow keys back to the list.
        if key.code == KeyCode::Esc
            && (self.view == View::Tasks || self.source == Source::Verifiers)
            && self.focus == Focus::Detail
        {
            self.focus = Focus::List;
            return;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Char('?') => self.overlay = Overlay::Help,
            KeyCode::Char('s') => self.switch_source(match self.source {
                Source::Harbor => Source::Verifiers,
                Source::Verifiers => Source::Harbor,
            }),
            // Verifiers has one view, the environment; the jobs view and the
            // run wizard belong to Harbor.
            _ if self.source == Source::Verifiers => {
                let plain = !key.modifiers.contains(KeyModifiers::CONTROL);
                match key.code {
                    KeyCode::Char('d') if plain => self.open_hub(),
                    KeyCode::Char('i') if plain => self.list_vf_tasks(),
                    KeyCode::Tab | KeyCode::Char('v') => {}
                    _ => self.on_key_tasks(key),
                }
            }
            KeyCode::Tab => {
                self.view = match self.view {
                    View::Tasks => {
                        self.refresh_jobs();
                        View::Jobs
                    }
                    View::Jobs => View::Tasks,
                }
            }
            _ => match self.view {
                View::Tasks => self.on_key_tasks(key),
                View::Jobs => self.on_key_jobs(key),
            },
        }
    }

    /// Called after the filter changes: the row under the cursor is a
    /// different task now, so nothing about the old one survives.
    fn clamp_task_sel(&mut self) {
        let rows = self.visible_rows();
        if self.task_sel >= rows {
            self.task_sel = rows.saturating_sub(1);
        }
        self.detail_scroll = 0;
        self.file_sel = 0;
        self.file_scroll = 0;
    }

    fn on_key_tasks(&mut self, key: KeyEvent) {
        // ^d/^u keep scrolling the detail pane from either side, as an alias
        // for the ↑↓ that focusing the pane now gives you.
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('d') => self.scroll_detail(10),
                KeyCode::Char('u') => self.scroll_detail(-10),
                _ => {}
            }
            return;
        }
        // Keys that mean the same thing whichever pane has focus.
        match key.code {
            KeyCode::Right | KeyCode::Char(']') => return self.step_detail_tab(1),
            KeyCode::Left | KeyCode::Char('[') => return self.step_detail_tab(-1),
            KeyCode::Char(c @ '1'..='9') => {
                let i = c as usize - '1' as usize;
                if let Some(&tab) = self.detail_tabs().get(i) {
                    self.detail_tab = tab;
                    self.detail_scroll = 0;
                }
                return;
            }
            KeyCode::Char('f') => {
                self.focus = match self.focus {
                    Focus::List => Focus::Detail,
                    Focus::Detail => Focus::List,
                };
                return;
            }
            KeyCode::Char('F') => {
                if self.files_owner().is_some() {
                    self.file_scroll = 0;
                    self.overlay = Overlay::Files;
                }
                return;
            }
            KeyCode::Enter if self.source == Source::Verifiers => return self.vf_enter(),
            KeyCode::Char('r') if self.source == Source::Verifiers => return,
            KeyCode::Enter | KeyCode::Char('r') => return self.start_wizard(),
            KeyCode::Char('v') => return self.open_harbor_view(),
            _ => {}
        }
        match self.focus {
            Focus::List => self.on_key_task_list(key),
            Focus::Detail => self.on_key_task_detail(key),
        }
    }

    fn on_key_task_list(&mut self, key: KeyEvent) {
        let rows = self.visible_rows();
        let last = rows.saturating_sub(1);
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.select_task((self.task_sel + 1).min(last)),
            KeyCode::Up | KeyCode::Char('k') => {
                self.select_task(self.task_sel.saturating_sub(1))
            }
            KeyCode::PageDown => self.select_task((self.task_sel + 10).min(last)),
            KeyCode::PageUp => self.select_task(self.task_sel.saturating_sub(10)),
            KeyCode::Char('g') | KeyCode::Home => self.select_task(0),
            KeyCode::Char('G') | KeyCode::End => self.select_task(last),
            KeyCode::Char('/') => self.filter_mode = true,
            KeyCode::Char('d') => self.open_dataset_picker(),
            _ => {}
        }
    }

    fn on_key_task_detail(&mut self, key: KeyEvent) {
        let on_files = self.detail_tab == DetailTab::Files;
        if self.detail_tab == DetailTab::Anatomy {
            match key.code {
                KeyCode::Down | KeyCode::Char('j') => return self.step_anatomy(1),
                KeyCode::Up | KeyCode::Char('k') => return self.step_anatomy(-1),
                _ => {}
            }
        }
        match key.code {
            KeyCode::Esc => self.focus = Focus::List,
            KeyCode::Down | KeyCode::Char('j') => {
                if on_files {
                    self.step_file(1)
                } else {
                    self.scroll_detail(1)
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if on_files {
                    self.step_file(-1)
                } else {
                    self.scroll_detail(-1)
                }
            }
            KeyCode::PageDown => self.scroll_detail(15),
            KeyCode::PageUp => self.scroll_detail(-15),
            // u16::MAX is clamped down to the real end when the pane renders,
            // which is the only place the content height is known.
            KeyCode::Char('G') | KeyCode::End => self.set_detail_scroll(u16::MAX),
            KeyCode::Char('g') | KeyCode::Home => self.set_detail_scroll(0),
            _ => {}
        }
    }

    /// Move the task selection, resetting everything that was about the old task.
    fn select_task(&mut self, idx: usize) {
        if idx == self.task_sel {
            return;
        }
        self.task_sel = idx;
        self.detail_scroll = 0;
        self.file_sel = 0;
        self.file_scroll = 0;
    }

    fn step_file(&mut self, dir: i32) {
        let n = self.files_for_selected().map(|f| f.listing.len()).unwrap_or(0);
        if n == 0 {
            return;
        }
        let next = (self.file_sel as i32 + dir).clamp(0, n as i32 - 1) as usize;
        if next != self.file_sel {
            self.file_sel = next;
            self.file_scroll = 0;
        }
    }

    /// The scroll offset of whichever body the detail pane is showing.
    fn set_detail_scroll(&mut self, v: u16) {
        if self.detail_tab == DetailTab::Files {
            self.file_scroll = v;
        } else {
            self.detail_scroll = v;
        }
    }

    fn scroll_detail(&mut self, delta: i32) {
        let cur = if self.detail_tab == DetailTab::Files {
            self.file_scroll
        } else {
            self.detail_scroll
        };
        self.set_detail_scroll((cur as i32 + delta).max(0) as u16);
    }

    fn on_key_files(&mut self, key: KeyEvent) {
        let n_files = self
            .files_for_selected()
            .map(|f| f.listing.len())
            .unwrap_or(0);
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('d') => self.file_scroll = self.file_scroll.saturating_add(10),
                KeyCode::Char('u') => self.file_scroll = self.file_scroll.saturating_sub(10),
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('F') => {
                self.overlay = Overlay::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.file_sel = (self.file_sel + 1).min(n_files.saturating_sub(1));
                self.file_scroll = 0;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.file_sel = self.file_sel.saturating_sub(1);
                self.file_scroll = 0;
            }
            KeyCode::Char('g') | KeyCode::Home => {
                self.file_sel = 0;
                self.file_scroll = 0;
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.file_sel = n_files.saturating_sub(1);
                self.file_scroll = 0;
            }
            KeyCode::PageDown => self.file_scroll = self.file_scroll.saturating_add(20),
            KeyCode::PageUp => self.file_scroll = self.file_scroll.saturating_sub(20),
            _ => {}
        }
    }

    /// Whose files the files tab and the browser show, as a name and a
    /// directory (the caches are keyed by the directory): the selected Harbor
    /// task, or the open verifiers environment (the same listing whichever row
    /// is selected).
    pub fn files_owner(&self) -> Option<(String, PathBuf)> {
        if self.source == Source::Verifiers {
            let env = self.vf_env.as_ref().filter(|e| e.loading != Some("pulling"))?;
            return Some((env.id.clone(), env.src.clone()));
        }
        let t = self.selected_task()?;
        Some((t.name.clone(), t.dir.clone()))
    }

    /// Contents of the file selected in the browser, cached per task+file.
    pub fn browsed_file(&mut self) -> Option<(String, String)> {
        let (_, dir) = self.files_owner()?;
        let sel = self.file_sel;
        let rel = self.files_for_selected()?.listing.get(sel)?.0.clone();
        let key = format!("{}\u{0}{rel}", dir.display());
        let verifiers = self.source == Source::Verifiers;
        let content = self
            .file_content_cache
            .entry(key)
            .or_insert_with(|| {
                let text = data::read_task_file(&dir, &rel);
                if verifiers { vf::clean(&text) } else { text }
            })
            .clone();
        Some((rel, content))
    }

    /// The detail tabs of the current source, in the order 1-4 select them.
    pub fn detail_tabs(&self) -> &'static [DetailTab] {
        match self.source {
            Source::Harbor => &HARBOR_TABS,
            Source::Verifiers => &VF_TABS,
        }
    }

    fn step_detail_tab(&mut self, dir: i32) {
        let tabs = self.detail_tabs();
        let idx = tabs.iter().position(|&t| t == self.detail_tab).unwrap_or(0);
        let n = tabs.len() as i32;
        self.detail_tab = tabs[((idx as i32 + dir).rem_euclid(n)) as usize];
        self.detail_scroll = 0;
    }

    /// Files behind the tests/solution/env tabs, loaded once per task.
    pub fn files_for_selected(&mut self) -> Option<&TaskFiles> {
        let (_, dir) = self.files_owner()?;
        let verifiers = self.source == Source::Verifiers;
        Some(
            self.files_cache
                .entry(dir.display().to_string())
                .or_insert_with(|| data::load_task_files(&dir, verifiers)),
        )
    }

    fn on_key_jobs(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => {
                self.job_sel = (self.job_sel + 1).min(self.jobs.len().saturating_sub(1))
            }
            KeyCode::Up | KeyCode::Char('k') => self.job_sel = self.job_sel.saturating_sub(1),
            KeyCode::Char('g') | KeyCode::Home => self.job_sel = 0,
            KeyCode::Char('G') | KeyCode::End => {
                self.job_sel = self.jobs.len().saturating_sub(1)
            }
            KeyCode::Char('l') | KeyCode::Enter => {
                if let Some(p) = self.log_path_for_selected_job() {
                    self.log_target = Some(p);
                    self.log_scroll = 0;
                    self.log_follow = true;
                    self.overlay = Overlay::Log;
                } else {
                    self.set_status(
                        "no tbtui log for this job (it was started outside tbrun start)",
                    );
                }
            }
            KeyCode::Char('v') => self.open_harbor_view(),
            KeyCode::Char('R') => {
                self.refresh_jobs();
                self.set_status("jobs refreshed");
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------------- wizard

    fn start_wizard(&mut self) {
        self.pending = Pending {
            task: self.selected_task().map(|t| t.name.clone()),
            harness: None,
            model: None,
            n_concurrent: if self.task_sel == 0 { 4 } else { 1 },
        };
        self.picker_sel = 0;
        self.checks = None;
        self.overlay = Overlay::Harness;
    }

    // --------------------------------------------------------- benchmarks

    fn open_dataset_picker(&mut self) {
        self.datasets = data::dataset_list(self.tbrun_py.as_deref());
        self.picker_sel = self
            .datasets
            .iter()
            .position(|d| d.name == self.dataset)
            .unwrap_or(0);
        self.overlay = Overlay::Dataset;
    }

    fn on_key_dataset(&mut self, key: KeyEvent) {
        let rows = self.datasets.len() + 1; // + custom entry
        match key.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Down | KeyCode::Char('j') => {
                self.picker_sel = (self.picker_sel + 1).min(rows - 1)
            }
            KeyCode::Up | KeyCode::Char('k') => self.picker_sel = self.picker_sel.saturating_sub(1),
            KeyCode::Enter => {
                if self.picker_sel == self.datasets.len() {
                    self.input.clear();
                    self.overlay = Overlay::DatasetCustom;
                } else {
                    let d = self.datasets[self.picker_sel].clone();
                    self.choose_dataset(&d.name, d.is_ready());
                }
            }
            _ => {}
        }
    }

    fn on_key_dataset_custom(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.overlay = Overlay::Dataset,
            KeyCode::Backspace => {
                self.input.pop();
            }
            KeyCode::Char(c) => self.input.push(c),
            KeyCode::Enter => {
                let name = self.input.trim().to_string();
                if name.is_empty() {
                    return;
                }
                let ready = data::count_cached_tasks(&name).is_some();
                self.choose_dataset(&name, ready);
            }
            _ => {}
        }
    }

    /// Switch straight to a cached benchmark; fetch one that is not cached
    /// yet, because selecting a dataset with no tasks on disk would otherwise
    /// hand you an empty screen.
    fn choose_dataset(&mut self, name: &str, ready: bool) {
        if ready {
            self.switch_dataset(name);
        } else {
            self.start_download(name);
        }
    }

    fn switch_dataset(&mut self, name: &str) {
        self.dataset = name.to_string();
        self.tasks = data::scan_tasks(name);
        self.task_sel = if self.tasks.is_empty() { 0 } else { 1 };
        self.filter.clear();
        self.filter_mode = false;
        self.detail_scroll = 0;
        self.file_sel = 0;
        self.file_scroll = 0;
        self.focus = Focus::List;
        self.overlay = Overlay::None;
        self.set_status(format!("benchmark: {name} ({} tasks)", self.tasks.len()));
    }

    /// Runs on a background thread: `swebench-verified` is 500 tasks, and a
    /// frozen terminal for the length of that download is not acceptable.
    fn start_download(&mut self, name: &str) {
        if self.downloading.is_some() {
            self.set_status("a download is already running");
            return;
        }
        let name = name.to_string();
        let (tx, rx) = mpsc::channel();
        self.download_rx = Some(rx);
        self.downloading = Some(name.clone());
        self.set_status(format!("downloading {name}... (the UI stays live)"));
        // Retarget on this thread too: it talks to the registry, so it belongs
        // anywhere but the UI thread.
        let tbrun_py = self.tbrun_py.clone();
        std::thread::spawn(move || {
            let sent = data::download_dataset(&name).map(|_| {
                let note = data::retarget_native(tbrun_py.as_deref(), &name);
                (name, note)
            });
            let _ = tx.send(sent);
        });
    }

    fn on_key_harness(&mut self, key: KeyEvent) {
        let rows = self.harnesses.len() + 1; // + custom entry
        match key.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Down | KeyCode::Char('j') => {
                self.picker_sel = (self.picker_sel + 1).min(rows - 1)
            }
            KeyCode::Up | KeyCode::Char('k') => self.picker_sel = self.picker_sel.saturating_sub(1),
            KeyCode::Enter => {
                if self.picker_sel == self.harnesses.len() {
                    self.input.clear();
                    self.overlay = Overlay::HarnessCustom;
                } else {
                    let h = self.harnesses[self.picker_sel].clone();
                    let uses_llm = h.uses_llm;
                    self.pending.harness = Some(h);
                    if uses_llm {
                        self.open_model_picker();
                    } else {
                        self.pending.model = None;
                        self.enter_confirm();
                    }
                }
            }
            _ => {}
        }
    }

    /// Open the model picker: fresh credentials snapshot, fresh Ollama probe.
    fn open_model_picker(&mut self) {
        self.auth = AuthSnapshot::capture();
        self.probe_ollama();
        self.picker_sel = 0;
        self.overlay = Overlay::Model;
    }

    /// Static catalog plus local Ollama models, minus the ones the pending
    /// harness cannot call. The "custom…" row (index == len) is not included.
    pub fn visible_models(&self) -> Vec<&ModelChoice> {
        let harness = self.pending.harness.as_ref().map(|h| h.name.as_str()).unwrap_or("");
        self.models
            .iter()
            .chain(self.ollama.iter().flatten())
            .filter(|m| data::model_visible(harness, &m.name))
            .collect()
    }

    fn on_key_model(&mut self, key: KeyEvent) {
        let n_models = self.visible_models().len();
        let rows = n_models + 1; // + custom entry
        match key.code {
            KeyCode::Esc => {
                self.picker_sel = 0;
                self.overlay = Overlay::Harness;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.picker_sel = (self.picker_sel + 1).min(rows - 1)
            }
            KeyCode::Up | KeyCode::Char('k') => self.picker_sel = self.picker_sel.saturating_sub(1),
            KeyCode::Enter => {
                if self.picker_sel == n_models {
                    self.input.clear();
                    self.overlay = Overlay::ModelCustom;
                } else {
                    self.pending.model =
                        Some(self.visible_models()[self.picker_sel].name.clone());
                    self.enter_confirm();
                }
            }
            _ => {}
        }
    }

    fn on_key_text_input(&mut self, key: KeyEvent) {
        let is_harness = self.overlay == Overlay::HarnessCustom;
        match key.code {
            KeyCode::Esc => {
                self.overlay = if is_harness { Overlay::Harness } else { Overlay::Model }
            }
            KeyCode::Backspace => {
                self.input.pop();
            }
            KeyCode::Char(c) => self.input.push(c),
            KeyCode::Enter => {
                let value = self.input.trim().to_string();
                if value.is_empty() {
                    return;
                }
                if is_harness {
                    self.pending.harness = Some(HarnessInfo {
                        name: value,
                        summary: "your own harness (import path)".into(),
                        uses_llm: true,
                    });
                    self.open_model_picker();
                } else {
                    self.pending.model = Some(value);
                    self.enter_confirm();
                }
            }
            _ => {}
        }
    }

    fn enter_confirm(&mut self) {
        self.overlay = Overlay::Confirm;
        self.checks = None;
        self.auth = AuthSnapshot::capture();
        let harness = self.pending.harness.as_ref().map(|h| h.name.clone()).unwrap_or_default();
        let uses_llm = self.pending.harness.as_ref().map(|h| h.uses_llm).unwrap_or(true);
        let model = self.pending.model.clone();
        let (tx, rx) = mpsc::channel();
        self.checks_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(data::preflight(&harness, uses_llm, model.as_deref()));
        });
    }

    fn on_key_confirm(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                let uses_llm =
                    self.pending.harness.as_ref().map(|h| h.uses_llm).unwrap_or(true);
                if uses_llm {
                    self.open_model_picker();
                } else {
                    self.picker_sel = 0;
                    self.overlay = Overlay::Harness;
                }
            }
            KeyCode::Left | KeyCode::Char('h') => self.step_concurrency(-1),
            KeyCode::Right | KeyCode::Char('l') => self.step_concurrency(1),
            KeyCode::Enter => self.launch(),
            _ => {}
        }
    }

    fn step_concurrency(&mut self, dir: i32) {
        let idx = CONCURRENCY_STEPS
            .iter()
            .position(|&n| n == self.pending.n_concurrent)
            .unwrap_or(0) as i32;
        let idx = (idx + dir).clamp(0, CONCURRENCY_STEPS.len() as i32 - 1) as usize;
        self.pending.n_concurrent = CONCURRENCY_STEPS[idx];
    }

    pub fn run_spec(&self) -> Option<RunSpec> {
        let harness = self.pending.harness.as_ref()?;
        let task = self.pending.task.clone();
        Some(RunSpec {
            dataset: self.dataset.clone(),
            // `harbor run -d NAME` re-resolves the dataset and would build the
            // amd64 images, which docker refuses here - so ask tbrun whether
            // this task has to be built from the retargeted cache instead.
            source_dir: data::native_source(
                self.tbrun_py.as_deref(), &self.dataset, task.as_deref()),
            task,
            harness: harness.name.clone(),
            model: if harness.uses_llm { self.pending.model.clone() } else { None },
            n_concurrent: self.pending.n_concurrent,
        })
    }

    fn launch(&mut self) {
        let Some(spec) = self.run_spec() else { return };
        match data::spawn_run(&spec, &self.jobs_dir) {
            Ok(job) => {
                self.set_status(format!(
                    "started {} - {} on {}",
                    job.job_name,
                    spec.harness,
                    spec.task.as_deref().unwrap_or("ALL TASKS"),
                ));
                self.running.push(job);
                self.overlay = Overlay::None;
                self.view = View::Jobs;
                self.job_sel = 0;
                self.refresh_jobs();
            }
            Err(e) => self.set_status(format!("could not start harbor: {e}")),
        }
    }

    // ------------------------------------------------------------- verifiers

    /// Harbor's state is left exactly as it is, so switching back restores it.
    pub fn switch_source(&mut self, to: Source) {
        if to != self.source {
            self.swap_view();
        }
        self.source = to;
        if to == Source::Verifiers && self.hub_gen == 0 {
            self.open_hub();
        }
    }

    fn swap_view(&mut self) {
        let o = &mut self.other_view;
        std::mem::swap(&mut self.task_sel, &mut o.task_sel);
        std::mem::swap(&mut self.filter, &mut o.filter);
        std::mem::swap(&mut self.filter_mode, &mut o.filter_mode);
        std::mem::swap(&mut self.detail_scroll, &mut o.detail_scroll);
        std::mem::swap(&mut self.file_sel, &mut o.file_sel);
        std::mem::swap(&mut self.file_scroll, &mut o.file_scroll);
        let tab = o.detail_tab.replace(self.detail_tab);
        self.detail_tab = tab.unwrap_or(DetailTab::Anatomy);
        let focus = o.focus.replace(self.focus);
        self.focus = focus.unwrap_or(Focus::List);
    }

    fn open_hub(&mut self) {
        self.overlay = Overlay::Hub;
        if self.hub_gen == 0 {
            self.reload_hub();
        }
    }

    /// Start over from page 1 for the current query.
    fn reload_hub(&mut self) {
        self.hub_gen += 1;
        self.hub = vf::HubPage::default();
        self.hub_sel = 0;
        self.hub_rx = None;
        self.hub_loading = false;
        self.load_hub_page(1);
    }

    /// `vf::fetch_hub` blocks on a subprocess, so it runs on a thread and
    /// lands in `on_tick`.
    fn load_hub_page(&mut self, page: usize) {
        let Some(py) = self.tbrun_py.clone() else { return };
        let (tx, rx) = mpsc::channel();
        self.hub_rx = Some(rx);
        self.hub_loading = true;
        let (gen, query, fetch) = (self.hub_gen, self.hub_query.clone(), self.hub_fetch);
        std::thread::spawn(move || {
            let _ = tx.send((gen, page, fetch(&py, &query, page)));
        });
    }

    fn receive_hub(&mut self, gen: u64, page: usize, result: vf::HubPage) {
        if gen != self.hub_gen {
            return;
        }
        self.hub_loading = false;
        if page <= 1 {
            self.hub = result;
        } else if result.error.is_some() {
            self.hub.error = result.error;
        } else {
            self.hub.environments.extend(result.environments);
            self.hub.total = result.total;
            self.hub.page = result.page;
            self.hub.cached_age_s = result.cached_age_s;
            self.hub.error = None;
        }
        self.maybe_load_more();
    }

    fn maybe_load_more(&mut self) {
        let n = self.hub.environments.len();
        let near_end = n.saturating_sub(self.hub_sel + 1) <= 5;
        if near_end && n < self.hub.total && !self.hub_loading && self.hub.error.is_none() {
            self.load_hub_page(self.hub.page + 1);
        }
    }

    fn on_key_hub(&mut self, key: KeyEvent) {
        let last = self.hub.environments.len().saturating_sub(1);
        match key.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Down | KeyCode::Char('j') => {
                self.hub_sel = (self.hub_sel + 1).min(last);
                self.maybe_load_more();
            }
            KeyCode::Up | KeyCode::Char('k') => self.hub_sel = self.hub_sel.saturating_sub(1),
            KeyCode::Char('/') => {
                self.input = self.hub_query.search.clone();
                self.overlay = Overlay::HubSearch;
            }
            KeyCode::Char('o') => {
                self.hub_query.sort = (self.hub_query.sort + 1) % vf::SORTS.len();
                self.reload_hub();
            }
            KeyCode::Char('g') => {
                self.hub_query.v1_only = !self.hub_query.v1_only;
                self.reload_hub();
            }
            KeyCode::Enter => {
                if let Some(env) = self.hub.environments.get(self.hub_sel) {
                    let (id, version) = (env.id.clone(), env.version.clone());
                    self.open_vf_env(id, &version);
                }
            }
            _ => {}
        }
    }

    /// The search is typed into `input` and only becomes the query on enter.
    fn on_key_hub_search(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.overlay = Overlay::Hub,
            KeyCode::Backspace => {
                self.input.pop();
            }
            KeyCode::Char(c) => self.input.push(c),
            KeyCode::Enter => {
                self.hub_query.search = self.input.trim().to_string();
                self.overlay = Overlay::Hub;
                self.reload_hub();
            }
            _ => {}
        }
    }

    /// Pull the environment at the hub's version (if it is not already) and
    /// read its anatomy on a thread; `receive_vf` fills it in. Nothing of the
    /// last one survives.
    fn open_vf_env(&mut self, id: String, version: &str) {
        let Some(py) = self.tbrun_py.clone() else {
            return self.set_status("tbrun.py not found - verifiers browsing needs it");
        };
        let wanted = if version.is_empty() { id.clone() } else { format!("{id}@{version}") };
        self.overlay = Overlay::None;
        self.set_status(format!("pulling {wanted} ..."));
        self.vf_env = Some(VfEnv {
            id,
            anatomy: vf::Anatomy::default(),
            src: PathBuf::new(),
            readme: String::new(),
            tasks: vf::VfTasks::default(),
            loading: Some("pulling"),
            ran: vec![vf::shown(&vf::anatomy_args(&wanted))],
        });
        self.task_sel = 0;
        self.filter.clear();
        self.filter_mode = false;
        self.detail_tab = DetailTab::Anatomy;
        self.detail_scroll = 0;
        self.anatomy_sel = 0;
        self.file_sel = 0;
        self.file_scroll = 0;
        self.focus = Focus::List;
        let pull = self.vf_pull;
        self.spawn_vf(move || VfLoad::Opened(pull(&py, &wanted)));
    }

    fn spawn_vf(&mut self, work: impl FnOnce() -> VfLoad + Send + 'static) {
        self.vf_gen += 1;
        let gen = self.vf_gen;
        let (tx, rx) = mpsc::channel();
        self.vf_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send((gen, work()));
        });
    }

    fn receive_vf(&mut self, gen: u64, load: VfLoad) {
        if gen != self.vf_gen {
            return;
        }
        let Some(env) = self.vf_env.as_mut() else { return };
        env.loading = None;
        match load {
            VfLoad::Opened(Ok((src, anatomy))) => {
                env.readme =
                    vf::clean(&std::fs::read_to_string(src.join("README.md")).unwrap_or_default());
                env.src = src;
                env.anatomy = anatomy;
                let msg = format!("opened {}@{}", env.id, env.anatomy.version);
                self.detail_tab = DetailTab::Anatomy;
                self.set_status(msg);
            }
            VfLoad::Opened(Err(e)) => {
                self.vf_env = None;
                self.set_status(e);
                self.open_hub();
            }
            VfLoad::Tasks(tasks) => {
                let msg = match &tasks.error {
                    Some(e) => e.clone(),
                    None => format!("{} tasks", tasks.tasks.len()),
                };
                env.tasks = tasks;
                self.clamp_task_sel();
                self.set_status(msg);
            }
        }
    }

    /// The left list: the environment, then its tasks (filtered on their
    /// summary) or a hint row saying how to get them.
    pub fn vf_rows(&self) -> Vec<VfRow> {
        let Some(env) = &self.vf_env else { return Vec::new() };
        let mut rows = vec![VfRow::Env];
        if env.tasks.tasks.is_empty() {
            rows.push(VfRow::Hint);
            return rows;
        }
        let needle = self.filter.to_lowercase();
        rows.extend(
            env.tasks
                .tasks
                .iter()
                .enumerate()
                .filter(|(_, t)| t.summary.to_lowercase().contains(&needle))
                .map(|(i, _)| VfRow::Task(i)),
        );
        if env.tasks.truncated {
            rows.push(VfRow::Truncated);
        }
        rows
    }

    pub fn vf_hint(&self) -> String {
        match &self.vf_env {
            Some(VfEnv { loading: Some(what), .. }) => format!("{what} ..."),
            Some(env) if !env.anatomy.generation_v1 => {
                "old API: tasks are read-only for now".to_string()
            }
            _ => "i  list this environment's tasks (installs it)".to_string(),
        }
    }

    pub fn selected_vf_task(&self) -> Option<&vf::VfTask> {
        match self.vf_rows().get(self.task_sel) {
            Some(VfRow::Task(i)) => self.vf_env.as_ref()?.tasks.tasks.get(*i),
            _ => None,
        }
    }

    /// `owner/name@version`, the exact thing consent is given for.
    pub fn vf_slug(&self) -> Option<String> {
        let env = self.vf_env.as_ref()?;
        let base = env.id.split('@').next().unwrap_or(&env.id);
        Some(format!("{base}@{}", env.anatomy.version))
    }

    /// `i`: list the tasks, asking first unless this exact version is
    /// installed. The hub's `installed` flag is not consulted: it is not
    /// per version, and consent is.
    fn list_vf_tasks(&mut self) {
        let Some(env) = &self.vf_env else { return };
        if env.loading.is_some() {
            return;
        }
        if !env.anatomy.generation_v1 {
            return self.set_status("old API: tasks are read-only for now");
        }
        if (self.vf_installed)(&env.id, &env.anatomy.version) {
            self.fetch_vf_tasks(false);
        } else {
            self.overlay = Overlay::Consent;
        }
    }

    fn on_key_consent(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Char('i') | KeyCode::Char('y') => {
                self.overlay = Overlay::None;
                self.fetch_vf_tasks(true);
            }
            _ => {}
        }
    }

    fn fetch_vf_tasks(&mut self, consent: bool) {
        let (Some(py), Some(slug)) = (self.tbrun_py.clone(), self.vf_slug()) else { return };
        let what = if consent { "installing" } else { "reading tasks" };
        if let Some(env) = self.vf_env.as_mut() {
            env.loading = Some(what);
            env.tasks = vf::VfTasks::default();
            let cmd = vf::shown(&vf::tasks_args(&slug, consent));
            if !env.ran.contains(&cmd) {
                env.ran.push(cmd);
            }
        }
        self.task_sel = 0;
        self.set_status(format!("{what}: {slug} ..."));
        let fetch = self.vf_tasks_fetch;
        self.spawn_vf(move || VfLoad::Tasks(fetch(&py, &slug, consent)));
    }

    /// `enter`: on the anatomy tab with focus, open the row's file at its
    /// line; on a task, point at the command that would run it.
    fn vf_enter(&mut self) {
        if self.focus == Focus::Detail && self.detail_tab == DetailTab::Anatomy {
            return self.open_anatomy_row();
        }
        if self.selected_vf_task().is_some() {
            self.detail_tab = DetailTab::Command;
            self.detail_scroll = 0;
            self.set_status(
                "running verifiers environments arrives in the next part - the command is on this tab",
            );
        }
    }

    fn open_anatomy_row(&mut self) {
        let Some(row) = self
            .vf_env
            .as_ref()
            .and_then(|e| e.anatomy.rows.get(self.anatomy_sel))
            .cloned()
        else {
            return;
        };
        let pos = self
            .files_for_selected()
            .and_then(|f| f.listing.iter().position(|(rel, _)| *rel == row.file));
        match pos {
            Some(i) => {
                self.file_sel = i;
                self.file_scroll = row.line.saturating_sub(3) as u16;
                self.overlay = Overlay::Files;
            }
            None => self.set_status(format!("{} is not in this environment's files", row.file)),
        }
    }

    /// ↑↓ on the anatomy tab walk the rows, then scroll the README below them.
    fn step_anatomy(&mut self, dir: i32) {
        let n = self.vf_env.as_ref().map_or(0, |e| e.anatomy.rows.len());
        if dir > 0 && self.anatomy_sel + 1 < n {
            self.anatomy_sel += 1;
        } else if dir < 0 && self.detail_scroll == 0 {
            self.anatomy_sel = self.anatomy_sel.saturating_sub(1);
        } else {
            self.scroll_detail(dir);
        }
    }

    // ------------------------------------------------------------ log / view

    fn on_key_log(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('l') => {
                self.overlay = Overlay::None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.log_follow = false;
                self.log_scroll = self.log_scroll.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => self.log_scroll += 1,
            KeyCode::PageUp => {
                self.log_follow = false;
                self.log_scroll = self.log_scroll.saturating_sub(20);
            }
            KeyCode::PageDown => self.log_scroll += 20,
            KeyCode::Char('f') | KeyCode::End | KeyCode::Char('G') => {
                self.log_follow = true;
            }
            _ => {}
        }
    }

    fn open_harbor_view(&mut self) {
        if let Some(url) = &self.view_url {
            data::open_in_browser(url);
            self.set_status(format!("opened {url}"));
            return;
        }
        if self.view_proc.is_some() {
            self.set_status("harbor view is starting - waiting for its URL");
            self.view_open_pending = true;
            return;
        }
        match data::start_harbor_view(&self.jobs_dir) {
            Ok((child, log)) => {
                self.view_proc = Some(child);
                self.view_log = Some(log);
                self.view_open_pending = true;
                self.set_status("starting harbor view - browser will open when it is up");
            }
            Err(e) => self.set_status(format!("could not start harbor view: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::TaskMeta;

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn code(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    fn task(name: &str) -> TaskMeta {
        TaskMeta {
            name: name.into(),
            description: String::new(),
            summary: String::new(),
            difficulty: "easy".into(),
            category: String::new(),
            tags: vec![],
            expert_min: None,
            junior_min: None,
            cpus: None,
            memory_mb: None,
            allow_internet: None,
            instruction: String::new(),
            dir: PathBuf::new(),
        }
    }

    /// An app with three tasks and nothing else touched, so key handling can be
    /// exercised without a terminal, a dataset or harbor.
    fn app() -> App {
        let mut app = App::new("test-dataset".into(), PathBuf::from("/tmp/tbtui-test"), None);
        app.tasks = vec![task("alpha"), task("beta"), task("gamma")];
        app.task_sel = 1;
        app
    }

    #[test]
    fn f_hands_the_arrow_keys_to_the_detail_pane_and_esc_gives_them_back() {
        let mut a = app();
        assert_eq!(a.focus, Focus::List);
        a.on_key(key('f'));
        assert_eq!(a.focus, Focus::Detail);
        a.on_key(code(KeyCode::Esc));
        assert_eq!(a.focus, Focus::List);
        // f toggles too, so the same key gets you back out.
        a.on_key(key('f'));
        a.on_key(key('f'));
        assert_eq!(a.focus, Focus::List);
    }

    #[test]
    fn arrows_move_the_task_list_only_while_it_has_focus() {
        let mut a = app();
        a.on_key(key('j'));
        assert_eq!(a.task_sel, 2);
        a.on_key(key('f'));
        a.on_key(key('j')); // now scrolls the describe pane instead
        assert_eq!(a.task_sel, 2, "task selection must not move under detail focus");
        assert_eq!(a.detail_scroll, 1);
        a.on_key(key('k'));
        assert_eq!(a.detail_scroll, 0);
    }

    #[test]
    fn esc_unfocuses_rather_than_quitting_when_the_detail_pane_has_focus() {
        let mut a = app();
        a.on_key(key('f'));
        a.on_key(code(KeyCode::Esc));
        assert!(!a.should_quit);
        // Back on the list, esc still quits.
        a.on_key(code(KeyCode::Esc));
        assert!(a.should_quit);
    }

    #[test]
    fn digits_and_arrows_switch_detail_tabs_from_either_pane() {
        let mut a = app();
        a.on_key(key('2'));
        assert_eq!(a.detail_tab, DetailTab::Files);
        a.on_key(key('1'));
        assert_eq!(a.detail_tab, DetailTab::Describe);
        // There is no tab 3 any more; it must be ignored, not panic.
        a.on_key(key('3'));
        assert_eq!(a.detail_tab, DetailTab::Describe);
        a.on_key(code(KeyCode::Right));
        assert_eq!(a.detail_tab, DetailTab::Files);
        a.on_key(code(KeyCode::Right));
        assert_eq!(a.detail_tab, DetailTab::Describe, "tabs wrap");
    }

    #[test]
    fn scrolling_targets_whichever_body_the_tab_is_showing() {
        let mut a = app();
        a.on_key(key('f'));
        a.on_key(code(KeyCode::PageDown));
        assert_eq!(a.detail_scroll, 15);
        assert_eq!(a.file_scroll, 0);
        a.on_key(key('2')); // files tab
        a.on_key(code(KeyCode::PageDown));
        assert_eq!(a.file_scroll, 15, "PgDn scrolls the file body on the files tab");
    }

    #[test]
    fn moving_to_another_task_forgets_the_old_one_scroll_and_file() {
        let mut a = app();
        a.file_sel = 2;
        a.file_scroll = 9;
        a.detail_scroll = 4;
        a.on_key(key('j'));
        assert_eq!((a.file_sel, a.file_scroll, a.detail_scroll), (0, 0, 0));
    }

    #[test]
    fn filtering_resets_the_detail_pane_too() {
        let mut a = app();
        a.detail_scroll = 7;
        a.file_scroll = 3;
        a.on_key(key('/'));
        a.on_key(key('a'));
        assert_eq!((a.detail_scroll, a.file_scroll), (0, 0));
    }

    fn hub_fixture() -> vf::HubPage {
        vf::parse_hub(include_str!("../../testdata/vf/hub.json")).unwrap()
    }

    /// In Verifiers with the hub open on the six fixture rows.
    fn hub_app() -> App {
        let mut a = app();
        a.on_key(key('s'));
        a.hub = hub_fixture();
        a.hub_sel = 0;
        a
    }

    #[test]
    fn s_switches_source_and_leaves_harbor_state_alone() {
        let mut a = app();
        a.filter = "a".into();
        a.task_sel = 2;
        a.on_key(key('s'));
        assert_eq!(a.source, Source::Verifiers);
        assert_eq!(a.overlay, Overlay::Hub, "the first switch opens the hub");
        a.on_key(code(KeyCode::Esc));
        a.on_key(key('s'));
        assert_eq!(a.source, Source::Harbor);
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(a.task_sel, 2);
        assert_eq!(a.filter, "a");
        assert_eq!(a.dataset, "test-dataset");
        assert_eq!(a.tasks.len(), 3);
        // The second switch to Verifiers does not reopen the hub on its own.
        a.on_key(key('s'));
        assert_eq!(a.overlay, Overlay::None);
    }

    #[test]
    fn d_opens_the_hub_in_verifiers_and_the_dataset_picker_in_harbor() {
        let mut a = app();
        a.on_key(key('d'));
        assert_eq!(a.overlay, Overlay::Dataset);
        a.on_key(code(KeyCode::Esc));
        a.on_key(key('s'));
        a.on_key(code(KeyCode::Esc));
        assert_eq!(a.overlay, Overlay::None);
        a.on_key(key('d'));
        assert_eq!(a.overlay, Overlay::Hub);
    }

    #[test]
    fn hub_arrows_move_and_clamp_at_both_ends() {
        let mut a = hub_app();
        a.on_key(code(KeyCode::Up));
        assert_eq!(a.hub_sel, 0);
        for _ in 0..10 {
            a.on_key(key('j'));
        }
        assert_eq!(a.hub_sel, 5);
        a.on_key(key('k'));
        assert_eq!(a.hub_sel, 4);
        a.on_key(code(KeyCode::Down));
        assert_eq!(a.hub_sel, 5);
    }

    #[test]
    fn g_toggles_v1_only_and_resets_selection_to_the_top() {
        let mut a = hub_app();
        a.hub_sel = 3;
        a.on_key(key('g'));
        assert!(a.hub_query.v1_only);
        assert_eq!(a.hub_sel, 0);
        assert!(a.hub.environments.is_empty(), "a reload clears the old rows");
        a.on_key(key('g'));
        assert!(!a.hub_query.v1_only);
    }

    #[test]
    fn o_cycles_through_all_four_sorts_and_wraps() {
        let mut a = hub_app();
        let mut seen = vec![a.hub_query.sort];
        for _ in 0..4 {
            a.on_key(key('o'));
            seen.push(a.hub_query.sort);
        }
        assert_eq!(seen, [0, 1, 2, 3, 0]);
        assert_eq!(a.overlay, Overlay::Hub);
    }

    #[test]
    fn search_text_is_committed_on_enter_and_discarded_on_esc() {
        let mut a = hub_app();
        a.on_key(key('/'));
        assert_eq!(a.overlay, Overlay::HubSearch);
        for c in "mathx".chars() {
            a.on_key(key(c));
        }
        a.on_key(code(KeyCode::Backspace));
        assert_eq!(a.hub_query.search, "", "nothing is committed while typing");
        a.on_key(code(KeyCode::Enter));
        assert_eq!(a.hub_query.search, "math");
        assert_eq!(a.overlay, Overlay::Hub);
        a.on_key(key('/'));
        for c in "code".chars() {
            a.on_key(key(c));
        }
        a.on_key(code(KeyCode::Esc));
        assert_eq!(a.hub_query.search, "math");
        assert_eq!(a.overlay, Overlay::Hub);
    }

    #[test]
    fn s_while_typing_a_filter_types_the_letter_instead_of_switching() {
        let mut a = app();
        a.on_key(key('/'));
        a.on_key(key('s'));
        assert_eq!(a.filter, "s");
        assert_eq!(a.source, Source::Harbor);
    }

    #[test]
    fn a_stale_hub_result_for_an_old_query_is_dropped() {
        let mut a = hub_app();
        let old = a.hub_gen;
        a.on_key(key('o'));
        assert_ne!(a.hub_gen, old);
        a.receive_hub(old, 1, hub_fixture());
        assert!(a.hub.environments.is_empty(), "a result for the old sort must not land");
        a.receive_hub(a.hub_gen, 1, hub_fixture());
        assert_eq!(a.hub.environments.len(), 6);
    }

    #[test]
    fn empty_hub_with_an_error_does_not_panic_on_enter() {
        let mut a = hub_app();
        a.hub = vf::HubPage { error: Some("prime not found".into()), ..Default::default() };
        a.on_key(code(KeyCode::Down));
        a.on_key(code(KeyCode::Enter));
        assert!(a.vf_env.is_none());
        assert_eq!(a.overlay, Overlay::Hub);
    }

    #[test]
    fn enter_records_the_chosen_environment_and_closes_the_hub() {
        let mut a = hub_app();
        a.tbrun_py = Some(PathBuf::from("/fake/tbrun.py"));
        a.vf_pull = fake_pull;
        a.on_key(key('j'));
        a.on_key(code(KeyCode::Enter));
        let row = &hub_fixture().environments[1];
        let id = row.id.clone();
        assert_eq!(a.vf_env.as_ref().map(|e| e.id.clone()), Some(id.clone()));
        assert_eq!(a.vf_env.as_ref().and_then(|e| e.loading), Some("pulling"));
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(a.status, format!("pulling {id}@{} ...", row.version));
        settle_vf(&mut a);
        let env = a.vf_env.as_ref().unwrap();
        assert_eq!(env.anatomy.rows.len(), 9);
        assert_eq!(env.src, testdata("v1env"));
        assert_eq!(a.detail_tab, DetailTab::Anatomy);
        assert_eq!(a.vf_rows()[0], VfRow::Env);
    }

    /// Fails with the id it was asked to pull, so a test can read it back.
    fn echo_pull(_: &Path, id: &str) -> Result<(PathBuf, vf::Anatomy), String> {
        Err(format!("asked for {id}"))
    }

    #[test]
    fn enter_opens_the_version_the_hub_row_shows() {
        let mut a = hub_app();
        a.tbrun_py = Some(PathBuf::from("/fake/tbrun.py"));
        a.vf_pull = echo_pull;
        a.on_key(key('j'));
        a.on_key(code(KeyCode::Enter));
        let ran = a.vf_env.as_ref().unwrap().ran.clone();
        assert_eq!(ran, ["tbrun vf anatomy zapier/AutomationBench@1.0.7 --json"]);
        settle_vf(&mut a);
        assert_eq!(a.status, "asked for zapier/AutomationBench@1.0.7");
    }

    #[test]
    fn a_hub_row_without_a_version_opens_the_bare_id() {
        let mut a = hub_app();
        a.tbrun_py = Some(PathBuf::from("/fake/tbrun.py"));
        a.vf_pull = echo_pull;
        a.hub.environments[0].version = String::new();
        a.on_key(code(KeyCode::Enter));
        settle_vf(&mut a);
        assert_eq!(a.status, "asked for hud/hud-text-2048");
    }

    #[test]
    fn without_tbrun_py_the_hub_loads_nothing() {
        let a = hub_app();
        assert!(a.tbrun_py.is_none());
        assert!(!a.hub_loading);
        assert!(a.hub_rx.is_none());
    }

    fn fake_fetch(_: &Path, _: &vf::HubQuery, page: usize) -> vf::HubPage {
        let mut p = hub_fixture();
        p.total = 18;
        p.page = page;
        for e in &mut p.environments {
            e.id = format!("{}-p{page}", e.id);
        }
        p
    }

    fn settle(a: &mut App) {
        let start = Instant::now();
        while a.hub_loading && start.elapsed() < Duration::from_secs(5) {
            a.on_tick();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!a.hub_loading, "hub load never arrived");
    }

    #[test]
    fn nearing_the_end_loads_the_next_page_and_appends_it() {
        let mut a = app();
        a.tbrun_py = Some(PathBuf::from("/fake/tbrun.py"));
        a.hub_fetch = fake_fetch;
        a.on_key(key('s'));
        assert!(a.hub_loading);
        settle(&mut a);
        // Six rows with the cursor on row 0 is already within 5 of the end,
        // so page 2 follows page 1 without a key press; then it stops.
        assert_eq!(a.hub.environments.len(), 12);
        assert!(a.hub.environments[6].id.ends_with("-p2"));
        for _ in 0..5 {
            a.on_key(key('j'));
        }
        assert!(!a.hub_loading, "row 5 of 12 is 6 from the end");
        a.on_key(key('j'));
        assert!(a.hub_loading, "row 6 of 12 is within 5 of the end");
        settle(&mut a);
        assert_eq!(a.hub.environments.len(), 18);
        assert_eq!(a.hub_sel, 6);
        for _ in 0..20 {
            a.on_key(key('j'));
        }
        assert!(!a.hub_loading, "all 18 of 18 are here; nothing more to load");
        assert_eq!(a.hub_sel, 17);
    }

    // ------------------------------------------------- verifiers environment

    fn testdata(p: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../testdata/vf").join(p)
    }

    fn fixture_anatomy() -> vf::Anatomy {
        vf::parse_anatomy(include_str!("../../testdata/vf/anatomy.json")).unwrap()
    }

    fn fixture_tasks() -> vf::VfTasks {
        vf::parse_tasks(include_str!("../../testdata/vf/tasks.json")).unwrap()
    }

    fn fake_pull(_: &Path, id: &str) -> Result<(PathBuf, vf::Anatomy), String> {
        if id.contains("broken") {
            return Err(format!("{id}: pull failed"));
        }
        Ok((testdata("v1env"), fixture_anatomy()))
    }

    /// Says which consent it was called with, so tests can read it back.
    fn fake_tasks(_: &Path, id: &str, consent: bool) -> vf::VfTasks {
        let mut t = fixture_tasks();
        t.tasks[0].summary = format!("{id} consent={consent}");
        t
    }

    fn settle_vf(a: &mut App) {
        let start = Instant::now();
        while a.vf_rx.is_some() && start.elapsed() < Duration::from_secs(5) {
            a.on_tick();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(a.vf_rx.is_none(), "environment load never arrived");
    }

    /// In Verifiers with the fixture environment open (v1 or legacy), with or
    /// without its tasks, and the hub closed.
    fn env_app(v1: bool, with_tasks: bool) -> App {
        let mut a = hub_app();
        a.on_key(code(KeyCode::Esc));
        a.tbrun_py = Some(PathBuf::from("/fake/tbrun.py"));
        a.vf_pull = fake_pull;
        a.vf_tasks_fetch = fake_tasks;
        let mut anatomy = fixture_anatomy();
        anatomy.generation_v1 = v1;
        a.vf_env = Some(VfEnv {
            id: "seyon/mini-env".into(),
            anatomy,
            src: testdata("v1env"),
            readme: String::new(),
            tasks: if with_tasks { fixture_tasks() } else { vf::VfTasks::default() },
            loading: None,
            ran: Vec::new(),
        });
        a.vf_installed = never_installed;
        a
    }

    fn never_installed(_: &str, _: &str) -> bool {
        false
    }

    fn only_installed_env(id: &str, version: &str) -> bool {
        id == "seyon/installed-env" && version == "0.2.0"
    }

    #[test]
    fn the_files_caches_follow_the_source_dir_not_the_id() {
        let mut a = env_app(true, false);
        a.source = Source::Verifiers;
        let first = a.files_for_selected().unwrap().listing.clone();
        assert!(first.iter().any(|(rel, _)| rel == "mini_env/taskset.py"));
        let (_, before) = a.browsed_file().unwrap();
        a.vf_env.as_mut().unwrap().src = testdata("legacyenv");
        let second = a.files_for_selected().unwrap().listing.clone();
        assert!(second.iter().any(|(rel, _)| rel == "legacy_env.py"), "{second:?}");
        assert!(!second.iter().any(|(rel, _)| rel == "mini_env/taskset.py"));
        a.file_sel = second.iter().position(|(rel, _)| rel == "pyproject.toml").unwrap();
        let (_, after) = a.browsed_file().unwrap();
        assert_ne!(before, after);
    }

    #[test]
    fn verifiers_readme_and_file_text_lose_escape_sequences() {
        let dir = std::env::temp_dir().join(format!("tbtui-vf-clean-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("README.md"), "# T\u{1b}]0;pwned\u{7}itle\n").unwrap();
        std::fs::write(dir.join("a.py"), "x = 1\u{1b}[2J\n\ty = 2\n").unwrap();
        let mut a = env_app(true, false);
        a.source = Source::Verifiers;
        a.vf_env.as_mut().unwrap().loading = Some("pulling");
        let gen = a.vf_gen;
        a.receive_vf(gen, VfLoad::Opened(Ok((dir.clone(), fixture_anatomy()))));
        assert_eq!(a.vf_env.as_ref().unwrap().readme, "# T]0;pwneditle\n");
        let listing = a.files_for_selected().unwrap().listing.clone();
        a.file_sel = listing.iter().position(|(rel, _)| rel == "a.py").unwrap();
        let (_, content) = a.browsed_file().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(content, "x = 1[2J\n\ty = 2\n");
    }

    #[test]
    fn verifiers_has_four_tabs_and_harbor_still_has_two() {
        let mut a = app();
        assert_eq!(a.detail_tabs(), [DetailTab::Describe, DetailTab::Files]);
        a.on_key(key('s'));
        assert_eq!(
            a.detail_tabs(),
            [DetailTab::Anatomy, DetailTab::Task, DetailTab::Files, DetailTab::Command]
        );
    }

    #[test]
    fn digit_4_selects_command_in_verifiers_and_is_ignored_in_harbor() {
        let mut a = app();
        a.on_key(key('4'));
        assert_eq!(a.detail_tab, DetailTab::Describe);
        let mut a = env_app(true, false);
        a.on_key(key('4'));
        assert_eq!(a.detail_tab, DetailTab::Command);
        a.on_key(key('2'));
        assert_eq!(a.detail_tab, DetailTab::Task);
        a.on_key(code(KeyCode::Left));
        assert_eq!(a.detail_tab, DetailTab::Anatomy);
        a.on_key(code(KeyCode::Left));
        assert_eq!(a.detail_tab, DetailTab::Command, "tabs wrap");
    }

    #[test]
    fn enter_on_an_anatomy_row_opens_that_file_scrolled_to_its_line() {
        let mut a = env_app(true, false);
        a.on_key(key('f'));
        a.on_key(key('j')); // row 1: task MiniTask, line 8
        assert_eq!(a.anatomy_sel, 1);
        a.on_key(code(KeyCode::Enter));
        assert_eq!(a.overlay, Overlay::Files);
        let listing = a.files_for_selected().unwrap().listing.clone();
        assert_eq!(listing[a.file_sel].0, "mini_env/taskset.py");
        assert_eq!(a.file_scroll, 5);
    }

    #[test]
    fn arrows_walk_the_anatomy_rows_then_scroll_the_readme() {
        let mut a = env_app(true, false);
        a.on_key(key('f'));
        for _ in 0..8 {
            a.on_key(key('j'));
        }
        assert_eq!((a.anatomy_sel, a.detail_scroll), (8, 0));
        a.on_key(key('j'));
        a.on_key(key('j'));
        assert_eq!((a.anatomy_sel, a.detail_scroll), (8, 2));
        a.on_key(key('k'));
        a.on_key(key('k'));
        a.on_key(key('k'));
        assert_eq!((a.anatomy_sel, a.detail_scroll), (7, 0));
    }

    #[test]
    fn an_anatomy_row_whose_file_is_missing_from_the_listing_sets_a_status_and_opens_nothing() {
        let mut a = env_app(true, false);
        a.vf_env.as_mut().unwrap().anatomy.rows[0].file = "nope/missing.py".into();
        a.on_key(key('f'));
        a.on_key(code(KeyCode::Enter));
        assert_eq!(a.overlay, Overlay::None);
        assert!(a.status.contains("nope/missing.py"), "{}", a.status);
    }

    #[test]
    fn enter_on_a_task_never_opens_the_harbor_wizard() {
        let mut a = env_app(true, true);
        a.on_key(key('j'));
        assert_eq!(a.vf_rows()[a.task_sel], VfRow::Task(0));
        a.on_key(code(KeyCode::Enter));
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(a.detail_tab, DetailTab::Command);
        assert_eq!(
            a.status,
            "running verifiers environments arrives in the next part - the command is on this tab"
        );
        a.on_key(key('r'));
        assert_eq!(a.overlay, Overlay::None);
    }

    #[test]
    fn i_on_a_legacy_environment_does_not_open_consent() {
        let mut a = env_app(false, false);
        a.on_key(key('i'));
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(a.vf_env.as_ref().unwrap().loading, None);
        assert!(a.vf_rx.is_none());
    }

    #[test]
    fn i_on_an_installed_environment_skips_consent() {
        let mut a = env_app(true, false);
        a.vf_installed = only_installed_env;
        a.vf_env.as_mut().unwrap().id = "seyon/installed-env".into();
        a.on_key(key('i'));
        assert_eq!(a.overlay, Overlay::None);
        settle_vf(&mut a);
        let env = a.vf_env.as_ref().unwrap();
        assert_eq!(env.tasks.tasks[0].summary, "seyon/installed-env@0.2.0 consent=false");
        assert_eq!(env.loading, None);
        assert_eq!(env.ran, ["tbrun vf tasks seyon/installed-env@0.2.0 --json"]);
    }

    #[test]
    fn a_hub_row_flagged_installed_without_this_versions_marker_still_asks() {
        let mut a = env_app(true, false);
        a.vf_installed = only_installed_env;
        a.hub.environments[0].id = "seyon/mini-env".into();
        a.hub.environments[0].installed = true;
        a.on_key(key('i'));
        assert_eq!(a.overlay, Overlay::Consent);
        assert!(a.vf_rx.is_none());
    }

    #[test]
    fn i_then_y_installs_with_consent() {
        let mut a = env_app(true, false);
        a.on_key(key('i'));
        assert_eq!(a.overlay, Overlay::Consent);
        a.on_key(key('y'));
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(a.vf_env.as_ref().unwrap().loading, Some("installing"));
        settle_vf(&mut a);
        let env = a.vf_env.as_ref().unwrap();
        assert_eq!(env.tasks.tasks[0].summary, "seyon/mini-env@0.2.0 consent=true");
        assert_eq!(env.ran, ["tbrun vf tasks seyon/mini-env@0.2.0 --json -y"]);
        assert_eq!(a.vf_rows().len(), 4, "the environment and three tasks");
    }

    #[test]
    fn esc_on_consent_leaves_nothing_loading() {
        let mut a = env_app(true, false);
        a.on_key(key('i'));
        assert_eq!(a.overlay, Overlay::Consent);
        a.on_key(code(KeyCode::Esc));
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(a.vf_env.as_ref().unwrap().loading, None);
        assert!(a.vf_rx.is_none());
    }

    #[test]
    fn the_task_filter_matches_summaries_and_keeps_the_environment_row() {
        let mut a = env_app(true, true);
        assert_eq!(
            a.vf_rows(),
            [VfRow::Env, VfRow::Task(0), VfRow::Task(1), VfRow::Task(2)]
        );
        a.on_key(key('/'));
        for c in "SUM-1".chars() {
            a.on_key(key(c));
        }
        a.on_key(code(KeyCode::Enter));
        assert_eq!(a.vf_rows(), [VfRow::Env, VfRow::Task(1)]);
        a.vf_env.as_mut().unwrap().tasks.truncated = true;
        assert_eq!(a.vf_rows(), [VfRow::Env, VfRow::Task(1), VfRow::Truncated]);
    }

    #[test]
    fn a_v1_environment_without_tasks_shows_the_hint_row() {
        let a = env_app(true, false);
        assert_eq!(a.vf_rows(), [VfRow::Env, VfRow::Hint]);
        assert_eq!(a.vf_hint(), "i  list this environment's tasks (installs it)");
        let a = env_app(false, false);
        assert_eq!(a.vf_hint(), "old API: tasks are read-only for now");
    }

    #[test]
    fn switching_environment_resets_tab_scroll_and_file_selection() {
        let mut a = env_app(true, true);
        a.detail_tab = DetailTab::Command;
        a.detail_scroll = 5;
        a.file_sel = 2;
        a.file_scroll = 9;
        a.anatomy_sel = 3;
        a.task_sel = 2;
        a.filter = "sum".into();
        a.focus = Focus::Detail;
        a.on_key(code(KeyCode::Esc));
        a.on_key(key('d'));
        a.on_key(code(KeyCode::Enter));
        settle_vf(&mut a);
        assert_eq!(a.detail_tab, DetailTab::Anatomy);
        assert_eq!(
            (a.detail_scroll, a.file_sel, a.file_scroll, a.anatomy_sel, a.task_sel),
            (0, 0, 0, 0, 0)
        );
        assert!(a.filter.is_empty());
        assert_eq!(a.vf_env.as_ref().unwrap().id, hub_fixture().environments[0].id);
    }

    #[test]
    fn a_failed_pull_says_why_and_reopens_the_hub() {
        let mut a = env_app(true, false);
        a.hub.environments[0].id = "x/broken".into();
        a.on_key(key('d'));
        a.on_key(code(KeyCode::Enter));
        settle_vf(&mut a);
        assert_eq!(a.status, "x/broken@0.1.0: pull failed");
        assert_eq!(a.overlay, Overlay::Hub);
        assert!(a.vf_env.is_none());
    }

    #[test]
    fn a_result_for_an_environment_no_longer_open_is_dropped() {
        let mut a = env_app(true, false);
        a.on_key(key('d'));
        a.on_key(code(KeyCode::Enter));
        let old = a.vf_gen;
        a.on_key(key('d'));
        a.on_key(key('j'));
        a.on_key(code(KeyCode::Enter));
        a.receive_vf(old, VfLoad::Tasks(fixture_tasks()));
        assert!(a.vf_env.as_ref().unwrap().tasks.tasks.is_empty());
        assert_eq!(a.vf_env.as_ref().unwrap().id, hub_fixture().environments[1].id);
        settle_vf(&mut a);
    }

    #[test]
    fn switching_back_to_harbor_restores_its_tab_selection_and_filter() {
        let mut a = app();
        a.task_sel = 2;
        a.on_key(key('2'));
        a.filter = "a".into();
        a.on_key(key('s'));
        assert_eq!(a.detail_tab, DetailTab::Anatomy);
        assert_eq!((a.task_sel, a.filter.as_str()), (0, ""));
        a.on_key(code(KeyCode::Esc));
        a.on_key(key('4'));
        a.on_key(key('s'));
        assert_eq!(a.detail_tab, DetailTab::Files);
        assert_eq!((a.task_sel, a.filter.as_str()), (2, "a"));
        a.on_key(key('s'));
        assert_eq!(a.detail_tab, DetailTab::Command);
    }
}
