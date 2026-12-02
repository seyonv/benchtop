//! All rendering. The look borrows from k9s: orange logo and titles, sky-blue
//! borders, aqua selection bar, colored badges, hotkey table in the header.

use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap,
};
use ratatui::Frame;

use crate::app::{App, DetailTab, Focus, Overlay, Source, VfRow, View, CONCURRENCY_STEPS};
use crate::data::{self, JobStatus, TaskMeta};
use crate::vf;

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
/// For the prose you are actually here to read - the task description and
/// instruction.md. Brighter than WHITE, and a long way from the DIM these
/// used to be rendered in.
pub const BRIGHT: Color = Color::Rgb(0xf5, 0xf5, 0xf5);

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
    match (app.source, app.view) {
        (Source::Verifiers, _) => draw_vf_body(f, app, body),
        (_, View::Tasks) => draw_tasks(f, app, body),
        (_, View::Jobs) => draw_jobs(f, app, body),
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
        Overlay::Hub | Overlay::HubSearch => draw_hub(f, app),
        Overlay::Consent => draw_consent(f, app),
    }
}

// ------------------------------------------------------------- file browser

fn draw_files(f: &mut Frame, app: &mut App) {
    let task_name = match app.files_owner() {
        Some((name, _)) => name,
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
                Span::styled(vf::clean(rel), Style::new().fg(SKYBLUE)),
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
        format!(
            " ↑↓ pick file · PgUp/PgDn scroll ({}/{max_scroll}) · esc close ",
            app.file_scroll
        )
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
    let source = |s: Source, name: &str| {
        if app.source == s {
            Span::styled(format!(" {name} "), Style::new().fg(Color::Black).bg(ORANGE).bold())
        } else {
            Span::styled(format!(" {name} "), Style::new().fg(DIM))
        }
    };
    let info_lines = vec![
        Line::from(vec![
            label("Source:"),
            source(Source::Harbor, "HARBOR"),
            Span::styled("|", Style::new().fg(STEEL)),
            source(Source::Verifiers, "VERIFIERS"),
        ]),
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
    let key_lines: Vec<Line> = match (app.source, app.view) {
        (Source::Verifiers, _) => vec![
            hint("d", "browse the hub"),
            hint("i", "list this environment's tasks"),
            hint("f", "focus · enter opens a row's file"),
            hint("←→ / 1-4", "anatomy · task · files · command"),
            hint("s", "back to harbor · ? help"),
        ],
        (_, View::Tasks) => vec![
            hint("enter", "run this task"),
            hint("f", if app.focus == Focus::Detail {
                "back to the task list"
            } else {
                "read the detail pane"
            }),
            hint("←→ / 1 2", "describe · files"),
            hint("/", "filter tasks"),
            hint("d", "change benchmark"),
            hint("tab", "jobs view · ? help"),
        ],
        (_, View::Jobs) => vec![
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
        Layout::horizontal([Constraint::Percentage(50), Constraint::Min(30)]).areas(area);

    let filtered = app.filtered_tasks();
    // Room for the summary after the "     " gutter, inside the border.
    let desc_w = left.width.saturating_sub(9).max(16) as usize;
    let mut items: Vec<ListItem> = Vec::with_capacity(filtered.len() + 1);
    items.push(ListItem::new(vec![
        Line::from(vec![
            Span::styled("      ▶ ALL TASKS", Style::new().fg(ORANGE).bold()),
            Span::styled("  (whole dataset)", Style::new().fg(DIM)),
        ]),
        Line::default(),
    ]));
    for (rank, &ti) in filtered.iter().enumerate() {
        let t = &app.tasks[ti];
        let time = t
            .expert_min
            .map(|m| format!("{:>4}m", m as i64))
            .unwrap_or_else(|| "   ?m".into());
        let mut rows = vec![Line::from(vec![
            Span::styled(format!("{:>3} ", rank + 1), Style::new().fg(DIM)),
            difficulty_badge(&t.difficulty),
            Span::styled(format!(" {:<28}", truncate(&t.name, 28)), Style::new().fg(SKYBLUE)),
            Span::styled(time, Style::new().fg(DIM)),
        ])];
        // The whole point of the column: on humanevalfix the name is
        // "python-115" and this is the only thing that identifies the task.
        // Three lines, not two: a worked example is wider than a sentence and
        // reads as nothing at all when it is cut mid-argument.
        for l in wrap_clamped(&t.summary, desc_w, 3) {
            rows.push(Line::from(Span::styled(
                format!("     {l}"),
                Style::new().fg(WHITE),
            )));
        }
        rows.push(Line::default());
        items.push(ListItem::new(rows));
    }

    let title = if app.filter.is_empty() && !app.filter_mode {
        format!("tasks({})  least → most complex", filtered.len())
    } else {
        format!("tasks({})  /{}", filtered.len(), app.filter)
    };
    let list = List::new(items)
        .block(pane_block(title).border_style(Style::new().fg(
            if app.focus == Focus::List { AQUA } else { STEEL },
        )))
        .highlight_style(selected_style())
        .highlight_symbol("▍");
    let mut state = ListState::default();
    state.select(Some(app.task_sel));
    f.render_stateful_widget(list, left, &mut state);

    draw_task_detail(f, app, right, &filtered);
}

fn draw_task_detail(f: &mut Frame, app: &mut App, area: Rect, filtered: &[usize]) {
    let on_task = app.selected_task().is_some();
    let focused = app.focus == Focus::Detail;
    let border = if focused { AQUA } else { STEEL };

    // Tab bar in the pane title, lazygit-style. Hidden on the ALL TASKS row.
    let title_spans = if on_task {
        tab_bar(app)
    } else {
        vec![Span::styled(" describe ", Style::new().fg(ORANGE).bold())]
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(border))
        .title(Line::from(title_spans));

    if on_task && app.detail_tab == DetailTab::Files {
        return draw_files_tab(f, app, area, block);
    }

    // Prose is pre-wrapped to this width and rendered without the Wrap
    // widget, so the line count - and therefore the scroll clamp - is exact.
    let wrap_w = area.width.saturating_sub(4).max(20) as usize;
    let text = if on_task {
        let t = app.selected_task().unwrap().clone();
        task_detail(&t, filtered, app, wrap_w)
    } else {
        dataset_detail(app)
    };

    // Clamp the scroll so G / ^d cannot run past the end.
    let inner_h = area.height.saturating_sub(2) as usize;
    let max_scroll = text.lines.len().saturating_sub(inner_h) as u16;
    if app.detail_scroll > max_scroll {
        app.detail_scroll = max_scroll;
    }
    let mut block = block;
    if on_task {
        block = block.title_bottom(Span::styled(
            scroll_hint(focused, app.detail_scroll, max_scroll, "↑↓ scroll"),
            Style::new().fg(if focused { HOTKEY } else { DIM }),
        ));
    }
    f.render_widget(
        Paragraph::new(text).block(block).scroll((app.detail_scroll, 0)),
        area,
    );
}

fn tab_bar(app: &App) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    for (i, tab) in app.detail_tabs().iter().enumerate() {
        let label = format!(" {}:{} ", i + 1, tab.title());
        spans.push(if *tab == app.detail_tab {
            Span::styled(label, Style::new().fg(Color::Black).bg(ORANGE).bold())
        } else {
            Span::styled(label, Style::new().fg(DIM))
        });
        spans.push(Span::styled("│", Style::new().fg(STEEL)));
    }
    spans.pop();
    spans
}

/// The bottom-title hint. Says what the pane can do right now, so `f` reads as
/// the thing that unlocks the arrow keys rather than a mystery.
fn scroll_hint(focused: bool, at: u16, max: u16, verb: &str) -> String {
    if !focused {
        return " press f to read this pane ".to_string();
    }
    if max > 0 {
        format!(" {verb} ({at}/{max}) · PgUp/PgDn · g/G · esc unfocus ")
    } else {
        format!(" {verb} · esc unfocus ")
    }
}

/// Files tab: every file in the task on the left, the selected one
/// syntax-highlighted on the right, inside a single border.
fn draw_files_tab(f: &mut Frame, app: &mut App, area: Rect, block: Block<'static>) {
    let listing = match app.files_for_selected() {
        Some(files) => files.listing.clone(),
        None => return,
    };
    let focused = app.focus == Focus::Detail;
    let (rel, content) = app
        .browsed_file()
        .unwrap_or_else(|| ("(no files)".into(), String::new()));
    let lines = crate::highlight::highlight(&rel, &content, " ");

    let inner_h = area.height.saturating_sub(2) as usize;
    let max_scroll = lines.len().saturating_sub(inner_h) as u16;
    if app.file_scroll > max_scroll {
        app.file_scroll = max_scroll;
    }
    let block = block.title_bottom(Span::styled(
        scroll_hint(focused, app.file_scroll, max_scroll, "↑↓ file · PgDn body"),
        Style::new().fg(if focused { HOTKEY } else { DIM }),
    ));
    let inner = block.inner(area);
    f.render_widget(block, area);

    // The body is what you came to read, so the name column takes only what
    // it needs and never more than two fifths of the pane. Sizes are left to
    // the fullscreen browser - here they would cost a file name's worth of
    // columns to say something nobody is browsing for.
    let longest = listing.iter().map(|(rel, _)| rel.chars().count()).max().unwrap_or(18);
    let name_w = (longest + 2).clamp(18, (inner.width * 2 / 5).max(18) as usize) as u16;

    let items: Vec<ListItem> = listing
        .iter()
        .map(|(rel, _)| {
            ListItem::new(Line::from(Span::styled(
                format!(" {}", truncate_left(&vf::clean(rel), name_w as usize - 3)),
                Style::new().fg(SKYBLUE),
            )))
        })
        .collect();
    let [left, right] =
        Layout::horizontal([Constraint::Length(name_w), Constraint::Min(10)]).areas(inner);
    let list = List::new(items)
        .block(Block::new().borders(Borders::RIGHT).border_style(Style::new().fg(STEEL)))
        .highlight_style(if focused {
            selected_style()
        } else {
            Style::new().fg(AQUA).add_modifier(Modifier::BOLD)
        });
    let mut state = ListState::default();
    state.select((!listing.is_empty()).then_some(app.file_sel));
    f.render_stateful_widget(list, left, &mut state);

    f.render_widget(
        Paragraph::new(Text::from(lines)).scroll((app.file_scroll, 0)),
        right,
    );
}

/// A section rule: `── title ─────────`, padded to the pane width.
fn rule(title: &str, width: usize) -> Line<'static> {
    let dashes = width.saturating_sub(title.chars().count() + 6);
    Line::from(vec![
        Span::styled("  ── ", Style::new().fg(STEEL)),
        Span::styled(title.to_string(), Style::new().fg(AQUA).bold()),
        Span::styled(format!(" {}", "─".repeat(dashes)), Style::new().fg(STEEL)),
    ])
}

/// Prose, wrapped - except for lines that are really code, which keep their
/// own shape. humanevalfix embeds a whole Python function in instruction.md
/// and wrapping it destroys the indentation that makes it readable.
fn prose_lines(body: &str, wrap_w: usize, color: Color) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    for raw in body.split('\n') {
        let code_ish = raw.starts_with([' ', '\t'])
            || ["def ", "class ", "import ", "from ", "assert ", "return ", "@"]
                .iter()
                .any(|k| raw.trim_start().starts_with(k) && raw.trim_end().len() < wrap_w * 2);
        if code_ish {
            out.push(Line::from(Span::styled(
                format!("  {}", raw.trim_end()),
                Style::new().fg(color),
            )));
            continue;
        }
        for l in wrap_text(raw, wrap_w) {
            out.push(Line::from(Span::styled(
                format!("  {l}"),
                Style::new().fg(color),
            )));
        }
    }
    out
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
    ];

    // The description and instruction.md lead: they are what you are reading
    // the pane for. Metadata is below them, not above.
    if !t.description.is_empty() {
        lines.extend(prose_lines(&t.description, wrap_w, BRIGHT));
        lines.push(Line::default());
    }
    if !t.instruction.is_empty() {
        lines.push(rule("instruction.md", wrap_w));
        lines.extend(prose_lines(&t.instruction, wrap_w, BRIGHT));
        lines.push(Line::default());
    }
    if t.description.is_empty() && t.instruction.is_empty() {
        lines.push(Line::from(Span::styled(
            "  this task ships no description and no instruction.md",
            Style::new().fg(DIM),
        )));
        lines.push(Line::default());
    }

    lines.push(rule("details", wrap_w));
    lines.extend([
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
        Line::from(vec![
            Span::styled("  press <enter>", Style::new().fg(HOTKEY).bold()),
            Span::styled(" to run this task   ", Style::new().fg(WHITE)),
            Span::styled("<2>", Style::new().fg(HOTKEY).bold()),
            Span::styled(" to read its files", Style::new().fg(WHITE)),
        ]),
    ]);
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
    let crumb = match (app.source, app.view) {
        (Source::Verifiers, _) => " verifiers ",
        (_, View::Tasks) => " tasks ",
        (_, View::Jobs) => " jobs ",
    };
    let mut spans = vec![
        Span::styled(crumb, Style::new().fg(Color::Black).bg(AQUA).bold()),
        Span::raw(" "),
    ];
    if app.status_at.elapsed().as_secs() < 8 && !app.status.is_empty() {
        spans.push(Span::styled(app.status.clone(), Style::new().fg(YELLOW)));
    } else if app.source == Source::Verifiers {
        spans.push(Span::styled(
            "↑↓ move  1-4 tabs  f focus  F files  i tasks  / filter  d hub  s harbor  ? help",
            Style::new().fg(DIM),
        ));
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

// --------------------------------------------------------------- verifiers

fn draw_vf_body(f: &mut Frame, app: &mut App, area: Rect) {
    if app.vf_env.is_none() {
        f.render_widget(
            Paragraph::new("\n  no environment open.\n\n  press d to browse the verifiers hub.")
                .style(Style::new().fg(WHITE))
                .block(pane_block("verifiers".into())),
            area,
        );
        return;
    }
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(40), Constraint::Min(30)]).areas(area);
    draw_vf_list(f, app, left);
    draw_vf_detail(f, app, right);
}

