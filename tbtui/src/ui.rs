//! All rendering. The look borrows from k9s: orange logo and titles, sky-blue
//! borders, aqua selection bar, colored badges, hotkey table in the header.

use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, BorderType, Clear, List, ListItem, ListState, Paragraph, Wrap,
};
use ratatui::Frame;

use crate::app::{App, DetailTab, Overlay, View, CONCURRENCY_STEPS};
use crate::data::{self, JobStatus, TaskMeta};

// ------------------------------------------------------------------- theme

pub const ORANGE: Color = Color::Rgb(0xff, 0xa5, 0x00);
pub const AQUA: Color = Color::Rgb(0x00, 0xff, 0xff);
pub const SKYBLUE: Color = Color::Rgb(0x87, 0xce, 0xfa);
pub const STEEL: Color = Color::Rgb(0x5f, 0x87, 0xaf);
pub const HOTKEY: Color = Color::Rgb(0x00, 0xbf, 0xff);
pub const DIM: Color = Color::Rgb(0x87, 0x87, 0x87);
pub const GREEN: Color = Color::Rgb(0x5f, 0xd7, 0x5f);
pub const YELLOW: Color = Color::Rgb(0xff, 0xd7, 0x5f);
pub const RED: Color = Color::Rgb(0xff, 0x5f, 0x5f);
pub const MAGENTA: Color = Color::Rgb(0xd7, 0x87, 0xff);
pub const WHITE: Color = Color::Rgb(0xe4, 0xe4, 0xe4);

fn pane_block(title: String) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(STEEL))
        .title(Span::styled(
            format!(" {title} "),
            Style::new().fg(ORANGE).add_modifier(Modifier::BOLD),
        ))
}

fn selected_style() -> Style {
    Style::new().fg(Color::Black).bg(AQUA).add_modifier(Modifier::BOLD)
}

fn difficulty_badge(d: &str) -> Span<'static> {
    let (label, color) = match d {
        "easy" => ("EASY", GREEN),
        "medium" => ("MED ", YELLOW),
        "hard" => ("HARD", RED),
        _ => (" ?  ", MAGENTA),
    };
    Span::styled(label.to_string(), Style::new().fg(color).add_modifier(Modifier::BOLD))
}

fn status_span(s: &JobStatus) -> Span<'static> {
    match s {
        JobStatus::Running => Span::styled("RUNNING", Style::new().fg(YELLOW).bold()),
        JobStatus::Complete => Span::styled("COMPLETE", Style::new().fg(GREEN).bold()),
        JobStatus::Interrupted => Span::styled("INTERRUPTED", Style::new().fg(RED).bold()),
        JobStatus::Empty => Span::styled("NO RESULT", Style::new().fg(DIM)),
    }
}

const LOGO: [&str; 5] = [
    r" _   _                      ",
    r"| |_| |__  _ __ _   _ _ __  ",
    r"| __| '_ \| '__| | | | '_ \ ",
    r"| |_| |_) | |  | |_| | | | |",
    r" \__|_.__/|_|   \__,_|_| |_|",
];

// -------------------------------------------------------------------- draw

pub fn draw(f: &mut Frame, app: &mut App) {
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(6),
        Constraint::Min(5),
        Constraint::Length(1),
    ])
    .areas(f.area());

    draw_header(f, app, header);
    match app.view {
        View::Tasks => draw_tasks(f, app, body),
        View::Jobs => draw_jobs(f, app, body),
    }
    draw_footer(f, app, footer);

    match app.overlay {
        Overlay::None => {}
        Overlay::Dataset => draw_dataset_picker(f, app),
        Overlay::DatasetCustom => draw_text_input(
            f,
            "any harbor dataset",
            "e.g. researchcodebench, scale-ai/swe-atlas-tw, swe-gen-js",
            &app.input,
        ),
        Overlay::Harness => draw_harness_picker(f, app),
        Overlay::Model => draw_model_picker(f, app),
        Overlay::HarnessCustom => draw_text_input(
            f,
            "custom harness",
            "module.path:ClassName - your own harness adapter",
            &app.input,
        ),
        Overlay::ModelCustom => {
            draw_text_input(f, "custom model", "any model id harbor accepts", &app.input)
        }
        Overlay::Confirm => draw_confirm(f, app),
        Overlay::Log => draw_log(f, app),
        Overlay::Files => draw_files(f, app),
        Overlay::Help => draw_help(f),
    }
}

// ------------------------------------------------------------- file browser

