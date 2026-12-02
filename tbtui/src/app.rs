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

/// The verifiers environment chosen from the hub. Task 8 fills and reads it.
#[allow(dead_code)]
pub struct VfEnv {
    pub id: String,
    pub anatomy: vf::Anatomy,
    pub src: PathBuf,
    pub tasks: vf::VfTasks,
    pub loading: Option<&'static str>,
}

/// What a hub load thread sends back: the query generation it was started
/// under, the page number, and the page.
type HubResult = (u64, usize, vf::HubPage);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DetailTab {
    Describe,
    Files,
}

pub const DETAIL_TABS: [DetailTab; 2] = [DetailTab::Describe, DetailTab::Files];

impl DetailTab {
    pub fn title(self) -> &'static str {
        match self {
            DetailTab::Describe => "describe",
            DetailTab::Files => "files",
        }
    }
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
    #[allow(dead_code)] // opened by Task 8's `i`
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
            Overlay::Consent => {
                if key.code == KeyCode::Esc {
                    self.overlay = Overlay::None
                }
            }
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
            && self.view == View::Tasks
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
            // The Harbor views and the run wizard belong to Harbor; Task 8
            // gives the verifiers side its own keys here.
            _ if self.source == Source::Verifiers => {
                if key.code == KeyCode::Char('d') {
                    self.open_hub();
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
                if i < DETAIL_TABS.len() {
                    self.detail_tab = DETAIL_TABS[i];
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
                if self.selected_task().is_some() {
                    self.file_scroll = 0;
                    self.overlay = Overlay::Files;
                }
                return;
            }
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

    /// Contents of the file selected in the browser, cached per task+file.
    pub fn browsed_file(&mut self) -> Option<(String, String)> {
        let (task_name, dir) = {
            let t = self.selected_task()?;
            (t.name.clone(), t.dir.clone())
        };
        let sel = self.file_sel;
        let rel = self.files_for_selected()?.listing.get(sel)?.0.clone();
        let key = format!("{task_name}\u{0}{rel}");
        let content = self
            .file_content_cache
            .entry(key)
            .or_insert_with(|| data::read_task_file(&dir, &rel))
            .clone();
        Some((rel, content))
    }

    fn step_detail_tab(&mut self, dir: i32) {
        let idx = DETAIL_TABS.iter().position(|&t| t == self.detail_tab).unwrap_or(0);
        let n = DETAIL_TABS.len() as i32;
        self.detail_tab = DETAIL_TABS[((idx as i32 + dir).rem_euclid(n)) as usize];
        self.detail_scroll = 0;
    }

    /// Files behind the tests/solution/env tabs, loaded once per task.
    pub fn files_for_selected(&mut self) -> Option<&TaskFiles> {
        let (name, dir) = {
            let t = self.selected_task()?;
            (t.name.clone(), t.dir.clone())
        };
        Some(
            self.files_cache
                .entry(name)
                .or_insert_with(|| data::load_task_files(&dir)),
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
        self.source = to;
        if to == Source::Verifiers && self.hub_gen == 0 {
            self.open_hub();
        }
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
                    let id = env.id.clone();
                    self.open_vf_env(id);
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

    /// Task 8 replaces this with pulling the environment and reading it.
    fn open_vf_env(&mut self, id: String) {
        self.set_status(format!("opening {id} ..."));
        self.vf_env = Some(VfEnv {
            id,
            anatomy: vf::Anatomy::default(),
            src: PathBuf::new(),
            tasks: vf::VfTasks::default(),
            loading: None,
        });
        self.overlay = Overlay::None;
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
        a.on_key(key('j'));
        a.on_key(code(KeyCode::Enter));
        let id = hub_fixture().environments[1].id.clone();
        assert_eq!(a.vf_env.as_ref().map(|e| e.id.clone()), Some(id.clone()));
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(a.status, format!("opening {id} ..."));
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
}