fn draw_vf_list(f: &mut Frame, app: &App, area: Rect) {
    let Some(env) = &app.vf_env else { return };
    let rows = app.vf_rows();
    let width = area.width.saturating_sub(4) as usize;
    let items: Vec<ListItem> = rows
        .iter()
        .map(|row| match row {
            VfRow::Env => ListItem::new(Line::from(vec![
                Span::styled("▶ THE ENVIRONMENT", Style::new().fg(ORANGE).bold()),
                Span::styled(format!("  {}", env.id), Style::new().fg(DIM)),
            ])),
            VfRow::Hint => {
                let mut lines = Vec::new();
                if let Some(err) = &env.tasks.error {
                    for l in wrap_text(err, width.max(10)) {
                        lines.push(Line::from(Span::styled(l, Style::new().fg(RED))));
                    }
                }
                lines.push(Line::from(Span::styled(app.vf_hint(), Style::new().fg(HOTKEY))));
                ListItem::new(lines)
            }
            VfRow::Task(i) => {
                let t = &env.tasks.tasks[*i];
                ListItem::new(Line::from(vec![
                    Span::styled(format!("{:>4}  ", t.idx), Style::new().fg(DIM)),
                    Span::styled(
                        truncate(&t.summary, width.saturating_sub(6)),
                        Style::new().fg(SKYBLUE),
                    ),
                ]))
            }
            VfRow::Truncated => {
                ListItem::new(Line::from(Span::styled("first 200 shown", Style::new().fg(DIM))))
            }
        })
        .collect();
    let n_tasks = rows.iter().filter(|r| matches!(r, VfRow::Task(_))).count();
    let mut title = format!("tasks({n_tasks})");
    if app.filter_mode || !app.filter.is_empty() {
        title.push_str(&format!("  /{}", app.filter));
    }
    if let Some(what) = env.loading {
        title.push_str(&format!("  {what}…"));
    }
    let list = List::new(items)
        .block(pane_block(title).border_style(Style::new().fg(
            if app.focus == Focus::List { AQUA } else { STEEL },
        )))
        .highlight_style(selected_style())
        .highlight_symbol("▍");
    let mut state = ListState::default();
    state.select(Some(app.task_sel));
    f.render_stateful_widget(list, area, &mut state);
}