fn draw_files(f: &mut Frame, app: &mut App) {
    let task_name = match app.selected_task() {
        Some(t) => t.name.clone(),
        None => return,
    };
    let listing = match app.files_for_selected() {
        Some(files) => files.listing.clone(),
        None => return,
    };
    let area = overlay_area(f, 94, f.area().height.saturating_sub(3));
    f.render_widget(Clear, area);
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(32), Constraint::Min(30)]).areas(area);

    let items: Vec<ListItem> = listing
        .iter()
        .map(|(rel, size)| {
            ListItem::new(Line::from(vec![
                Span::styled(rel.clone(), Style::new().fg(SKYBLUE)),
                Span::styled(
                    format!("  {}", data::human_size(*size)),
                    Style::new().fg(DIM),
                ),
            ]))
        })
        .collect();
    let list = List::new(items)
        .block(
            pane_block(format!("{task_name} files({})", listing.len()))
                .border_style(Style::new().fg(AQUA)),
        )
        .highlight_style(selected_style())
        .highlight_symbol("▍");
    let mut state = ListState::default();
    state.select((!listing.is_empty()).then_some(app.file_sel));
    f.render_stateful_widget(list, left, &mut state);

    let (rel, content) = app
        .browsed_file()
        .unwrap_or_else(|| ("(no files)".into(), String::new()));
    let lines = crate::highlight::highlight(&rel, &content, "");
    let inner_h = right.height.saturating_sub(2) as usize;
    let max_scroll = lines.len().saturating_sub(inner_h) as u16;
    if app.file_scroll > max_scroll {
        app.file_scroll = max_scroll;
    }
    let hint = if max_scroll > 0 {
        format!(" ↑↓ pick file · ^d/^u scroll ({}/{max_scroll}) · esc close ", app.file_scroll)
    } else {
        " ↑↓ pick file · esc close ".to_string()
    };
    f.render_widget(
        Paragraph::new(Text::from(lines))
            .block(
                pane_block(rel)
                    .border_style(Style::new().fg(AQUA))
                    .title_bottom(Span::styled(hint, Style::new().fg(DIM))),
            )
            .scroll((app.file_scroll, 0)),
        right,
    );
}

// ------------------------------------------------------------------ header

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let [info, keys, logo] = Layout::horizontal([
        Constraint::Percentage(34),
        Constraint::Min(20),
        Constraint::Length(30),
    ])
    .areas(area);

    let label = |s: &str| Span::styled(format!("{s:<10}"), Style::new().fg(ORANGE).bold());
    let value = |s: String| Span::styled(s, Style::new().fg(WHITE));
    let n_running = app.running.len();
    let info_lines = vec![
        // No <d> hint here: the info column is narrow and a long dataset name
        // truncates it to "<d> ch". The key column carries it in full.
        Line::from(vec![label("Dataset:"), value(app.dataset.clone())]),
        Line::from(vec![label("Tasks:"), value(format!("{}", app.tasks.len()))]),
        Line::from(vec![label("Jobs:"), value(format!("{}", app.jobs.len()))]),
        Line::from(vec![
            label("Running:"),
            Span::styled(
                format!("{n_running}"),
                Style::new().fg(if n_running > 0 { YELLOW } else { WHITE }).bold(),
            ),
        ]),
        Line::from(vec![label("Jobs dir:"), value(app.jobs_dir.display().to_string())]),
    ];
    f.render_widget(Paragraph::new(info_lines), info);

    let hint = |k: &str, d: &str| {
        Line::from(vec![
            Span::styled(format!("<{k}>"), Style::new().fg(HOTKEY).bold()),
            Span::styled(format!(" {d}"), Style::new().fg(DIM)),
        ])
    };
    let key_lines: Vec<Line> = match app.view {
        View::Tasks => vec![
            hint("enter", "run this task"),
            hint("d", "change benchmark"),
            hint("←→", "describe/tests/solution/env"),
            hint("/", "filter tasks"),
            hint("tab", "jobs view"),
            hint("?", "help"),
        ],
        View::Jobs => vec![
            hint("enter/l", "tail live log"),
            hint("v", "harbor view (browser)"),
            hint("tab", "tasks view"),
            hint("R", "refresh"),
            hint("?", "help"),
        ],
    };
    f.render_widget(Paragraph::new(key_lines), keys);

    let logo_lines: Vec<Line> = LOGO
        .iter()
        .map(|l| Line::from(Span::styled(*l, Style::new().fg(ORANGE).bold())))
        .collect();
    f.render_widget(Paragraph::new(logo_lines).alignment(Alignment::Right), logo);
}

// ------------------------------------------------------------------- tasks

