//! tbtui - the full-screen interface behind `tbrun start`.
//!
//! Everything is menu-driven: pick a task (ranked least → most complex),
//! pick a harness, pick a model, confirm, run. No flags to remember.
//!
//!     tbtui [--dataset D] [--jobs-dir DIR] [--tbrun path/to/tbrun.py]
//!           [--source harbor|verifiers]

mod app;
mod data;
mod highlight;
mod ui;
mod vf;

use std::path::PathBuf;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event, KeyEventKind};

const DEFAULT_DATASET: &str = "terminal-bench/terminal-bench-2-1";

fn main() -> std::io::Result<()> {
    let (dataset, jobs_dir, tbrun_py, source) = parse_args();
    let mut app = app::App::new(dataset, jobs_dir, tbrun_py);
    app.switch_source(source);

    let mut terminal = ratatui::init();
    let result = run(&mut terminal, &mut app);
    ratatui::restore();

    let n = app.running.len();
    if n > 0 {
        println!(
            "note: {n} harbor job(s) still running in the background - \
             logs in {}/.logs/, results land in {}",
            app.jobs_dir.display(),
            app.jobs_dir.display()
        );
    }
    if app.view_proc.is_some() {
        if let Some(url) = &app.view_url {
            println!("note: harbor view is still serving at {url}");
        } else {
            println!("note: harbor view is still running");
        }
    }
    result
}

fn run(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut app::App,
) -> std::io::Result<()> {
    while !app.should_quit {
        terminal.draw(|f| ui::draw(f, app))?;
        if event::poll(Duration::from_millis(200))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => app.on_key(key),
                _ => {}
            }
        }
        app.on_tick();
    }
    Ok(())
}

fn parse_args() -> (String, PathBuf, Option<PathBuf>, app::Source) {
    let mut dataset = DEFAULT_DATASET.to_string();
    let mut jobs_dir: Option<PathBuf> = None;
    let mut tbrun_py: Option<PathBuf> = None;
    let mut source = app::Source::Harbor;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dataset" | "-d" => {
                if let Some(v) = args.next() {
                    dataset = v;
                }
            }
            "--jobs-dir" | "-o" => jobs_dir = args.next().map(PathBuf::from),
            "--tbrun" => tbrun_py = args.next().map(PathBuf::from),
            "--source" => match args.next().as_deref() {
                Some("harbor") => source = app::Source::Harbor,
                Some("verifiers") => source = app::Source::Verifiers,
                other => {
                    eprintln!("tbtui: --source takes harbor or verifiers, not {other:?}");
                    std::process::exit(2);
                }
            },
            "--help" | "-h" => {
                println!(
                    "tbtui - full-screen task runner (usually launched as `tbrun start`)\n\
                     \n  --dataset D    dataset name (default {DEFAULT_DATASET}),\n\
                 or press d in the UI to pick one\n\
                     \n  --jobs-dir DIR where job results live (default ./jobs)\n\
                     \n  --tbrun PATH   tbrun.py, used to decode reports\n\
                     \n  --source S     harbor (default) or verifiers; press s in the UI to switch"
                );
                std::process::exit(0);
            }
            _ => {}
        }
    }
    // Fall back to a jobs/ dir next to tbrun.py, else the cwd's jobs/.
    let jobs_dir = jobs_dir.unwrap_or_else(|| {
        tbrun_py
            .as_deref()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .map(|repo| repo.join("jobs"))
            .unwrap_or_else(|| PathBuf::from("jobs"))
    });
    // Find tbrun.py near the binary if not given.
    let tbrun_py = tbrun_py.or_else(|| {
        let exe = std::env::current_exe().ok()?;
        // tools/tbtui/target/release/tbtui -> tools/tbrun.py
        exe.ancestors()
            .map(|a| a.join("tbrun.py"))
            .find(|p| p.is_file())
    });
    (dataset, jobs_dir, tbrun_py, source)
}