fn draw_vf_detail(f: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::Detail;
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(if focused { AQUA } else { STEEL }))
        .title(Line::from(tab_bar(app)));
    let pulling = app.vf_env.as_ref().and_then(|e| e.loading) == Some("pulling");
    if app.detail_tab == DetailTab::Files && !pulling {
        return draw_files_tab(f, app, area, block);
    }
    let wrap_w = area.width.saturating_sub(4).max(20) as usize;
    let text = if pulling {
        let id = app.vf_env.as_ref().map(|e| e.id.clone()).unwrap_or_default();
        Text::from(vec![
            Line::default(),
            Line::from(Span::styled(
                format!("  pulling {id} and reading its anatomy ..."),
                Style::new().fg(DIM),
            )),
        ])
    } else {
        match app.detail_tab {
            DetailTab::Task => vf_task_text(app, wrap_w),
            DetailTab::Command => command_text(app, wrap_w),
            _ => anatomy_text(app, wrap_w),
        }
    };
    let inner_h = area.height.saturating_sub(2) as usize;
    let max_scroll = text.lines.len().saturating_sub(inner_h) as u16;
    if app.detail_scroll > max_scroll {
        app.detail_scroll = max_scroll;
    }
    let verb = if app.detail_tab == DetailTab::Anatomy {
        "↑↓ rows, then README · enter open file"
    } else {
        "↑↓ scroll"
    };
    let block = block.title_bottom(Span::styled(
        scroll_hint(focused, app.detail_scroll, max_scroll, verb),
        Style::new().fg(if focused { HOTKEY } else { DIM }),
    ));
    f.render_widget(Paragraph::new(text).block(block).scroll((app.detail_scroll, 0)), area);
}