fn draw_tasks(f: &mut Frame, app: &mut App, area: Rect) {
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(42), Constraint::Min(30)]).areas(area);

    let filtered = app.filtered_tasks();
    let mut items: Vec<ListItem> = Vec::with_capacity(filtered.len() + 1);
    items.push(ListItem::new(Line::from(vec![
        Span::styled("      ▶ ALL TASKS", Style::new().fg(ORANGE).bold()),
        Span::styled("  (whole dataset)", Style::new().fg(DIM)),
    ])));
    for (rank, &ti) in filtered.iter().enumerate() {
        let t = &app.tasks[ti];
        let time = t
            .expert_min
            .map(|m| format!("{:>4}m", m as i64))
            .unwrap_or_else(|| "   ?m".into());
        items.push(ListItem::new(Line::from(vec![
            Span::styled(format!("{:>3} ", rank + 1), Style::new().fg(DIM)),
            difficulty_badge(&t.difficulty),
            Span::styled(format!(" {:<28}", truncate(&t.name, 28)), Style::new().fg(SKYBLUE)),
            Span::styled(time, Style::new().fg(DIM)),
        ])));
    }

    let title = if app.filter.is_empty() && !app.filter_mode {
        format!("tasks({})  least → most complex", filtered.len())
    } else {
        format!("tasks({})  /{}", filtered.len(), app.filter)
    };
    let list = List::new(items)
        .block(pane_block(title))
        .highlight_style(selected_style())
        .highlight_symbol("▍");
    let mut state = ListState::default();
    state.select(Some(app.task_sel));
    f.render_stateful_widget(list, left, &mut state);

    draw_task_detail(f, app, right, &filtered);
}

fn draw_task_detail(f: &mut Frame, app: &mut App, area: Rect, filtered: &[usize]) {
    let on_task = app.selected_task().is_some();
    // Prose is pre-wrapped to this width and rendered without the Wrap
    // widget, so the line count - and therefore the scroll clamp - is exact.
    let wrap_w = area.width.saturating_sub(4).max(20) as usize;
    let text = if !on_task {
        dataset_detail(app)
    } else {
        match app.detail_tab {
            DetailTab::Describe => {
                let t = app.selected_task().unwrap().clone();
                task_detail(&t, filtered, app, wrap_w)
            }
            DetailTab::Tests => {
                let files = app.files_for_selected().unwrap().tests.clone();
                files_detail(&files, "no tests/ directory in this task")
            }
            DetailTab::Solution => {
                let files = app.files_for_selected().unwrap().solution.clone();
                files_detail(
                    &files,
                    "no reference solution shipped with this task \
                     (oracle cannot score 1.0 on it)",
                )
            }
            DetailTab::Env => {
                let t = app.selected_task().unwrap().clone();
                let files = app.files_for_selected().unwrap().clone();
                env_detail(&t, &files)
            }
        }
    };

    // Tab bar in the pane title, lazygit-style. Hidden on the ALL TASKS row.
    let mut title_spans: Vec<Span> = Vec::new();
    if on_task {
        for (i, tab) in crate::app::DETAIL_TABS.iter().enumerate() {
            let label = format!(" {}:{} ", i + 1, tab.title());
            title_spans.push(if *tab == app.detail_tab {
                Span::styled(label, Style::new().fg(Color::Black).bg(ORANGE).bold())
            } else {
                Span::styled(label, Style::new().fg(DIM))
            });
            title_spans.push(Span::styled("│", Style::new().fg(STEEL)));
        }
        title_spans.pop();
    } else {
        title_spans.push(Span::styled(
            " describe ",
            Style::new().fg(ORANGE).bold(),
        ));
    }

    // Clamp the scroll so ctrl-d cannot run past the end.
    let inner_h = area.height.saturating_sub(2) as usize;
    let max_scroll = text.lines.len().saturating_sub(inner_h) as u16;
    if app.detail_scroll > max_scroll {
        app.detail_scroll = max_scroll;
    }
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(STEEL))
        .title(Line::from(title_spans));
    if on_task {
        let hint = if max_scroll > 0 {
            format!(
                " ←→ tabs · f browse files · ^d/^u scroll ({}/{}) ",
                app.detail_scroll, max_scroll
            )
        } else {
            " ←→ tabs · f browse files ".to_string()
        };
        block = block.title_bottom(Span::styled(hint, Style::new().fg(DIM)));
    }
    f.render_widget(
        Paragraph::new(text)
            .block(block)
            .scroll((app.detail_scroll, 0)),
        area,
    );
}

/// Render a set of task files as sections with a header per file.
fn files_detail(files: &[(String, String)], empty_msg: &str) -> Text<'static> {
    if files.is_empty() {
        return Text::from(vec![
            Line::default(),
            Line::from(Span::styled(format!("  {empty_msg}"), Style::new().fg(DIM))),
        ]);
    }
    let mut lines = vec![Line::default()];
    for (name, body) in files {
        lines.push(Line::from(vec![
            Span::styled("  ── ", Style::new().fg(STEEL)),
            Span::styled(name.clone(), Style::new().fg(AQUA).bold()),
            Span::styled(
                " ─────────────────────────────────────",
                Style::new().fg(STEEL),
            ),
        ]));
        lines.extend(crate::highlight::highlight(name, body, "  "));
        lines.push(Line::default());
    }
    Text::from(lines)
}