/// The anatomy header, one line per row (file:line on the right), anything
/// skipped, then the README. The row under the cursor is highlighted while the
/// pane has focus.
fn anatomy_text(app: &App, wrap_w: usize) -> Text<'static> {
    let Some(env) = &app.vf_env else { return Text::default() };
    let a = &env.anatomy;
    let mut header = vec![
        Span::styled("  ANATOMY  ", Style::new().fg(ORANGE).bold()),
        Span::styled(app.vf_slug().unwrap_or_default(), Style::new().fg(AQUA).bold()),
        Span::styled(
            if a.generation_v1 { "   v1 API" } else { "   old API" },
            Style::new().fg(if a.generation_v1 { GREEN } else { DIM }),
        ),
    ];
    if let Some(req) = &a.verifiers_req {
        header.push(Span::styled(format!("   needs {req}"), Style::new().fg(DIM)));
    }
    let mut lines = vec![Line::default(), Line::from(header), Line::default()];
    let cursor = (app.focus == Focus::Detail).then_some(app.anatomy_sel);
    for (i, row) in a.rows.iter().enumerate() {
        let detail = if row.detail.is_empty() { String::new() } else { format!(" ({})", row.detail) };
        let left = format!("  {:<8} {}{detail}", row.kind, row.name);
        let right = format!("{}:{}", row.file, row.line);
        let pad = (wrap_w + 1)
            .saturating_sub(left.chars().count() + right.chars().count())
            .max(2);
        let line = if cursor == Some(i) {
            Line::from(Span::styled(
                format!("{left}{}{right}", " ".repeat(pad)),
                selected_style(),
            ))
        } else {
            Line::from(vec![
                Span::styled(left, Style::new().fg(WHITE)),
                Span::styled(format!("{}{right}", " ".repeat(pad)), Style::new().fg(SKYBLUE)),
            ])
        };
        lines.push(line);
    }
    if !a.skipped.is_empty() {
        lines.push(Line::from(Span::styled(
            format!("  skipped: {}", a.skipped.join(", ")),
            Style::new().fg(DIM),
        )));
    }
    lines.push(Line::default());
    lines.push(rule("README.md", wrap_w));
    if env.readme.trim().is_empty() {
        lines.push(Line::from(Span::styled(
            "  this environment ships no README.md",
            Style::new().fg(DIM),
        )));
    } else {
        lines.extend(prose_lines(&env.readme, wrap_w, BRIGHT));
    }
    Text::from(lines)
}

/// The selected task's key, prompt and data; on any other row, how many tasks
/// there are and how to get them.
fn vf_task_text(app: &App, wrap_w: usize) -> Text<'static> {
    let Some(env) = &app.vf_env else { return Text::default() };
    let label = |s: &str| Span::styled(format!("  {s:<6}"), Style::new().fg(ORANGE).bold());
    let mut lines = vec![Line::default()];
    let Some(t) = app.selected_vf_task() else {
        let n = env.tasks.tasks.len();
        let count = if n == 0 {
            "no tasks listed yet".to_string()
        } else if env.tasks.truncated {
            format!("{n} tasks (first 200 shown)")
        } else {
            format!("{n} tasks")
        };
        lines.push(Line::from(Span::styled(format!("  {count}"), Style::new().fg(WHITE))));
        if n == 0 {
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                format!("  {}", app.vf_hint()),
                Style::new().fg(HOTKEY),
            )));
        }
        return Text::from(lines);
    };
    lines.push(Line::from(vec![label("key"), Span::styled(t.key.clone(), Style::new().fg(AQUA))]));
    lines.push(Line::from(vec![
        label("idx"),
        Span::styled(t.idx.to_string(), Style::new().fg(WHITE)),
    ]));
    lines.push(Line::default());
    if let Some(system) = &t.system_prompt {
        lines.push(rule("SYSTEM", wrap_w));
        lines.extend(prose_lines(system, wrap_w, BRIGHT));
        lines.push(Line::default());
    }
    lines.push(rule("PROMPT", wrap_w));
    lines.extend(prose_lines(&t.prompt, wrap_w, BRIGHT));
    lines.push(Line::default());
    lines.push(rule("DATA", wrap_w));
    lines.extend(crate::highlight::highlight("data.json", &t.data_pretty, "  "));
    Text::from(lines)
}

/// What a person could type for this environment, each under what it does.
/// Commands are cut at the pane edge rather than at spaces, so a long task key
/// is shown whole.
fn command_text(app: &App, wrap_w: usize) -> Text<'static> {
    let Some(env) = &app.vf_env else { return Text::default() };
    let key = app.selected_vf_task().map(|t| t.key.as_str());
    let mut lines = vec![Line::default()];
    let cmds =
        vf::commands_for(&env.id, &env.anatomy.version, env.anatomy.generation_v1, key, &env.ran);
    for (what, cmd) in cmds {
        lines.push(Line::from(Span::styled(format!("  {what}"), Style::new().fg(DIM))));
        let chars: Vec<char> = format!("$ {cmd}").chars().collect();
        for part in chars.chunks(wrap_w) {
            lines.push(Line::from(Span::styled(
                format!("  {}", part.iter().collect::<String>()),
                Style::new().fg(WHITE).bold(),
            )));
        }
        lines.push(Line::default());
    }
    Text::from(lines)
}

fn draw_consent(f: &mut Frame, app: &App) {
    let slug = app.vf_slug().unwrap_or_default();
    let area = overlay_area(f, 80, 9);
    let wrap_w = area.width.saturating_sub(6).max(10) as usize;
    let mut lines = vec![Line::default()];
    for para in [
        "Installing runs this environment's Python code on this Mac.".to_string(),
        format!(
            "You can read all of it first:  tbrun vf anatomy {slug}   or the files tab in tbrun start."
        ),
    ] {
        for l in wrap_text(&para, wrap_w) {
            lines.push(Line::from(Span::styled(format!("  {l}"), Style::new().fg(WHITE))));
        }
    }
    lines.push(Line::default());
    lines.push(Line::from(Span::styled("  i/y install   esc cancel", Style::new().fg(HOTKEY).bold())));
    let area = overlay_area(f, 80, lines.len() as u16 + 2);
    f.render_widget(Clear, area);
    f.render_widget(
        Paragraph::new(Text::from(lines))
            .block(pane_block(format!("install {slug}")).border_style(Style::new().fg(ORANGE))),
        area,
    );
}

fn hub_title(app: &App) -> String {
    let sort = vf::SORTS.get(app.hub_query.sort).copied().unwrap_or(vf::SORTS[0]);
    let scope = if app.hub_query.v1_only { "v1 only" } else { "all" };
    format!(
        "VERIFIERS · hub · {} environments · sort: {sort} · {scope}",
        app.hub.total
    )
}

fn hub_row(e: &vf::HubEnv, width: usize) -> ListItem<'static> {
    let (gen, gen_color) = match e.generation {
        vf::Generation::V1 => ("v1", GREEN),
        vf::Generation::Legacy => ("legacy", DIM),
    };
    let flags: Vec<&str> = [(e.pulled, "pulled"), (e.installed, "installed")]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, name)| *name)
        .collect();
    ListItem::new(vec![
        Line::from(vec![
            Span::styled(format!("★{:>3} ", e.stars), Style::new().fg(YELLOW)),
            Span::styled(format!("{:<40}", truncate(&e.id, 40)), Style::new().fg(AQUA).bold()),
            Span::styled(format!(" v{:<8} ", truncate(&e.version, 8)), Style::new().fg(WHITE)),
            Span::styled(format!("{gen:<6} "), Style::new().fg(gen_color)),
            Span::styled(flags.join(" · "), Style::new().fg(MAGENTA)),
        ]),
        Line::from(Span::styled(
            format!("     {}", truncate(&e.description, width.saturating_sub(6))),
            Style::new().fg(DIM),
        )),
    ])
}