fn env_detail(t: &TaskMeta, files: &crate::data::TaskFiles) -> Text<'static> {
    let label = |s: &str| Span::styled(format!("  {s:<12}"), Style::new().fg(ORANGE).bold());
    let mut lines = vec![
        Line::default(),
        Line::from(vec![
            label("resources"),
            Span::styled(
                format!(
                    "{} cpu, {} MB ram, internet {}",
                    t.cpus.map(|c| c.to_string()).unwrap_or_else(|| "?".into()),
                    t.memory_mb.map(|m| m.to_string()).unwrap_or_else(|| "?".into()),
                    match t.allow_internet {
                        Some(true) => "yes",
                        Some(false) => "no",
                        None => "?",
                    }
                ),
                Style::new().fg(WHITE),
            ),
        ]),
        Line::default(),
        Line::from(Span::styled(
            "  ── files in this task ─────────────────────────",
            Style::new().fg(STEEL),
        )),
    ];
    for (rel, size) in &files.listing {
        lines.push(Line::from(vec![
            Span::styled(
                format!("  {:>8}  ", data::human_size(*size)),
                Style::new().fg(DIM),
            ),
            Span::styled(rel.clone(), Style::new().fg(SKYBLUE)),
        ]));
    }
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        "  press f to browse and read any of these files",
        Style::new().fg(HOTKEY),
    )));
    lines.push(Line::default());
    let env_files = files_detail(&files.environment, "no environment/ files");
    lines.extend(env_files.lines);
    Text::from(lines)
}

fn task_detail(t: &TaskMeta, filtered: &[usize], app: &App, wrap_w: usize) -> Text<'static> {
    let rank = app.task_sel; // 1-based within the visible list
    let label = |s: &str| Span::styled(format!("  {s:<12}"), Style::new().fg(ORANGE).bold());
    let mut lines = vec![
        Line::default(),
        Line::from(Span::styled(
            format!("  {}", t.name),
            Style::new().fg(AQUA).bold(),
        )),
        Line::default(),
        Line::from(vec![
            label("complexity"),
            Span::styled(
                format!("#{rank} of {} ", filtered.len()),
                Style::new().fg(WHITE),
            ),
            difficulty_badge(&t.difficulty),
        ]),
        Line::from(vec![
            label("category"),
            Span::styled(
                if t.category.is_empty() { "-".into() } else { t.category.clone() },
                Style::new().fg(MAGENTA),
            ),
        ]),
        Line::from(vec![
            label("tags"),
            Span::styled(
                if t.tags.is_empty() { "-".into() } else { t.tags.join(", ") },
                Style::new().fg(SKYBLUE),
            ),
        ]),
        Line::from(vec![
            label("est. time"),
            Span::styled(
                format!(
                    "expert {}  junior {}",
                    fmt_min(t.expert_min),
                    fmt_min(t.junior_min)
                ),
                Style::new().fg(WHITE),
            ),
        ]),
        Line::from(vec![
            label("resources"),
            Span::styled(
                format!(
                    "{} cpu, {} MB ram, internet {}",
                    t.cpus.map(|c| c.to_string()).unwrap_or_else(|| "?".into()),
                    t.memory_mb.map(|m| m.to_string()).unwrap_or_else(|| "?".into()),
                    match t.allow_internet {
                        Some(true) => "yes",
                        Some(false) => "no",
                        None => "?",
                    }
                ),
                Style::new().fg(WHITE),
            ),
        ]),
        Line::default(),
    ];
    for l in wrap_text(&t.description, wrap_w) {
        lines.push(Line::from(Span::styled(format!("  {l}"), Style::new().fg(WHITE))));
    }
    if !t.instruction.is_empty() {
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(
            "  ── instruction.md ────────────────────────────",
            Style::new().fg(STEEL),
        )));
        for l in wrap_text(&t.instruction, wrap_w) {
            lines.push(Line::from(Span::styled(
                format!("  {l}"),
                Style::new().fg(DIM),
            )));
        }
    }
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        "  press <enter> to run this task",
        Style::new().fg(HOTKEY).bold(),
    )));
    Text::from(lines)
}