fn draw_hub(f: &mut Frame, app: &App) {
    let area = overlay_area(f, 92, f.area().height.saturating_sub(4));
    f.render_widget(Clear, area);
    let block = pane_block(hub_title(app))
        .border_style(Style::new().fg(AQUA))
        .title_bottom(Span::styled(
            " / search  o sort  g v1 only  enter open  esc close ",
            Style::new().fg(DIM),
        ));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let [list_area, status_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);

    if app.tbrun_py.is_none() {
        f.render_widget(
            Paragraph::new(Span::styled(
                "  tbrun.py not found - verifiers browsing needs it",
                Style::new().fg(RED).bold(),
            )),
            list_area,
        );
        return;
    }

    let width = list_area.width as usize;
    let items: Vec<ListItem> = app.hub.environments.iter().map(|e| hub_row(e, width)).collect();
    let empty = items.is_empty();
    let list = List::new(items)
        .highlight_style(selected_style())
        .highlight_symbol("▍");
    let mut state = ListState::default();
    state.select((!empty).then_some(app.hub_sel));
    f.render_stateful_widget(list, list_area, &mut state);

    let status = if app.overlay == Overlay::HubSearch {
        Line::from(vec![
            Span::styled("  / ", Style::new().fg(ORANGE).bold()),
            Span::styled(app.input.clone(), Style::new().fg(WHITE).bold()),
            Span::styled("█", Style::new().fg(AQUA)),
            Span::styled("   enter search, esc cancel", Style::new().fg(DIM)),
        ])
    } else if let Some(err) = &app.hub.error {
        Line::from(Span::styled(format!("  {err}"), Style::new().fg(RED)))
    } else {
        let mut parts = Vec::new();
        if !app.hub_query.search.is_empty() {
            parts.push(format!("search: {}", app.hub_query.search));
        }
        parts.push(format!("{} of {} shown", app.hub.environments.len(), app.hub.total));
        if app.hub_loading {
            parts.push("loading…".to_string());
        }
        if let Some(age) = app.hub.cached_age_s {
            parts.push(format!("cached {}m ago", age / 60));
        }
        Line::from(Span::styled(format!("  {}", parts.join(" · ")), Style::new().fg(DIM)))
    };
    f.render_widget(Paragraph::new(status), status_area);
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
        row("s", "switch source: harbor ⇄ verifiers"),
        row("?", "this help"),
        row("q / esc", "quit (running jobs keep running)"),
        Line::default(),
        section("tasks view"),
        row("↑↓ / jk", "move (list is ranked least → most complex)"),
        row("/", "filter by name, tag, category, difficulty"),
        row("enter", "run the selected task (picks harness + model)"),
        row("←→ / 1 2", "detail tabs: describe, files"),
        row("d", "switch benchmark (humanevalfix, gso, ...); fetches if needed"),
        Line::default(),
        section("reading a task"),
        row("f", "focus the detail pane - then ↑↓ drive it, esc gives them back"),
        row("↑↓ / jk", "scroll the description · pick a file on the files tab"),
        row("PgUp/PgDn", "scroll the file body"),
        row("g / G", "top / bottom"),
        row("F", "read the selected file full screen"),
        row("^d / ^u", "scroll the detail pane without focusing it"),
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
        Line::default(),
        section("verifiers hub"),
        row("d", "browse the hub of verifiers environments"),
        row("/ o g", "search · change the sort · v1 environments only"),
        row("enter", "open the selected environment"),
        Line::default(),
        section("verifiers environment"),
        row("1-4", "anatomy · task · files · command"),
        row("f then enter", "open an anatomy row's file at its line"),
        row("i", "list the tasks (asks before installing)"),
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

/// Truncate a path from the left, so the file name survives and the directory
/// is what gets sacrificed: `environment/workspace/x.py` -> `…space/x.py`.
fn truncate_left(s: &str, n: usize) -> String {
    let len = s.chars().count();
    if len <= n {
        return s.to_string();
    }
    let skip = len + 1 - n;
    format!("…{}", s.chars().skip(skip).collect::<String>())
}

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

/// Wrap to `width`, keep at most `max_lines`, and mark a truncation with an
/// ellipsis so a cut-off summary never reads as a complete one.
fn wrap_clamped(s: &str, width: usize, max_lines: usize) -> Vec<String> {
    let s = s.trim();
    if s.is_empty() {
        return Vec::new();
    }
    let mut lines = wrap_text(s, width);
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            let keep = width.saturating_sub(1);
            while last.chars().count() > keep {
                last.pop();
            }
            last.push('…');
        }
    }
    lines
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