fn dataset_detail(app: &App) -> Text<'static> {
    let (mut easy, mut med, mut hard, mut other) = (0, 0, 0, 0);
    for t in &app.tasks {
        match t.difficulty.as_str() {
            "easy" => easy += 1,
            "medium" => med += 1,
            "hard" => hard += 1,
            _ => other += 1,
        }
    }
    let bar = |n: usize, c: Color| {
        Span::styled("▮".repeat(n.min(60)), Style::new().fg(c))
    };
    let mut lines = vec![
        Line::default(),
        Line::from(Span::styled(
            format!("  {}", app.dataset),
            Style::new().fg(AQUA).bold(),
        )),
        Line::default(),
        Line::from(Span::styled(
            format!("  {} tasks, ranked least → most complex in the sidebar", app.tasks.len()),
            Style::new().fg(WHITE),
        )),
        Line::default(),
        Line::from(vec![
            Span::styled(format!("  easy    {easy:>3}  "), Style::new().fg(GREEN)),
            bar(easy, GREEN),
        ]),
        Line::from(vec![
            Span::styled(format!("  medium  {med:>3}  "), Style::new().fg(YELLOW)),
            bar(med, YELLOW),
        ]),
        Line::from(vec![
            Span::styled(format!("  hard    {hard:>3}  "), Style::new().fg(RED)),
            bar(hard, RED),
        ]),
    ];
    if other > 0 {
        lines.push(Line::from(vec![
            Span::styled(format!("  other   {other:>3}  "), Style::new().fg(MAGENTA)),
            bar(other, MAGENTA),
        ]));
    }
    lines.extend([
        Line::default(),
        Line::from(Span::styled(
            "  press <enter> here to run the WHOLE dataset with one",
            Style::new().fg(WHITE),
        )),
        Line::from(Span::styled(
            "  harness x model pair - a full benchmark run.",
            Style::new().fg(WHITE),
        )),
        Line::default(),
        Line::default(),
        Line::from(vec![
            Span::styled("  press <d>", Style::new().fg(HOTKEY).bold()),
            Span::styled(
                " to run against a different benchmark -",
                Style::new().fg(WHITE),
            ),
        ]),
        Line::from(Span::styled(
            "  humanevalfix, gso, swebench-verified and more.",
            Style::new().fg(WHITE),
        )),
        Line::default(),
        Line::from(Span::styled(
            "  a benchmark score is always harness x model, never a",
            Style::new().fg(DIM),
        )),
        Line::from(Span::styled(
            "  model alone. oracle/nop need no model and cost $0.",
            Style::new().fg(DIM),
        )),
    ]);
    if app.tasks.is_empty() {
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(
            "  no cached tasks found for this benchmark.",
            Style::new().fg(RED).bold(),
        )));
        lines.push(Line::from(Span::styled(
            "  press <d> to pick one - it is downloaded on selection.",
            Style::new().fg(RED),
        )));
    }
    Text::from(lines)
}

// -------------------------------------------------------------------- jobs

fn draw_jobs(f: &mut Frame, app: &mut App, area: Rect) {
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(42), Constraint::Min(30)]).areas(area);

    let items: Vec<ListItem> = app
        .jobs
        .iter()
        .map(|j| {
            let score = j
                .mean
                .map(|m| format!("{m:.2}"))
                .unwrap_or_else(|| "  - ".into());
            ListItem::new(Line::from(vec![
                Span::styled(format!("{:<22}", j.name), Style::new().fg(SKYBLUE)),
                status_span(&j.status),
                Span::styled(
                    format!("  {score}  {}", truncate(&j.agent, 16)),
                    Style::new().fg(WHITE),
                ),
            ]))
        })
        .collect();
    let empty = items.is_empty();
    let list = List::new(items)
        .block(pane_block(format!("jobs({})", app.jobs.len())))
        .highlight_style(selected_style())
        .highlight_symbol("▍");
    let mut state = ListState::default();
    state.select(if empty { None } else { Some(app.job_sel) });
    f.render_stateful_widget(list, left, &mut state);

    let body = if empty {
        "\n  no jobs yet.\n\n  pick a task in the tasks view (tab) and press enter."
            .to_string()
    } else {
        app.report_for(app.job_sel)
    };
    f.render_widget(
        Paragraph::new(body)
            .style(Style::new().fg(WHITE))
            .block(pane_block("report".into()))
            .wrap(Wrap { trim: false }),
        right,
    );
}

// ------------------------------------------------------------------ footer

fn draw_footer(f: &mut Frame, app: &App, area: Rect) {
    let crumb = match app.view {
        View::Tasks => " tasks ",
        View::Jobs => " jobs ",
    };
    let mut spans = vec![
        Span::styled(crumb, Style::new().fg(Color::Black).bg(AQUA).bold()),
        Span::raw(" "),
    ];
    if app.status_at.elapsed().as_secs() < 8 && !app.status.is_empty() {
        spans.push(Span::styled(app.status.clone(), Style::new().fg(YELLOW)));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

// ---------------------------------------------------------------- overlays

fn overlay_area(f: &Frame, w_pct: u16, h: u16) -> Rect {
    let area = f.area();
    let w = area.width * w_pct / 100;
    let h = h.min(area.height.saturating_sub(2));
    Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    }
}

fn draw_picker(
    f: &mut Frame,
    title: &str,
    items: Vec<ListItem>,
    sel: usize,
    hint: &str,
) {
    let h = (items.len() as u16 + 4).min(f.area().height.saturating_sub(4));
    let area = overlay_area(f, 72, h);
    f.render_widget(Clear, area);
    let block = pane_block(title.to_string())
        .border_style(Style::new().fg(AQUA))
        .title_bottom(Span::styled(
            format!(" {hint} "),
            Style::new().fg(DIM),
        ));
    let list = List::new(items)
        .block(block)
        .highlight_style(selected_style())
        .highlight_symbol("▍");
    let mut state = ListState::default();
    state.select(Some(sel));
    f.render_stateful_widget(list, area, &mut state);
}

fn draw_dataset_picker(f: &mut Frame, app: &App) {
    let mut items: Vec<ListItem> = app
        .datasets
        .iter()
        .map(|d| {
            let downloading = app.downloading.as_deref() == Some(d.name.as_str());
            let (status, colour) = if downloading {
                ("downloading…".to_string(), MAGENTA)
            } else if d.is_ready() {
                (d.status(), GREEN)
            } else {
                (format!("{} tasks, fetch", d.tasks), DIM)
            };
            let mark = if d.name == app.dataset { "▸" } else { " " };
            ListItem::new(Line::from(vec![
                Span::styled(mark, Style::new().fg(GREEN).bold()),
                Span::styled(format!("{:<28}", d.name), Style::new().fg(AQUA).bold()),
                Span::styled(format!("{status:<15}"), Style::new().fg(colour)),
                Span::styled(d.what.clone(), Style::new().fg(DIM)),
            ]))
        })
        .collect();
    items.push(ListItem::new(Line::from(Span::styled(
        " custom…                    type any harbor dataset name",
        Style::new().fg(MAGENTA),
    ))));
    let hint = if app.downloading.is_some() {
        "downloading in the background - the UI stays live. ↑↓ enter, esc back"
    } else {
        "enter switches; a benchmark you have not downloaded is fetched first"
    };
    draw_picker(f, "pick a BENCHMARK", items, app.picker_sel, hint);
}

fn draw_harness_picker(f: &mut Frame, app: &App) {
    let mut items: Vec<ListItem> = app
        .harnesses
        .iter()
        .map(|h| {
            let model_note = if h.uses_llm { "" } else { " $0" };
            ListItem::new(Line::from(vec![
                Span::styled(format!(" {:<18}", h.name), Style::new().fg(AQUA).bold()),
                Span::styled(h.summary.clone(), Style::new().fg(DIM)),
                Span::styled(model_note, Style::new().fg(GREEN).bold()),
            ]))
        })
        .collect();
    items.push(ListItem::new(Line::from(Span::styled(
        " custom…            type your own module.path:ClassName",
        Style::new().fg(MAGENTA),
    ))));
    let task = app.pending.task.as_deref().unwrap_or("ALL TASKS");
    draw_picker(
        f,
        &format!("pick a HARNESS for {task}"),
        items,
        app.picker_sel,
        "the harness is the loop, tools and prompts - no brain. ↑↓ enter, esc back",
    );
}

fn draw_model_picker(f: &mut Frame, app: &App) {
    let harness = app
        .pending
        .harness
        .as_ref()
        .map(|h| h.name.clone())
        .unwrap_or_default();
    let visible = app.visible_models();
    let mut items: Vec<ListItem> = visible
        .iter()
        .map(|m| {
            let (mark, color, note) = match data::auth_status(&app.auth, &harness, &m.name) {
                Some(st) if st.ok => ("✓", GREEN, st.label),
                Some(st) => ("✗", RED, st.label),
                None => ("?", DIM, "unknown provider".into()),
            };
            ListItem::new(Line::from(vec![
                Span::styled(format!(" {:<24}", m.name), Style::new().fg(AQUA).bold()),
                Span::styled(format!("{:<10}", m.provider), Style::new().fg(DIM)),
                Span::styled(format!("{mark} {note}"), Style::new().fg(color)),
            ]))
        })
        .collect();
    items.push(ListItem::new(Line::from(Span::styled(
        " custom…                 type any model id harbor accepts",
        Style::new().fg(MAGENTA),
    ))));
    // Unselectable footnotes: why local models are absent from this list.
    let n_hidden = app.ollama.as_ref().map(|o| o.len()).unwrap_or(0) -
        visible.iter().filter(|m| m.provider == "Ollama").count();
    if n_hidden > 0 {
        items.push(ListItem::new(Line::from(Span::styled(
            format!(" ({n_hidden} ollama models hidden - {harness} can't call a local model)"),
            Style::new().fg(DIM),
        ))));
    } else if app.ollama.is_none() {
        items.push(ListItem::new(Line::from(Span::styled(
            " (no ollama daemon detected at localhost:11434)",
            Style::new().fg(DIM),
        ))));
    } else if app.ollama.as_ref().is_some_and(|o| o.is_empty()) {
        items.push(ListItem::new(Line::from(Span::styled(
            " (ollama daemon running, but no models downloaded)",
            Style::new().fg(DIM),
        ))));
    }
    draw_picker(
        f,
        &format!("pick the MODEL that {harness} will call"),
        items,
        app.picker_sel,
        "✓ = usable now (key, login, or local). ↑↓ enter, esc back",
    );
}

fn draw_text_input(f: &mut Frame, title: &str, hint: &str, input: &str) {
    let area = overlay_area(f, 60, 5);
    f.render_widget(Clear, area);
    let text = Text::from(vec![
        Line::from(vec![
            Span::styled("  > ", Style::new().fg(ORANGE).bold()),
            Span::styled(input.to_string(), Style::new().fg(WHITE).bold()),
            Span::styled("█", Style::new().fg(AQUA)),
        ]),
        Line::from(Span::styled(format!("  {hint}"), Style::new().fg(DIM))),
    ]);
    f.render_widget(
        Paragraph::new(text).block(
            pane_block(title.to_string())
                .border_style(Style::new().fg(AQUA))
                .title_bottom(Span::styled(" enter confirm, esc back ", Style::new().fg(DIM))),
        ),
        area,
    );
}

fn draw_confirm(f: &mut Frame, app: &App) {
    let Some(spec) = app.run_spec() else { return };
    let label = |s: &str| Span::styled(format!("  {s:<10}"), Style::new().fg(ORANGE).bold());
    let harness = app.pending.harness.as_ref().unwrap();

    let mut lines = vec![
        Line::default(),
        Line::from(vec![
            label("HARNESS"),
            Span::styled(spec.harness.clone(), Style::new().fg(AQUA).bold()),
            Span::styled(format!("  {}", harness.summary), Style::new().fg(DIM)),
        ]),
        Line::from(vec![
            label("MODEL"),
            match &spec.model {
                Some(m) => Span::styled(m.clone(), Style::new().fg(AQUA).bold()),
                None => Span::styled(
                    "(none - this harness calls no model)",
                    Style::new().fg(GREEN),
                ),
            },
        ]),
        Line::from(vec![
            label("TASK"),
            Span::styled(
                spec.task.clone().unwrap_or_else(|| "ALL TASKS (whole dataset)".into()),
                Style::new().fg(WHITE),
            ),
        ]),
        Line::from(vec![
            label("DATASET"),
            Span::styled(spec.dataset.clone(), Style::new().fg(WHITE)),
        ]),
        Line::from(vec![
            label("PARALLEL"),
            Span::styled("◀ ", Style::new().fg(HOTKEY)),
            Span::styled(
                format!("{}", spec.n_concurrent),
                Style::new().fg(AQUA).bold(),
            ),
            Span::styled(" ▶", Style::new().fg(HOTKEY)),
            Span::styled(
                format!(
                    "  (choices: {})",
                    CONCURRENCY_STEPS.map(|n| n.to_string()).join(" ")
                ),
                Style::new().fg(DIM),
            ),
        ]),
        Line::from(vec![
            label("COST"),
            if spec.model.is_some() {
                Span::styled(
                    "real LLM calls - this spends API credits",
                    Style::new().fg(YELLOW).bold(),
                )
            } else {
                Span::styled("$0.00 - no LLM calls", Style::new().fg(GREEN))
            },
        ]),
        Line::default(),
    ];

    match &app.checks {
        None => lines.push(Line::from(Span::styled(
            "  … running preflight checks (docker, harbor, keys)",
            Style::new().fg(DIM),
        ))),
        Some(checks) => {
            for c in checks {
                let (mark, color) =
                    if c.ok { ("ok  ", GREEN) } else { ("FAIL", RED) };
                lines.push(Line::from(vec![
                    Span::styled(format!("  {mark} "), Style::new().fg(color).bold()),
                    Span::styled(format!("{:<18}", c.label), Style::new().fg(WHITE)),
                    Span::styled(c.detail.clone(), Style::new().fg(DIM)),
                ]));
            }
            if checks.iter().any(|c| !c.ok) {
                lines.push(Line::from(Span::styled(
                    "  some checks failed - the run will probably not work",
                    Style::new().fg(RED).bold(),
                )));
            }
        }
    }

    lines.push(Line::default());
    let argv = data::harbor_argv(&spec, &app.jobs_dir, "<timestamp>");
    for l in wrap_text(&argv.join(" "), 72) {
        lines.push(Line::from(Span::styled(
            format!("  {l}"),
            Style::new().fg(STEEL),
        )));
    }
    lines.push(Line::default());
    lines.push(Line::from(vec![
        Span::styled("  <enter>", Style::new().fg(HOTKEY).bold()),
        Span::styled(" run it   ", Style::new().fg(WHITE)),
        Span::styled("<esc>", Style::new().fg(HOTKEY).bold()),
        Span::styled(" go back   ", Style::new().fg(WHITE)),
        Span::styled("◀▶", Style::new().fg(HOTKEY).bold()),
        Span::styled(" parallelism", Style::new().fg(WHITE)),
    ]));

    let area = overlay_area(f, 78, lines.len() as u16 + 2);
    f.render_widget(Clear, area);
    f.render_widget(
        Paragraph::new(Text::from(lines)).block(
            pane_block("confirm run".into()).border_style(Style::new().fg(ORANGE)),
        ),
        area,
    );
}

fn draw_log(f: &mut Frame, app: &mut App) {
    let area = overlay_area(f, 92, f.area().height.saturating_sub(4));
    let inner_h = area.height.saturating_sub(2) as usize;
    let Some(path) = app.log_target.clone() else { return };
    let all = data::read_log_tail(&path, 2000);
    let max_scroll = all.len().saturating_sub(inner_h);
    if app.log_follow || app.log_scroll > max_scroll {
        app.log_scroll = max_scroll;
    }
    let visible: Vec<Line> = all
        .iter()
        .skip(app.log_scroll)
        .take(inner_h)
        .map(|l| Line::from(Span::styled(l.clone(), Style::new().fg(WHITE))))
        .collect();
    f.render_widget(Clear, area);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let follow = if app.log_follow { "following" } else { "paused (f to follow)" };
    f.render_widget(
        Paragraph::new(Text::from(visible)).block(
            pane_block(format!("log {name}"))
                .border_style(Style::new().fg(AQUA))
                .title_bottom(Span::styled(
                    format!(" ↑↓ scroll, {follow}, esc close "),
                    Style::new().fg(DIM),
                )),
        ),
        area,
    );
}

fn draw_help(f: &mut Frame) {
    let row = |k: &str, d: &str| {
        Line::from(vec![
            Span::styled(format!("   {k:<12}"), Style::new().fg(HOTKEY).bold()),
            Span::styled(d.to_string(), Style::new().fg(WHITE)),
        ])
    };
    let section = |s: &str| {
        Line::from(Span::styled(format!("  {s}"), Style::new().fg(ORANGE).bold()))
    };
    let lines = vec![
        Line::default(),
        section("everywhere"),
        row("tab", "switch tasks ⇄ jobs"),
        row("?", "this help"),
        row("q / esc", "quit (running jobs keep running)"),
        Line::default(),
        section("tasks view"),
        row("↑↓ / jk", "move (list is ranked least → most complex)"),
        row("/", "filter by name, tag, category, difficulty"),
        row("enter", "run the selected task (picks harness + model)"),
        row("←→ / [ ]", "detail tabs: describe, tests, solution, env"),
        row("1-4", "jump straight to a detail tab"),
        row("f", "browse every file in the task, full screen"),
        row("d", "switch benchmark (humanevalfix, gso, ...); fetches if needed"),
        row("^d / ^u", "scroll the detail pane"),
        row("g / G", "jump to top / bottom"),
        Line::default(),
        section("jobs view"),
        row("enter / l", "tail the job's live log"),
        row("v", "start harbor view + open it in your browser"),
        row("R", "refresh the job list now"),
        Line::default(),
        section("run wizard"),
        row("enter", "choose / confirm"),
        row("esc", "one step back"),
        row("◀▶", "adjust parallelism on the confirm screen"),
    ];
    let area = overlay_area(f, 64, lines.len() as u16 + 2);
    f.render_widget(Clear, area);
    f.render_widget(
        Paragraph::new(Text::from(lines))
            .block(pane_block("help".into()).border_style(Style::new().fg(AQUA))),
        area,
    );
}

// ----------------------------------------------------------------- helpers

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let cut: String = s.chars().take(n.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

fn fmt_min(m: Option<f64>) -> String {
    match m {
        Some(m) if m >= 60.0 => format!("{:.0}h{:02.0}m", (m / 60.0).floor(), m % 60.0),
        Some(m) => format!("{m:.0}m"),
        None => "?".into(),
    }
}

fn wrap_text(s: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for para in s.split('\n') {
        let mut line = String::new();
        for word in para.split_whitespace() {
            if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        out.push(line);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}