// -------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Focus;
    use crate::data::TaskMeta;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::path::PathBuf;

    #[test]
    fn wrap_clamped_marks_a_summary_it_had_to_cut() {
        let long = "def max_fill(grid, capacity) — please fix the function so that \
                    every one of the test cases in the suite passes cleanly";
        let got = wrap_clamped(long, 20, 2);
        assert_eq!(got.len(), 2);
        assert!(got[0].starts_with("def max_fill"), "{got:?}");
        assert!(got[1].ends_with('…'), "a cut summary must say so: {got:?}");
        assert!(got.iter().all(|l| l.chars().count() <= 20), "{got:?}");
        // Short input is left alone, and empty input takes no rows at all.
        assert_eq!(wrap_clamped("short", 20, 2), vec!["short"]);
        assert!(wrap_clamped("   ", 20, 2).is_empty());
    }

    /// A task dir on disk, so the files tab has something real to list.
    fn task_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tbtui-ui-test-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::write(dir.join("instruction.md"), "Fix the thing.\n").unwrap();
        std::fs::write(dir.join("task.toml"), "version = \"1.0\"\n").unwrap();
        std::fs::write(dir.join("tests/test.sh"), "#!/bin/bash\npytest -q\n").unwrap();
        dir
    }

    fn task(name: &str, summary: &str, dir: PathBuf) -> TaskMeta {
        TaskMeta {
            name: name.into(),
            description: "A short description of the task.".into(),
            summary: summary.into(),
            difficulty: "easy".into(),
            category: "debugging".into(),
            tags: vec!["coding".into()],
            expert_min: Some(5.0),
            junior_min: Some(120.0),
            cpus: Some(1),
            memory_mb: Some(2048),
            allow_internet: Some(true),
            instruction: "Please fix the function so the tests pass.".into(),
            dir,
        }
    }

    fn render(app: &mut App, w: u16, h: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal.draw(|f| draw(f, app)).unwrap();
        let buf = terminal.backend().buffer().clone();
        let width = buf.area.width as usize;
        buf.content
            .chunks(width)
            .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn app_with_task(tag: &str, summary: &str) -> App {
        let mut app = App::new("test".into(), std::env::temp_dir().join("tbtui-jobs"), None);
        app.tasks = vec![task("python-115", summary, task_dir(tag))];
        app.task_sel = 1;
        app
    }

    #[test]
    fn the_task_list_shows_the_summary_not_just_the_id() {
        // The whole complaint: "python-115" alone tells you nothing.
        let mut app = app_with_task("list", "def max_fill(grid, capacity) — fix it");
        let screen = render(&mut app, 120, 30);
        assert!(screen.contains("python-115"), "{screen}");
        assert!(screen.contains("def max_fill(grid, capacity)"), "{screen}");
    }

    #[test]
    fn describe_puts_the_prose_above_the_metadata() {
        let mut app = app_with_task("describe", "s");
        let screen = render(&mut app, 120, 40);
        let instruction = screen.find("instruction.md").expect("instruction rule");
        let details = screen.find("── details").expect("details rule");
        let complexity = screen.find("complexity").expect("complexity row");
        assert!(instruction < details, "instruction.md must come first");
        assert!(details < complexity, "metadata belongs under the details rule");
        assert!(screen.contains("Please fix the function so the tests pass."), "{screen}");
    }

    #[test]
    fn the_files_tab_lists_every_file_and_shows_the_selected_one() {
        let mut app = app_with_task("files", "s");
        app.detail_tab = DetailTab::Files;
        app.focus = Focus::Detail;
        let screen = render(&mut app, 120, 30);
        for f in ["instruction.md", "task.toml", "tests/test.sh"] {
            assert!(screen.contains(f), "{f} missing from the listing:\n{screen}");
        }
        // instruction.md sorts first, so its body is what the right pane shows.
        assert!(screen.contains("Fix the thing."), "{screen}");
    }

    #[test]
    fn focusing_the_detail_pane_changes_what_the_hint_offers() {
        let mut app = app_with_task("focus", "s");
        assert!(render(&mut app, 120, 30).contains("press f to read this pane"));
        app.focus = Focus::Detail;
        assert!(render(&mut app, 120, 30).contains("esc unfocus"));
    }

    fn hub_app() -> App {
        let mut app = app_with_task("hub", "s");
        app.switch_source(crate::app::Source::Verifiers);
        app.hub = crate::vf::parse_hub(include_str!("../../testdata/vf/hub.json")).unwrap();
        app
    }

    #[test]
    fn the_hub_shows_its_title_rows_and_header_switch() {
        let mut app = hub_app();
        app.tbrun_py = Some(PathBuf::from("/x/tbrun.py"));
        app.hub.cached_age_s = Some(180);
        let screen = render(&mut app, 120, 40);
        assert!(
            screen.contains("VERIFIERS · hub · 1968 environments · sort: stars · all"),
            "{screen}"
        );
        assert!(screen.contains("hud/hud-text-2048"), "{screen}");
        assert!(screen.contains("Text-based 2048 game"), "{screen}");
        assert!(screen.contains("legacy"), "{screen}");
        assert!(screen.contains("cached 3m ago"), "{screen}");
        assert!(screen.contains("HARBOR | VERIFIERS"), "{screen}");
        assert!(screen.contains("/ search  o sort  g v1 only  enter open  esc close"), "{screen}");
    }

    #[test]
    fn the_hub_error_is_its_last_line_and_a_missing_tbrun_py_is_said() {
        let mut app = hub_app();
        app.tbrun_py = Some(PathBuf::from("/x/tbrun.py"));
        app.hub.error = Some("prime: command not found".into());
        let screen = render(&mut app, 120, 40);
        assert!(screen.contains("prime: command not found"), "{screen}");
        app.tbrun_py = None;
        let screen = render(&mut app, 120, 40);
        assert!(
            screen.contains("tbrun.py not found - verifiers browsing needs it"),
            "{screen}"
        );
        // A tiny terminal must not panic.
        app.tbrun_py = Some(PathBuf::from("/x/tbrun.py"));
        render(&mut app, 30, 10);
    }

    fn testdata(p: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../testdata/vf").join(p)
    }

    fn env_app(with_tasks: bool) -> App {
        let mut app = hub_app();
        app.overlay = Overlay::None;
        app.vf_env = Some(crate::app::VfEnv {
            id: "seyon/mini-env".into(),
            anatomy: vf::parse_anatomy(include_str!("../../testdata/vf/anatomy.json")).unwrap(),
            src: testdata("v1env"),
            readme: "# Mini env\n\nAdds small numbers.".into(),
            tasks: if with_tasks {
                vf::parse_tasks(include_str!("../../testdata/vf/tasks.json")).unwrap()
            } else {
                vf::VfTasks::default()
            },
            loading: None,
            ran: vec!["tbrun vf anatomy seyon/mini-env@0.2.0 --json".into()],
        });
        app
    }

    #[test]
    fn the_anatomy_tab_shows_the_header_rows_and_readme() {
        let mut app = env_app(false);
        let screen = render(&mut app, 140, 40);
        assert!(
            screen.contains("ANATOMY  seyon/mini-env@0.2.0   v1 API   needs verifiers>=0.3.1"),
            "{screen}"
        );
        assert!(screen.contains("reward   correct (weight 0.75)"), "{screen}");
        assert!(screen.contains("mini_env/taskset.py:15"), "{screen}");
        assert!(screen.contains("Adds small numbers."), "{screen}");
        assert!(screen.contains("THE ENVIRONMENT"), "{screen}");
        assert!(screen.contains("i  list this environment's tasks (installs it)"), "{screen}");
        assert!(screen.contains("1:anatomy"), "{screen}");
        assert!(screen.contains("4:command"), "{screen}");
    }

    #[test]
    fn an_environment_with_zero_anatomy_rows_renders_the_readme_only() {
        let mut app = env_app(false);
        app.vf_env.as_mut().unwrap().anatomy.rows.clear();
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("ANATOMY"), "{screen}");
        assert!(screen.contains("Adds small numbers."), "{screen}");
    }

    #[test]
    fn the_task_tab_shows_the_prompt_and_data_and_the_list_its_rows() {
        let mut app = env_app(true);
        app.task_sel = 2;
        app.detail_tab = DetailTab::Task;
        let screen = render(&mut app, 140, 40);
        assert!(screen.contains("   1  sum-1"), "{screen}");
        assert!(screen.contains("PROMPT"), "{screen}");
        assert!(screen.contains("What is 1+1?"), "{screen}");
        assert!(screen.contains("\"answer\""), "{screen}");
        assert!(screen.contains("k1"), "{screen}");
        app.task_sel = 0;
        let screen = render(&mut app, 140, 40);
        assert!(screen.contains("3 tasks"), "{screen}");
    }

    #[test]
    fn the_command_tab_lists_described_commands() {
        let mut app = env_app(true);
        app.task_sel = 1;
        app.detail_tab = DetailTab::Command;
        let screen = render(&mut app, 140, 40);
        assert!(screen.contains("download the source"), "{screen}");
        assert!(screen.contains("$ prime env pull seyon/mini-env"), "{screen}");
        assert!(screen.contains("$ vf-run mini-env --select.keys k0 -m MODEL"), "{screen}");
        assert!(screen.contains("$ tbrun vf anatomy seyon/mini-env@0.2.0 --json"), "{screen}");
    }

    #[test]
    fn a_hostile_file_name_is_shown_without_its_escape_sequence() {
        let mut app = env_app(false);
        app.source = crate::app::Source::Verifiers;
        app.detail_tab = DetailTab::Files;
        let dir = std::env::temp_dir().join(format!("tbtui-ui-vf-name-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("evil\u{1b}]0;x\u{7}.py"), "").unwrap();
        app.vf_env.as_mut().unwrap().src = dir.clone();
        let screen = render(&mut app, 140, 40);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(screen.contains("evil]0;x.py"), "{screen}");
        assert!(!screen.contains('\u{1b}'));
    }

    #[test]
    fn the_footer_and_consent_overlay_in_verifiers() {
        let mut app = env_app(false);
        let screen = render(&mut app, 140, 40);
        assert!(
            screen.contains("↑↓ move  1-4 tabs  f focus  F files  i tasks  / filter  d hub  s harbor  ? help"),
            "{screen}"
        );
        app.overlay = Overlay::Consent;
        let screen = render(&mut app, 140, 40);
        assert!(
            screen.contains("Installing runs this environment's Python code on this Mac."),
            "{screen}"
        );
        assert!(screen.contains("tbrun vf anatomy seyon/mini-env@0.2.0"), "{screen}");
        assert!(screen.contains("i/y install   esc cancel"), "{screen}");
    }

    #[test]
    fn a_tasks_error_shows_in_the_list_pane() {
        let mut app = env_app(false);
        app.vf_env.as_mut().unwrap().tasks.error = Some("uv: command not found".into());
        let screen = render(&mut app, 140, 40);
        assert!(screen.contains("uv: command not found"), "{screen}");
    }

    #[test]
    fn a_30_column_terminal_does_not_panic() {
        let mut app = env_app(true);
        app.tbrun_py = Some(PathBuf::from("/x/tbrun.py"));
        app.overlay = Overlay::Hub;
        render(&mut app, 30, 10);
        app.overlay = Overlay::None;
        for tab in [DetailTab::Anatomy, DetailTab::Task, DetailTab::Command, DetailTab::Files] {
            app.detail_tab = tab;
            for sel in [0, 1] {
                app.task_sel = sel;
                render(&mut app, 30, 10);
            }
        }
        app.overlay = Overlay::Consent;
        render(&mut app, 30, 10);
    }
}

#[cfg(test)]
mod live_tests {
    use super::tests_support::*;

    /// Eyeball the real thing: `cargo test live_ -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs a cached dataset on this machine"]
    fn live_humanevalfix_task_list() {
        print_live("humanevalfix");
    }

    #[test]
    #[ignore = "needs a cached dataset on this machine"]
    fn live_terminal_bench_task_list() {
        print_live("terminal-bench/terminal-bench-2-1");
    }
}

#[cfg(test)]
mod tests_support {
    use super::*;
    use crate::app::{DetailTab, Focus};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    pub fn print_live(dataset: &str) {
        let mut app = App::new(dataset.into(), std::env::temp_dir().join("tbtui-jobs"), None);
        assert!(!app.tasks.is_empty(), "{dataset} is not cached");
        app.task_sel = 1;
        for (label, tab, focus) in [
            ("describe", DetailTab::Describe, Focus::List),
            ("files", DetailTab::Files, Focus::Detail),
        ] {
            app.detail_tab = tab;
            app.focus = focus;
            let mut terminal = Terminal::new(TestBackend::new(140, 44)).unwrap();
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            let buf = terminal.backend().buffer().clone();
            let w = buf.area.width as usize;
            println!("\n===== {dataset} / {label} =====");
            for row in buf.content.chunks(w) {
                println!("{}", row.iter().map(|c| c.symbol()).collect::<String>());
            }
        }
    }
}
