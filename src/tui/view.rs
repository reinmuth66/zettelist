use crate::notes::NoteKind;
use crate::queue::Job;
use crate::review::{Decision, Proposal};
use crate::sources::{FetchState, Field, SourceRow};
use crate::tui::app::{App, MessageKind, WriteField, WriteForm};
use crate::tui::keys::Screen;
use crate::tui::text::{slash_date, truncate};
use chrono::Utc;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

pub fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }

    let has_write = app.write_form().is_some();
    let has_promote = app.promote_title().is_some();
    let has_confirm = app.confirm_delete_count().is_some();
    let has_reason = app.review_reason().is_some();
    let has_source_edit = app.source_edit().is_some();
    let has_confirm_merge = app.confirm_merge_counts().is_some();
    let has_confirm_discard = app.confirm_discard();
    let has_msg = app.message().is_some() || app.is_saving() || app.is_promoting();
    let mut constraints = vec![
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
    ];
    if has_write {
        constraints.push(Constraint::Length(4));
    }
    if has_promote {
        constraints.push(Constraint::Length(3));
    }
    if has_confirm {
        constraints.push(Constraint::Length(1));
    }
    if has_reason {
        constraints.push(Constraint::Length(1));
    }
    if has_source_edit {
        constraints.push(Constraint::Length(1));
    }
    if has_confirm_merge {
        constraints.push(Constraint::Length(1));
    }
    if has_confirm_discard {
        constraints.push(Constraint::Length(1));
    }
    if has_msg {
        constraints.push(Constraint::Length(1));
    }

    let chunks = Layout::vertical(constraints).split(area);
    let header_area = chunks[0];
    let divider_area = chunks[1];
    let main_area = chunks[2];

    draw_header(frame, app, header_area);
    let split_x = has_two_columns(app, main_area).then(|| split_two_columns(divider_area).1.x);
    draw_horizontal_divider(frame, divider_area, split_x);

    match app.screen() {
        Screen::Inbox => draw_inbox(frame, app, main_area),
        Screen::Review => draw_review(frame, app, main_area),
        Screen::Failed => draw_failed(frame, app, main_area),
    }

    let mut idx = 3;
    if has_write {
        draw_write_form(frame, app, chunks[idx]);
        idx += 1;
    }
    if has_promote {
        draw_promote_title(frame, app, chunks[idx]);
        idx += 1;
    }
    if let Some(count) = app.confirm_delete_count() {
        let p = Paragraph::new(format!("Delete {count} note(s)? [y/N]"))
            .style(Style::default().fg(app.settings().theme.error));
        frame.render_widget(p, chunks[idx]);
        idx += 1;
    }
    if has_reason {
        draw_review_reason(frame, app, chunks[idx]);
        idx += 1;
    }
    if has_source_edit {
        draw_source_edit(frame, app, chunks[idx]);
        idx += 1;
    }
    if let Some((adopted, rejected)) = app.confirm_merge_counts() {
        let p = Paragraph::new(format!(
            "Merge {adopted} adopted, drop {rejected} rejected into main? [y/N]"
        ))
        .style(Style::default().fg(app.settings().theme.error));
        frame.render_widget(p, chunks[idx]);
        idx += 1;
    }
    if has_confirm_discard {
        let p = Paragraph::new("Discard this failed job? [y/N]")
            .style(Style::default().fg(app.settings().theme.error));
        frame.render_widget(p, chunks[idx]);
        idx += 1;
    }
    if app.is_saving() || app.is_promoting() {
        let theme = &app.settings().theme;
        let mut status = Vec::new();
        if app.is_saving() {
            status.push("Saving...");
        }
        if app.is_promoting() {
            status.push("Promoting...");
        }
        let mut text = status.join(" | ");
        if app.is_quit_pending() {
            let suffix = if app.is_saving() && !app.is_promoting() {
                " (quitting after the save)"
            } else if app.is_promoting() && !app.is_saving() {
                " (quitting after the promotion)"
            } else {
                " (quitting when done)"
            };
            text.push_str(suffix);
        }
        let mut spans = vec![Span::styled(text, Style::default().fg(theme.dim))];
        if let Some(msg) = app.message() {
            let style = match app.message_kind() {
                Some(MessageKind::Error) => Style::default().fg(theme.error),
                _ => Style::default(),
            };
            spans.push(Span::styled(format!(" | {msg}"), style));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), chunks[idx]);
    } else if has_msg {
        if let Some(msg) = app.message() {
            let style = match app.message_kind() {
                Some(MessageKind::Error) => Style::default().fg(app.settings().theme.error),
                _ => Style::default(),
            };
            let p = Paragraph::new(msg).style(style);
            frame.render_widget(p, chunks[idx]);
        }
    }

    if app.hub_picker().is_some() {
        draw_hub_picker(frame, app, area);
    }
    if app.source_field_picker().is_some() {
        draw_source_field_picker(frame, app, area);
    }
    if app.show_help() {
        draw_help(frame, app, area);
    }
}

fn draw_header(frame: &mut Frame, app: &App, area: Rect) {
    let style = Style::default().fg(app.settings().theme.header);
    if app.screen() == Screen::Review {
        let (links, hubs, sources) = app.review_counts();
        let left = format!(
            "review {}  (links {} / hub {} / source {})",
            app.proposals().len(),
            links,
            hubs,
            sources
        );
        let text = if let Some(Proposal::Link { similarity, .. }) = app.current_proposal() {
            let right = format!("(similarity {:.2})", similarity);
            let total_w = area.width as usize;
            let lw = left.width();
            let rw = right.width();
            if lw + 1 + rw <= total_w {
                let pad = " ".repeat(total_w - lw - rw);
                format!("{left}{pad}{right}")
            } else {
                truncate(&format!("{left} {right}"), total_w)
            }
        } else {
            left
        };
        frame.render_widget(Paragraph::new(text).style(style), area);
        return;
    }
    let now = Utc::now();
    let mut parts = vec![format!("inbox {}", app.inbox().len())];
    let old = app.old_count(now);
    if old > 0 {
        parts.push(format!("30+ days {old}"));
    }
    let review = app.review_count();
    if review > 0 {
        parts.push(format!("review {review}"));
    }
    let failed = app.failed_count();
    if failed > 0 {
        parts.push(format!("failed {failed}"));
    }
    frame.render_widget(Paragraph::new(parts.join(" · ")).style(style), area);
}

fn has_two_columns(app: &App, area: Rect) -> bool {
    if area.width < 80 {
        return false;
    }
    match app.screen() {
        Screen::Inbox | Screen::Failed => true,
        Screen::Review => matches!(
            app.current_proposal(),
            Some(Proposal::Link { .. } | Proposal::Hub { .. })
        ),
    }
}

fn split_two_columns(area: Rect) -> (Rect, Rect, Rect) {
    let cols = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .split(area);
    (cols[0], cols[1], cols[2])
}

fn draw_horizontal_divider(frame: &mut Frame, area: Rect, split_x: Option<u16>) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let w = area.width as usize;
    let rel_split = split_x
        .and_then(|x| x.checked_sub(area.x))
        .map(|x| x as usize)
        .filter(|&x| x < w);
    let line: String = (0..w)
        .map(|i| if Some(i) == rel_split { '┬' } else { '─' })
        .collect();
    frame.render_widget(Paragraph::new(line), area);
}

fn draw_vertical_divider(frame: &mut Frame, area: Rect) {
    frame.render_widget(Block::default().borders(Borders::LEFT), area);
}

fn draw_inbox(frame: &mut Frame, app: &App, area: Rect) {
    if area.width < 80 {
        draw_inbox_list(frame, app, area);
    } else {
        let (left, div, right) = split_two_columns(area);
        draw_inbox_list(frame, app, left);
        draw_vertical_divider(frame, div);
        draw_inbox_detail(frame, app, right);
    }
}

fn draw_inbox_list(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.settings().theme;

    if app.inbox().is_empty() {
        let empty = Paragraph::new("Inbox is empty").style(Style::default().fg(theme.dim));
        frame.render_widget(empty, area);
        return;
    }

    let inner_w = area.width as usize;
    let now = Utc::now();

    let items: Vec<ListItem> = app
        .inbox()
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let is_cur = idx == app.cursor();
            let is_sel = app.is_selected(item);
            let is_old = item.is_old(now);
            let is_sim = app.is_similar_to_cursor(item);

            let sel_str = if is_sel { "[x] " } else { "[ ] " };
            let date_str = slash_date(&item.slug);
            let kind_str = match item.kind {
                NoteKind::Fleeting => "F",
                NoteKind::Literature => "L",
                NoteKind::Permanent => "P",
            };
            let old_str = if is_old { " 30+" } else { "" };

            // 選択箱・日付・種類・末尾印の幅を差し引いて本文 1 行目の表示幅を決める
            let prefix_w = sel_str.width() + date_str.width() + 1 + kind_str.width() + 1;
            let suffix_w = old_str.width();
            let body_w = inner_w.saturating_sub(prefix_w + suffix_w);

            let first_line = item.body.lines().next().unwrap_or("");
            let body_disp = truncate(first_line, body_w);

            let body_style = if is_cur {
                Style::default().fg(theme.cursor).add_modifier(Modifier::BOLD)
            } else if is_sim {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };

            let mut spans = vec![
                Span::styled(
                    sel_str,
                    if is_sel {
                        Style::default().fg(theme.selected)
                    } else {
                        Style::default()
                    },
                ),
                Span::styled(date_str, Style::default().fg(theme.dim)),
                Span::raw(" "),
                Span::styled(kind_str, Style::default().fg(theme.dim)),
                Span::raw(" "),
                Span::styled(body_disp, body_style),
            ];
            if is_old {
                spans.push(Span::styled(old_str, Style::default().fg(theme.old)));
            }

            ListItem::new(Line::from(spans))
        })
        .collect();

    let list = List::new(items);
    let mut state = ListState::default();
    state.select(Some(app.cursor()));
    frame.render_stateful_widget(list, area, &mut state);
}

fn draw_inbox_detail(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.settings().theme;

    let Some(item) = app.current_item() else {
        return;
    };

    let mut lines: Vec<Line> = item.body.lines().map(|l| Line::from(l.to_string())).collect();
    if lines.is_empty() {
        lines.push(Line::from(""));
    }

    if item.kind == NoteKind::Literature {
        let src = item
            .source_slug
            .as_deref()
            .or(item.source_id.as_deref())
            .unwrap_or("(unknown)");
        let loc = item.locator.as_deref().unwrap_or("");
        let source_line = if loc.is_empty() {
            format!("source {src}")
        } else {
            format!("source {src}  {loc}")
        };
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(source_line, Style::default().fg(theme.dim))));
    }

    let similar = app.current_similar_permanent();
    if !similar.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled("similar", Style::default().fg(theme.dim))));
        for near in similar {
            let title = near.title.as_deref().unwrap_or(&near.slug);
            lines.push(Line::from(format!("{title}({:.2})", near.similarity)));
        }
    }

    let inner_w = area.width;
    let inner_h = area.height;
    let detail = Paragraph::new(lines).wrap(Wrap { trim: false });
    let total_lines = detail.line_count(inner_w).min(u16::MAX as usize) as u16;
    let max_scroll = total_lines.saturating_sub(inner_h);
    app.clamp_detail_scroll(max_scroll);

    let detail = detail.scroll((app.detail_scroll(), 0));
    frame.render_widget(detail, area);
}

fn draw_review(frame: &mut Frame, app: &App, area: Rect) {
    let Some(prop) = app.current_proposal() else {
        let text = if app.is_review_loading() {
            "Loading..."
        } else {
            "No proposals"
        };
        draw_placeholder(frame, app, area, text);
        return;
    };

    let (decision_area, body_area) = if app.current_decision().is_some() && area.height > 1 {
        let split = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).split(area);
        (Some(split[0]), split[1])
    } else {
        (None, area)
    };

    if let (Some(d_area), Some(dec)) = (decision_area, app.current_decision()) {
        let theme = &app.settings().theme;
        let (label, color) = match dec {
            Decision::Adopt { reason: None } => ("● adopted".to_string(), theme.adopted),
            Decision::Adopt { reason: Some(r) } => (format!("● adopted (reason: {r})"), theme.adopted),
            Decision::Reject => ("× rejected".to_string(), theme.rejected),
        };
        frame.render_widget(
            Paragraph::new(label).style(Style::default().fg(color).add_modifier(Modifier::BOLD)),
            d_area,
        );
    }

    match prop {
        Proposal::Source { row, changed } => {
            render_review_source(frame, app, row, *changed, body_area);
        }
        Proposal::Link { from, to, .. } => {
            if body_area.width < 80 {
                render_review_note(frame, app, from, "New note", body_area);
            } else {
                let (left, div, right) = split_two_columns(body_area);
                render_review_note(frame, app, from, "New note", left);
                draw_vertical_divider(frame, div);
                render_review_note(frame, app, to, "Candidate", right);
            }
        }
        Proposal::Hub { hub, note } => {
            if body_area.width < 80 {
                render_review_note(frame, app, note, "New note", body_area);
            } else {
                let (left, div, right) = split_two_columns(body_area);
                render_review_note(frame, app, note, "New note", left);
                draw_vertical_divider(frame, div);
                render_review_hub(frame, app, hub, right);
            }
        }
    }
}

fn render_review_source(frame: &mut Frame, app: &App, row: &SourceRow, changed: bool, area: Rect) {
    let theme = &app.settings().theme;
    let dim = Style::default().fg(theme.dim);
    let mut lines = vec![
        Line::from(vec![
            Span::styled("Source  ", dim),
            Span::styled(
                row.id.clone(),
                Style::default().fg(theme.header).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("  input   ", dim),
            Span::raw(row.input.clone()),
        ]),
    ];

    if !changed {
        let (label, style) = match app.source_fetch_state(&row.id) {
            FetchState::Fetching => ("fetching", dim),
            FetchState::Failed => ("fetch failed", Style::default().fg(theme.error)),
            FetchState::NotFetched => ("not fetched", dim),
        };
        lines.push(Line::from(Span::styled(format!("  {label}"), style)));
    } else {
        let prov = row.provenance();
        let format_origin = |key: &str| -> Option<String> {
            let raw = prov.get(key)?;
            Some(match raw.strip_suffix('*') {
                Some(base) => format!("({base} *)"),
                None => format!("({raw})"),
            })
        };
        let year_str = row.year.map(|y| y.to_string()).unwrap_or_default();
        let fields = [
            ("title", row.title.as_str()),
            ("author", row.author.as_deref().unwrap_or("")),
            ("year", year_str.as_str()),
            ("slug", row.slug.as_str()),
        ];
        for (name, val) in fields {
            let mut spans = vec![
                Span::styled(format!("  {name:<6}  "), dim),
                Span::raw(val.to_string()),
            ];
            if let Some(origin) = format_origin(name) {
                spans.push(Span::styled(format!("  {origin}"), dim));
            }
            lines.push(Line::from(spans));
        }
    }

    let p = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .scroll((app.detail_scroll(), 0));
    frame.render_widget(p, area);
}

fn source_field_name(field: Field) -> &'static str {
    match field {
        Field::Title => "title",
        Field::Author => "author",
        Field::Year => "year",
        Field::Slug => "slug",
        Field::Input => "input",
    }
}

fn draw_source_edit(frame: &mut Frame, app: &App, area: Rect) {
    let Some(edit) = app.source_edit() else {
        return;
    };
    let theme = &app.settings().theme;
    let label = format!("{}: ", source_field_name(edit.field));
    let label_w = label.width() as u16;
    let field_w = area.width.saturating_sub(label_w);
    let (text, col) = edit.input.view(field_w);
    let line = Line::from(vec![
        Span::styled(
            label,
            Style::default().fg(theme.cursor).add_modifier(Modifier::BOLD),
        ),
        Span::raw(text),
    ]);
    frame.render_widget(Paragraph::new(line), area);
    if area.width > 0 {
        let cx = (area.x + label_w + col).min(area.x + area.width.saturating_sub(1));
        frame.set_cursor_position((cx, area.y));
    }
}

fn draw_source_field_picker(frame: &mut Frame, app: &App, area: Rect) {
    let Some(picker) = app.source_field_picker() else {
        return;
    };
    let theme = &app.settings().theme;
    let w = area.width.min(30);
    let h = area.height.min((picker.fields.len() as u16 + 2).clamp(4, 14));
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    let popup = Rect::new(x, y, w, h);

    frame.render_widget(Clear, popup);
    let block = Block::bordered().title(" Edit a field ");
    let items: Vec<ListItem> = picker
        .fields
        .iter()
        .enumerate()
        .map(|(i, field)| {
            let is_cur = i == picker.cursor;
            let prefix = if is_cur { "> " } else { "  " };
            let style = if is_cur {
                Style::default().fg(theme.cursor).add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(Span::styled(
                format!("{prefix}{}", source_field_name(*field)),
                style,
            )))
        })
        .collect();
    let list = List::new(items).block(block);
    let mut state = ListState::default();
    state.select(Some(picker.cursor));
    frame.render_stateful_widget(list, popup, &mut state);
}

fn render_review_note(frame: &mut Frame, app: &App, slug: &str, heading: &str, area: Rect) {
    let theme = &app.settings().theme;
    let mut lines = vec![Line::from(Span::styled(
        heading.to_string(),
        Style::default().fg(theme.dim),
    ))];
    if let Some(note) = app.review_note(slug) {
        if let Some(t) = &note.title {
            lines.push(Line::from(Span::styled(
                t.clone(),
                Style::default().fg(theme.header).add_modifier(Modifier::BOLD),
            )));
            lines.push(Line::from(""));
        }
        for l in note.body.lines() {
            lines.push(Line::from(l.to_string()));
        }
    } else {
        lines.push(Line::from(Span::styled(
            slug.to_string(),
            Style::default().fg(theme.dim),
        )));
    }
    let p = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .scroll((app.detail_scroll(), 0));
    frame.render_widget(p, area);
}

fn render_review_hub(frame: &mut Frame, app: &App, hub_slug: &str, area: Rect) {
    let theme = &app.settings().theme;
    let mut lines = vec![Line::from(Span::styled(
        "Hub",
        Style::default().fg(theme.dim),
    ))];
    if let Some(title) = app.hub_title(hub_slug) {
        lines.push(Line::from(Span::styled(
            title.to_string(),
            Style::default().fg(theme.header).add_modifier(Modifier::BOLD),
        )));
    }
    lines.push(Line::from(Span::styled(
        hub_slug.to_string(),
        Style::default().fg(theme.dim),
    )));
    let p = Paragraph::new(lines).wrap(Wrap { trim: false });
    frame.render_widget(p, area);
}

fn draw_review_reason(frame: &mut Frame, app: &App, area: Rect) {
    let Some(input) = app.review_reason() else {
        return;
    };
    let theme = &app.settings().theme;
    let label = "reason: ";
    let label_w = label.width() as u16;
    let field_w = area.width.saturating_sub(label_w);
    let (text, col) = input.view(field_w);
    let line = Line::from(vec![
        Span::styled(
            label,
            Style::default().fg(theme.cursor).add_modifier(Modifier::BOLD),
        ),
        Span::raw(text),
    ]);
    frame.render_widget(Paragraph::new(line), area);
    if area.width > 0 {
        let cx = (area.x + label_w + col).min(area.x + area.width.saturating_sub(1));
        frame.set_cursor_position((cx, area.y));
    }
}

fn draw_hub_picker(frame: &mut Frame, app: &App, area: Rect) {
    let Some(picker) = app.hub_picker() else {
        return;
    };
    let theme = &app.settings().theme;
    let w = area.width.min(50);
    let h = area.height.min((picker.hubs.len() as u16 + 2).clamp(4, 14));
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    let popup = Rect::new(x, y, w, h);

    frame.render_widget(Clear, popup);
    let block = Block::bordered().title(" Choose a hub ");
    if picker.hubs.is_empty() {
        let p = Paragraph::new("No other hubs")
            .style(Style::default().fg(theme.dim))
            .block(block);
        frame.render_widget(p, popup);
        return;
    }

    let items: Vec<ListItem> = picker
        .hubs
        .iter()
        .enumerate()
        .map(|(i, hub)| {
            let is_cur = i == picker.cursor;
            let prefix = if is_cur { "> " } else { "  " };
            let style = if is_cur {
                Style::default().fg(theme.cursor).add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(Span::styled(
                format!("{prefix}{} ({})", hub.title, hub.slug),
                style,
            )))
        })
        .collect();
    let list = List::new(items).block(block);
    let mut state = ListState::default();
    state.select(Some(picker.cursor));
    frame.render_stateful_widget(list, popup, &mut state);
}

fn draw_placeholder(frame: &mut Frame, app: &App, area: Rect, label: &str) {
    let p = Paragraph::new(label).style(Style::default().fg(app.settings().theme.dim));
    frame.render_widget(p, area);
}

fn draw_write_form(frame: &mut Frame, app: &App, area: Rect) {
    let Some(form) = app.write_form() else {
        return;
    };
    if area.width == 0 || area.height == 0 {
        return;
    }
    let theme = &app.settings().theme;
    draw_horizontal_divider(frame, Rect::new(area.x, area.y, area.width, 1), None);

    if area.height < 2 {
        return;
    }

    let label_style = |focused: bool| {
        if focused {
            Style::default().fg(theme.cursor).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.dim)
        }
    };
    let sep_style = Style::default().fg(theme.dim);

    let prefix_w = 9u16; // "note   │ " / "source │ "
    let body_w = area.width.saturating_sub(prefix_w);
    let (body_text, body_col) = form.body.view(body_w);
    let body_line = Line::from(vec![
        Span::styled("note  ", label_style(form.focus == WriteField::Body)),
        Span::styled(" │ ", sep_style),
        Span::raw(body_text),
    ]);
    let row1 = Rect::new(area.x, area.y + 1, area.width, 1);
    frame.render_widget(Paragraph::new(body_line), row1);
    if form.focus == WriteField::Body {
        let cx = (row1.x + prefix_w + body_col).min(row1.x + row1.width.saturating_sub(1));
        frame.set_cursor_position((cx, row1.y));
    }

    if area.height < 3 {
        return;
    }

    let row2 = Rect::new(area.x, area.y + 2, area.width, 1);
    if app.settings().locator {
        let cols = Layout::horizontal([Constraint::Percentage(60), Constraint::Percentage(40)]).split(row2);
        let src_area = cols[0];
        let loc_area = cols[1];

        let src_w = src_area.width.saturating_sub(prefix_w + 1);
        render_source_field(frame, form, src_area, src_w, label_style(form.focus == WriteField::Source), theme.dim);
        if form.focus == WriteField::Source {
            let (_, src_col) = form.source.view(src_w);
            let cx = (src_area.x + prefix_w + src_col).min(src_area.x + src_area.width.saturating_sub(1));
            frame.set_cursor_position((cx, src_area.y));
        }

        let loc_prefix_w = 10u16; // "locator │ "
        let loc_w = loc_area.width.saturating_sub(loc_prefix_w);
        let mut loc_spans = vec![
            Span::styled("locator", label_style(form.focus == WriteField::Locator)),
            Span::styled(" │ ", sep_style),
        ];
        if form.locator.text().is_empty() {
            if let Some(hint) = form.locator_hint() {
                loc_spans.push(Span::styled(
                    truncate(hint, loc_w as usize),
                    Style::default().fg(theme.dim),
                ));
            }
        } else {
            let (loc_text, _) = form.locator.view(loc_w);
            loc_spans.push(Span::raw(loc_text));
        }
        frame.render_widget(Paragraph::new(Line::from(loc_spans)), loc_area);
        if form.focus == WriteField::Locator {
            let (_, loc_col) = form.locator.view(loc_w);
            let cx = (loc_area.x + loc_prefix_w + loc_col).min(loc_area.x + loc_area.width.saturating_sub(1));
            frame.set_cursor_position((cx, loc_area.y));
        }
    } else {
        let src_w = row2.width.saturating_sub(prefix_w);
        render_source_field(frame, form, row2, src_w, label_style(form.focus == WriteField::Source), theme.dim);
        if form.focus == WriteField::Source {
            let (_, src_col) = form.source.view(src_w);
            let cx = (row2.x + prefix_w + src_col).min(row2.x + row2.width.saturating_sub(1));
            frame.set_cursor_position((cx, row2.y));
        }
    }

    if area.height < 4 {
        return;
    }
    draw_horizontal_divider(frame, Rect::new(area.x, area.y + 3, area.width, 1), None);
}

fn render_source_field(
    frame: &mut Frame,
    form: &WriteForm,
    area: Rect,
    field_w: u16,
    label_style: Style,
    dim_color: ratatui::style::Color,
) {
    let (src_text, _) = form.source.view(field_w);
    let mut spans = vec![
        Span::styled("source", label_style),
        Span::styled(" │ ", Style::default().fg(dim_color)),
        Span::raw(src_text.clone()),
    ];
    if let Some(rest) = form.source_suggestion() {
        let rem = (field_w as usize).saturating_sub(src_text.width());
        if rem > 0 {
            spans.push(Span::styled(
                truncate(rest, rem),
                Style::default().fg(dim_color),
            ));
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_promote_title(frame: &mut Frame, app: &App, area: Rect) {
    let Some(input) = app.promote_title() else {
        return;
    };
    if area.width == 0 || area.height == 0 {
        return;
    }
    let theme = &app.settings().theme;
    draw_horizontal_divider(frame, Rect::new(area.x, area.y, area.width, 1), None);

    if area.height < 2 {
        return;
    }

    let label = "title";
    let sep = " │ ";
    let prefix_w = (label.width() + sep.width()) as u16;
    let field_w = area.width.saturating_sub(prefix_w);
    let (text, col) = input.view(field_w);
    let line = Line::from(vec![
        Span::styled(
            label,
            Style::default().fg(theme.cursor).add_modifier(Modifier::BOLD),
        ),
        Span::styled(sep, Style::default().fg(theme.dim)),
        Span::raw(text),
    ]);
    let row = Rect::new(area.x, area.y + 1, area.width, 1);
    frame.render_widget(Paragraph::new(line), row);
    let cx = (row.x + prefix_w + col).min(row.x + row.width.saturating_sub(1));
    frame.set_cursor_position((cx, row.y));

    if area.height < 3 {
        return;
    }
    draw_horizontal_divider(frame, Rect::new(area.x, area.y + 2, area.width, 1), None);
}

fn draw_failed(frame: &mut Frame, app: &App, area: Rect) {
    if area.width < 80 {
        draw_failed_list(frame, app, area);
    } else {
        let (left, div, right) = split_two_columns(area);
        draw_failed_list(frame, app, left);
        draw_vertical_divider(frame, div);
        draw_failed_detail(frame, app, right);
    }
}

fn draw_failed_list(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.settings().theme;

    if app.failed().is_empty() {
        let empty = Paragraph::new("No failed jobs").style(Style::default().fg(theme.dim));
        frame.render_widget(empty, area);
        return;
    }

    let inner_w = area.width as usize;
    let items: Vec<ListItem> = app
        .failed()
        .iter()
        .enumerate()
        .map(|(idx, entry)| {
            let is_cur = idx == app.failed_cursor();
            let cursor_str = if is_cur { "> " } else { "  " };
            let name = entry.job.name();
            let attempts_str = format!("{}x", entry.attempts);
            let first_err = entry
                .last_error
                .as_deref()
                .unwrap_or("")
                .lines()
                .next()
                .unwrap_or("");
            let prefix_w = cursor_str.width() + name.width() + 1 + attempts_str.width() + 1;
            let err_w = inner_w.saturating_sub(prefix_w);
            let err_disp = truncate(first_err, err_w);

            let name_style = if is_cur {
                Style::default().fg(theme.cursor).add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            let spans = vec![
                Span::styled(cursor_str, name_style),
                Span::styled(name, name_style),
                Span::raw(" "),
                Span::styled(attempts_str, Style::default().fg(theme.dim)),
                Span::raw(" "),
                Span::raw(err_disp),
            ];
            ListItem::new(Line::from(spans))
        })
        .collect();

    let list = List::new(items);
    let mut state = ListState::default();
    state.select(Some(app.failed_cursor()));
    frame.render_stateful_widget(list, area, &mut state);
}

fn job_summary(job: &Job) -> String {
    match job {
        Job::WriteNote(note) => note.body.lines().next().unwrap_or("").to_string(),
        Job::Embed { kind, slug } => {
            let kind_str = match kind {
                NoteKind::Fleeting => "Fleeting",
                NoteKind::Literature => "Literature",
                NoteKind::Permanent => "Permanent",
            };
            format!("{kind_str} {slug}")
        }
        Job::Promote { slug } => slug.clone(),
        Job::Backup { message } => message.clone(),
        Job::RegisterSource { id } => id.clone(),
    }
}

fn draw_failed_detail(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.settings().theme;

    let Some(entry) = app.current_failed() else {
        return;
    };

    let mut lines: Vec<Line> = Vec::new();
    lines.push(Line::from(Span::styled(
        "Error",
        Style::default().fg(theme.header).add_modifier(Modifier::BOLD),
    )));
    let err_text = entry.last_error.as_deref().unwrap_or("(none)");
    for l in err_text.lines() {
        lines.push(Line::from(l.to_string()));
    }
    if err_text.is_empty() {
        lines.push(Line::from("(none)"));
    }

    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Job",
        Style::default().fg(theme.header).add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(format!("{} ({} attempts)", entry.job.name(), entry.attempts)));
    lines.push(Line::from(job_summary(&entry.job)));

    let detail = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .scroll((app.failed_scroll(), 0));
    frame.render_widget(detail, area);
}

fn draw_help(frame: &mut Frame, app: &App, area: Rect) {
    let keys = app.help_keys();
    let key_w = keys.iter().map(|(k, _)| k.width()).max().unwrap_or(0);
    let lines: Vec<Line> = keys
        .into_iter()
        .map(|(k, desc)| {
            let pad = " ".repeat(key_w.saturating_sub(k.width()) + 2);
            Line::from(format!("  {k}{pad}{desc}"))
        })
        .collect();

    let max_line_w = lines.iter().map(|l| l.width()).max().unwrap_or(20) as u16;
    let title = "Keys (press any key to close)";
    let w = max_line_w
        .max(title.width() as u16)
        .saturating_add(4)
        .min(area.width);
    let h = (lines.len() as u16).saturating_add(2).min(area.height);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    let popup = Rect::new(x, y, w, h);

    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(title)),
        popup,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::{InboxItem, NoteKind};
    use crate::tui::app::{App, Settings};
    use crate::tui::keys::Keymap;
    use crate::tui::store::FakeStore;
    use crate::tui::theme::Theme;
    use chrono::{Duration, Utc};
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::Terminal;

    fn render(app: &App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, app)).unwrap();
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            let mut x = 0;
            while x < buf.area.width {
                let sym = buf[(x, y)].symbol();
                out.push_str(sym);
                x += sym.width().max(1) as u16;
            }
            out.push('\n');
        }
        out
    }

    fn settings() -> Settings {
        Settings {
            inbox_similarity: 0.5,
            locator: false,
            theme: Theme::default(),
            keys: Keymap::default(),
        }
    }

    fn three_store() -> FakeStore {
        let now = Utc::now();
        FakeStore {
            inbox: vec![
                InboxItem {
                    kind: NoteKind::Fleeting,
                    slug: "20261117000001".into(),
                    body: "最初のメモ\n詳しい本文".into(),
                    created: now - Duration::days(31),
                    source_slug: None,
                    source_id: None,
                    locator: None,
                },
                InboxItem {
                    kind: NoteKind::Literature,
                    slug: "20261118000001".into(),
                    body: "2番目のメモ".into(),
                    created: now - Duration::days(2),
                    source_slug: Some("ahrens2017".into()),
                    source_id: None,
                    locator: Some("p.42".into()),
                },
                InboxItem {
                    kind: NoteKind::Fleeting,
                    slug: "20261119000001".into(),
                    body: "3番目のメモ".into(),
                    created: now - Duration::days(1),
                    source_slug: None,
                    source_id: None,
                    locator: None,
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn inbox_shows_counts_and_marks() {
        let mut app = App::new(Box::new(three_store()), settings());
        app.on_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        let screen = render(&app, 100, 20);
        let first_line = screen.lines().next().unwrap_or_default();
        assert_eq!(first_line.trim_end(), "inbox 3 · 30+ days 1");
        assert!(!first_line.contains("review"), "{first_line}");
        assert!(!first_line.contains("failed"), "{first_line}");
        assert!(screen.contains("[x] 11/17 F 最初のメモ"), "{screen}");
        assert!(screen.contains("30+"), "{screen}");
        assert!(screen.contains("[ ] 11/18 L 2番目のメモ"), "{screen}");
        assert!(!screen.contains('>'), "{screen}");
        assert!(!screen.contains('●'), "{screen}");
    }

    #[test]
    fn narrow_terminal_hides_right_pane() {
        let app = App::new(Box::new(three_store()), settings());
        let narrow = render(&app, 79, 20);
        assert!(!narrow.contains("詳しい本文"), "{narrow}");
        let wide = render(&app, 80, 20);
        assert!(wide.contains("詳しい本文"), "{wide}");
    }

    #[test]
    fn screens_show_no_key_hints() {
        let mut app = App::new(Box::new(review_store()), settings());
        let inbox = render(&app, 100, 20);
        assert!(!inbox.contains("[?]") && !inbox.contains("[space]"), "{inbox}");

        app.on_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        let write = render(&app, 100, 20);
        assert!(!write.contains("[Enter]") && !write.contains("[Tab]"), "{write}");
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        let review = render(&app, 100, 20);
        assert!(!review.contains("[A]") && !review.contains("[?]"), "{review}");
    }

    #[test]
    fn empty_inbox_says_so() {
        let app = App::new(Box::new(FakeStore::default()), settings());
        let screen = render(&app, 100, 20);
        assert!(screen.contains("Inbox is empty"), "{screen}");
    }

    #[test]
    fn tiny_terminal_does_not_panic() {
        let app = App::new(Box::new(three_store()), settings());
        render(&app, 10, 3);
        render(&app, 1, 1);
    }

    #[test]
    fn write_form_shows_fields_and_hint() {
        let mut s = settings();
        s.locator = true;
        let mut app = App::new(Box::new(three_store()), s);
        app.on_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        for c in "978-4-00-000000-0".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        let screen = render(&app, 100, 20);
        assert!(screen.contains("note"), "{screen}");
        assert!(screen.contains("source"), "{screen}");
        assert!(screen.contains("locator"), "{screen}");
        assert!(screen.contains("p.42"), "{screen}");
    }

    #[test]
    fn promote_title_and_delete_confirm_render() {
        let mut app = App::new(Box::new(three_store()), settings());
        app.on_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        let screen = render(&app, 100, 20);
        assert!(screen.contains("title"), "{screen}");

        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        let screen2 = render(&app, 100, 20);
        assert!(screen2.contains("Delete 1 note(s)? [y/N]"), "{screen2}");
    }

    fn review_store() -> FakeStore {
        use crate::notes::Note;
        use crate::review::{HubSummary, Proposal};

        let mut store = three_store();
        store.proposals = vec![
            Proposal::Link {
                from: "a".into(),
                to: "b".into(),
                similarity: 0.82,
            },
            Proposal::Hub {
                hub: "hub1".into(),
                note: "a".into(),
            },
        ];
        store.notes.insert(
            "a".into(),
            Note {
                kind: NoteKind::Permanent,
                slug: "a".into(),
                title: Some("ノートA".into()),
                body: "Aの本文".into(),
                created: Utc::now(),
            },
        );
        store.notes.insert(
            "b".into(),
            Note {
                kind: NoteKind::Permanent,
                slug: "b".into(),
                title: Some("ノートB".into()),
                body: "Bの本文".into(),
                created: Utc::now(),
            },
        );
        store.hubs = vec![HubSummary {
            slug: "hub1".into(),
            title: "最初のHub".into(),
        }];
        store
    }

    #[test]
    fn link_proposal_shows_both_notes_and_similarity() {
        let mut app = App::new(Box::new(review_store()), settings());
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        let screen = render(&app, 100, 20);
        assert!(screen.contains("ノートA"), "{screen}");
        assert!(screen.contains("ノートB"), "{screen}");
        assert!(screen.contains("similarity 0.82"), "{screen}");
        assert!(screen.contains("New note"), "{screen}");
        assert!(screen.contains("Candidate"), "{screen}");
    }

    #[test]
    fn hub_proposal_shows_column_headings() {
        let mut app = App::new(Box::new(review_store()), settings());
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        let screen = render(&app, 100, 20);
        assert!(screen.contains("最初のHub"), "{screen}");
        assert!(screen.contains("New note"), "{screen}");
        assert!(screen.contains("Hub"), "{screen}");
        assert!(!screen.contains("Candidate"), "{screen}");
    }

    #[test]
    fn no_proposals_message() {
        let mut app = App::new(Box::new(FakeStore::default()), settings());
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        let screen = render(&app, 100, 20);
        assert!(screen.contains("No proposals"), "{screen}");
    }

    #[test]
    fn failed_list_shows_job_and_error() {
        use crate::queue::{Entry, Job};
        use std::time::SystemTime;

        let store = FakeStore {
            failed: vec![Entry {
                id: "100-1".into(),
                job: Job::Embed {
                    kind: NoteKind::Fleeting,
                    slug: "20261117000001".into(),
                },
                attempts: 3,
                not_before: SystemTime::UNIX_EPOCH,
                last_error: Some("1 回目のエラー\n詳細".into()),
            }],
            ..Default::default()
        };
        let mut app = App::new(Box::new(store), settings());
        app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
        let screen = render(&app, 100, 20);
        assert!(screen.contains("embed"), "{screen}");
        assert!(screen.contains("1 回目のエラー"), "{screen}");
    }

    #[test]
    fn help_on_review_lists_review_keys() {
        let mut app = App::new(Box::new(review_store()), settings());
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
        let screen = render(&app, 100, 20);
        assert!(screen.contains("Adopt with a reason"), "{screen}");
        assert!(screen.contains("A"), "{screen}");
    }

    #[test]
    fn info_message_uses_default_color_and_error_uses_theme_error() {
        let mut app = App::new(Box::new(three_store()), settings());
        app.on_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        let backend = TestBackend::new(100, 20);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let buf = terminal.backend().buffer();
        // メッセージ行は最下行 (y=19)
        assert_eq!(buf[(0, 19)].fg, ratatui::style::Color::Reset);

        app.set_message("failed");
        terminal.draw(|f| draw(f, &app)).unwrap();
        let buf2 = terminal.backend().buffer();
        assert_eq!(buf2[(0, 19)].fg, settings().theme.error);
    }

    #[test]
    fn inbox_detail_scroll_is_clamped_at_bottom() {
        let mut app = App::new(Box::new(three_store()), settings());
        for _ in 0..10 {
            app.on_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        }
        assert!(app.detail_scroll() > 0);
        let _ = render(&app, 100, 20);
        let clamped = app.detail_scroll();
        assert!(clamped < 50, "clamped={clamped}");

        // さらに Ctrl-d しても増え続けない
        app.on_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        let _ = render(&app, 100, 20);
        assert_eq!(app.detail_scroll(), clamped);
    }

    #[test]
    fn inbox_detail_scrolls_to_the_end_of_word_wrapped_body() {
        // 幅 80 で右の欄は 39 桁。20 文字の単語 3 つ (幅 62) は、単語の区切りで
        // 3 行に折り返す (幅だけで数えると 2 行)
        let line = ["a", "b", "c"].map(|c| c.repeat(20)).join(" ");
        let mut store = three_store();
        let mut body_lines = vec![line; 10];
        body_lines.push("tail-marker".into());
        store.inbox[0].body = body_lines.join("\n");
        let mut app = App::new(Box::new(store), settings());
        for _ in 0..20 {
            app.on_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        }
        let out = render(&app, 80, 20);
        assert!(out.contains("tail-marker"), "{out}");
    }

    #[test]
    fn bottom_line_shows_saving_while_a_write_is_pending() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = three_store();
        raw.defer_background = true;
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        app.on_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        let out = render(&app, 100, 20);
        let last = out.lines().last().unwrap_or_default();
        assert!(last.contains("Saving..."), "{out}");

        store.borrow_mut().flush_background();
        app.poll_background();
        let out = render(&app, 100, 20);
        assert!(!out.contains("Saving..."), "{out}");
        assert!(out.lines().last().unwrap_or_default().contains("Saved"), "{out}");
    }

    #[test]
    fn bottom_line_keeps_errors_and_quit_notice_while_saving() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = three_store();
        raw.defer_background = true;
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());
        let k = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        app.on_key(k('i'));
        app.on_key(k('x'));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        store.borrow_mut().fail_with = Some(crate::error::Error::Permanent("delete boom".into()));
        app.on_key(k('d'));
        app.on_key(k('y'));

        let out = render(&app, 100, 20);
        let last = out.lines().last().unwrap_or_default();
        assert!(last.contains("Saving...") && last.contains("delete boom"), "{out}");

        app.on_key(k('q'));
        let out = render(&app, 100, 20);
        assert!(out.lines().last().unwrap_or_default().contains("quitting after the save"), "{out}");
    }

    #[test]
    fn inbox_detail_omits_similar_section_while_loading_and_when_empty() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut raw = three_store();
        raw.defer_background = true;
        raw.embeddings.insert((NoteKind::Fleeting, "20261117000001".into()), vec![1.0, 0.0]);
        let store = Rc::new(RefCell::new(raw));
        let mut app = App::new(Box::new(Rc::clone(&store)), settings());

        let loading = render(&app, 100, 20);
        assert!(!loading.contains("loading..."), "{loading}");
        assert!(!loading.contains("similar"), "{loading}");
        assert!(!loading.contains("Similar permanent notes"), "{loading}");
        assert!(!loading.contains("none"), "{loading}");

        store.borrow_mut().flush_background();
        app.poll_background();
        let done = render(&app, 100, 20);
        assert!(!done.contains("loading..."), "{done}");
        assert!(!done.contains("similar"), "{done}");
        assert!(!done.contains("Similar permanent notes"), "{done}");
        assert!(!done.contains("none"), "{done}");
    }

    #[test]
    fn inbox_detail_shows_similar_permanent_with_dim_heading_and_compact_score() {
        use crate::notes::Near;

        let mut store = three_store();
        store.similar_permanent.insert(
            (NoteKind::Fleeting, "20261117000001".into()),
            vec![Near {
                kind: NoteKind::Permanent,
                slug: "p1".into(),
                title: Some("近いノート".into()),
                body: "本文".into(),
                similarity: 0.72,
            }],
        );
        let app = App::new(Box::new(store), settings());

        let out = render(&app, 100, 20);
        assert!(out.contains("similar"), "{out}");
        assert!(out.contains("近いノート(0.72)"), "{out}");
        assert!(!out.contains("Similar permanent notes"), "{out}");
        assert!(!out.contains("近いノート (0.72)"), "{out}");

        let backend = TestBackend::new(100, 20);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let buf = terminal.backend().buffer();
        let (sx, sy) = (0..100u16)
            .flat_map(|x| (0..20u16).map(move |y| (x, y)))
            .find(|&(x, y)| {
                "similar"
                    .chars()
                    .enumerate()
                    .all(|(i, ch)| x + (i as u16) < 100 && buf[(x + i as u16, y)].symbol() == ch.to_string())
            })
            .expect("similar heading not found in buffer");
        for i in 0.."similar".len() as u16 {
            let cell = &buf[(sx + i, sy)];
            assert_eq!(cell.fg, settings().theme.dim);
            assert!(!cell.modifier.contains(Modifier::BOLD));
        }
    }

    #[test]
    fn two_column_screens_have_only_a_center_divider_without_outer_borders() {
        use crate::queue::{Entry, Job};
        use std::time::SystemTime;

        let mut store = review_store();
        store.failed = vec![Entry {
            id: "100-1".into(),
            job: Job::Embed {
                kind: NoteKind::Fleeting,
                slug: "20261117000001".into(),
            },
            attempts: 1,
            not_before: SystemTime::UNIX_EPOCH,
            last_error: Some("err".into()),
        }];
        let mut app = App::new(Box::new(store), settings());

        for screen in [
            render(&app, 80, 10),
            {
                app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
                render(&app, 80, 10)
            },
            {
                app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
                render(&app, 80, 10)
            },
        ] {
            for ch in ['┌', '┐', '└', '┘'] {
                assert!(!screen.contains(ch), "unexpected border char {ch}:\n{screen}");
            }
            let body_lines: Vec<&str> = screen.lines().skip(2).collect();
            assert!(!body_lines.is_empty());
            for line in body_lines {
                assert_eq!(line.matches('│').count(), 1, "line: {line}\n{screen}");
            }
        }
    }

    #[test]
    fn inbox_line_format_places_mm_dd_and_kind_before_body() {
        let now = Utc::now();
        let store = FakeStore {
            inbox: vec![
                InboxItem {
                    kind: NoteKind::Fleeting,
                    slug: "20260105090000".into(),
                    body: "年明けメモ".into(),
                    created: now - Duration::days(31),
                    source_slug: None,
                    source_id: None,
                    locator: None,
                },
                InboxItem {
                    kind: NoteKind::Literature,
                    slug: "20261212100000".into(),
                    body: "年末の文献".into(),
                    created: now - Duration::days(1),
                    source_slug: Some("src".into()),
                    source_id: None,
                    locator: None,
                },
            ],
            ..Default::default()
        };
        let app = App::new(Box::new(store), settings());
        let screen = render(&app, 100, 10);
        assert!(screen.contains("[ ] 01/05 F 年明けメモ"), "{screen}");
        assert!(screen.contains("年明けメモ 30+"), "{screen}");
        assert!(screen.contains("[ ] 12/12 L 年末の文献"), "{screen}");
    }

    #[test]
    fn inbox_cursor_and_similar_styling() {
        let mut store = three_store();
        store.embeddings.insert((NoteKind::Fleeting, "20261117000001".into()), vec![1.0, 0.0]);
        store.embeddings.insert((NoteKind::Literature, "20261118000001".into()), vec![1.0, 0.0]);
        store.embeddings.insert((NoteKind::Fleeting, "20261119000001".into()), vec![0.0, 1.0]);

        let app = App::new(Box::new(store), settings());
        let backend = TestBackend::new(100, 10);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let buf = terminal.backend().buffer();

        // 先頭行の y=0 は帯、y=1 は横線、y=2..4 が各アイテム。x=0 は '[' で '>' はない
        assert_eq!(buf[(0, 2)].symbol(), "[");
        // "[ ] 11/17 F " は 12 桁なので x=12 が本文の先頭文字
        assert_eq!(buf[(12, 2)].fg, settings().theme.cursor);
        assert!(buf[(12, 2)].modifier.contains(Modifier::BOLD));

        // 2 行目 (y=3) はカーソルに似ているため色なし・太字
        assert_eq!(buf[(12, 3)].fg, ratatui::style::Color::Reset);
        assert!(buf[(12, 3)].modifier.contains(Modifier::BOLD));

        // 3 行目 (y=4) は似ていないため色なし・太字なし
        assert_eq!(buf[(12, 4)].fg, ratatui::style::Color::Reset);
        assert!(!buf[(12, 4)].modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn header_omits_zero_counts_and_uses_plain_style() {
        use crate::queue::{Entry, Job};
        use std::time::SystemTime;

        let mut store = review_store();
        store.failed = vec![Entry {
            id: "100-1".into(),
            job: Job::Embed {
                kind: NoteKind::Fleeting,
                slug: "20261117000001".into(),
            },
            attempts: 1,
            not_before: SystemTime::UNIX_EPOCH,
            last_error: None,
        }];
        let mut app = App::new(Box::new(store), settings());

        let backend = TestBackend::new(100, 10);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let header_line: String = (0..100)
            .map(|x| terminal.backend().buffer()[(x, 0)].symbol())
            .collect();
        assert_eq!(
            header_line.trim_end(),
            "inbox 3 · 30+ days 1 · review 2 · failed 1"
        );
        let expected_fg = settings().theme.header;
        assert_eq!(terminal.backend().buffer()[(0, 0)].fg, expected_fg);
        assert!(!terminal.backend().buffer()[(0, 0)].modifier.contains(Modifier::BOLD));

        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        terminal.draw(|f| draw(f, &app)).unwrap();
        assert_eq!(terminal.backend().buffer()[(0, 0)].fg, expected_fg);
        assert!(!terminal.backend().buffer()[(0, 0)].modifier.contains(Modifier::BOLD));

        app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
        terminal.draw(|f| draw(f, &app)).unwrap();
        assert_eq!(terminal.backend().buffer()[(0, 0)].fg, expected_fg);
        assert!(!terminal.backend().buffer()[(0, 0)].modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn header_divider_connects_to_vertical_divider_only_in_two_column_layout() {
        use crate::queue::{Entry, Job};
        use std::time::SystemTime;

        let mut store = review_store();
        store.failed = vec![Entry {
            id: "100-1".into(),
            job: Job::Embed {
                kind: NoteKind::Fleeting,
                slug: "20261117000001".into(),
            },
            attempts: 1,
            not_before: SystemTime::UNIX_EPOCH,
            last_error: Some("err".into()),
        }];
        let mut app = App::new(Box::new(store), settings());

        // 幅 80 以上: inbox / review / failed の各画面で横線に '┬' があり、下の縦線 '│' と位置が一致する
        for screen in [
            render(&app, 80, 10),
            {
                app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
                render(&app, 80, 10)
            },
            {
                app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
                render(&app, 80, 10)
            },
        ] {
            let mut lines = screen.lines();
            let _header = lines.next().unwrap();
            let divider = lines.next().unwrap();
            let body = lines.next().unwrap();
            assert_eq!(divider.chars().count(), 80, "{screen}");
            assert_eq!(divider.matches('┬').count(), 1, "{divider}");
            assert!(divider.chars().all(|c| c == '─' || c == '┬'), "{divider}");
            let tee_col = divider[..divider.find('┬').unwrap()].width();
            let bar_col = body[..body.find('│').unwrap()].width();
            assert_eq!(tee_col, bar_col, "{screen}");
        }

        // 幅 79 (80 未満): どの画面も '┬' 無しの横線になる
        for screen in [
            {
                app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
                render(&app, 79, 10)
            },
            {
                app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
                render(&app, 79, 10)
            },
            {
                app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
                render(&app, 79, 10)
            },
        ] {
            let divider = screen.lines().nth(1).unwrap();
            assert_eq!(divider.chars().count(), 79, "{screen}");
            assert!(!divider.contains('┬'), "{divider}");
            assert!(divider.chars().all(|c| c == '─'), "{divider}");
        }

        // 提案なしのレビュー画面 (左右に分けない): 幅 80 でも '┬' は付かない
        let mut empty_app = App::new(Box::new(FakeStore::default()), settings());
        empty_app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        let empty_review = render(&empty_app, 80, 10);
        let divider = empty_review.lines().nth(1).unwrap();
        assert_eq!(divider.chars().count(), 80, "{empty_review}");
        assert!(!divider.contains('┬'), "{divider}");
        assert!(divider.chars().all(|c| c == '─'), "{divider}");
    }

    #[test]
    fn write_form_uses_dividers_and_bar_separators_with_cursor_at_input_start() {
        let mut app = App::new(Box::new(three_store()), settings());
        app.on_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));

        let backend = TestBackend::new(60, 12);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();

        let screen = render(&app, 60, 12);
        for ch in ['┌', '┐', '└', '┘'] {
            assert!(!screen.contains(ch), "unexpected border char {ch}:\n{screen}");
        }
        let lines: Vec<&str> = screen.lines().collect();
        // 下 4 行が書く欄: 横線 + note + source + 横線
        let top = lines[8];
        let note_row = lines[9];
        let src_row = lines[10];
        let bottom = lines[11];
        assert_eq!(top.chars().count(), 60, "{screen}");
        assert!(top.chars().all(|c| c == '─'), "{top}");
        assert!(note_row.starts_with("note   │ "), "{note_row}");
        assert!(src_row.starts_with("source │ "), "{src_row}");
        assert_eq!(bottom.chars().count(), 60, "{screen}");
        assert!(bottom.chars().all(|c| c == '─'), "{bottom}");

        // カーソルは note 行の入力先頭 (x = "note   │ ".width() = 9, y = 9)
        let pos = terminal.get_cursor_position().unwrap();
        assert_eq!((pos.x, pos.y), (9, 9));

        // 上下の横線の色と、フォーカス見出しと │ の色を確認
        let buf = terminal.backend().buffer();
        assert_eq!(buf[(0, 11)].fg, buf[(0, 8)].fg);
        assert_eq!(buf[(0, 9)].fg, settings().theme.cursor);
        assert!(buf[(0, 9)].modifier.contains(Modifier::BOLD));
        assert_eq!(buf[(7, 9)].symbol(), "│");
        assert_eq!(buf[(7, 9)].fg, settings().theme.dim);
        assert_eq!(buf[(0, 10)].fg, settings().theme.dim);
        assert!(!buf[(0, 10)].modifier.contains(Modifier::BOLD));
        assert_eq!(buf[(7, 10)].symbol(), "│");
        assert_eq!(buf[(7, 10)].fg, settings().theme.dim);

        // Tab で source に移るとカーソルが source 行の入力先頭 (x = 9, y = 10) になる
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        terminal.draw(|f| draw(f, &app)).unwrap();
        let pos = terminal.get_cursor_position().unwrap();
        assert_eq!((pos.x, pos.y), (9, 10));
    }

    #[test]
    fn write_form_with_locator_uses_bar_separator_and_positions_cursor() {
        let mut s = settings();
        s.locator = true;
        let mut app = App::new(Box::new(three_store()), s);
        app.on_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        for c in "978-4-00-000000-0".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));

        let backend = TestBackend::new(100, 12);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();

        let screen = render(&app, 100, 12);
        let lines: Vec<&str> = screen.lines().collect();
        let src_loc_row = lines[10];
        assert!(src_loc_row.starts_with("source │ 978-4-00-000000-0"), "{src_loc_row}");
        assert!(src_loc_row.contains("locator │ p.42"), "{src_loc_row}");
        assert_eq!(lines[11].chars().count(), 100, "{screen}");
        assert!(lines[11].chars().all(|c| c == '─'), "{}", lines[11]);

        // 幅 100 の 60%/40% 分割で locator 欄の左端は x=60、"locator │ " は幅 10 なのでカーソルは x=70
        let pos = terminal.get_cursor_position().unwrap();
        assert_eq!((pos.x, pos.y), (70, 10));
    }

    #[test]
    fn promote_title_uses_dividers_and_bar_separator_with_cursor_at_input_start() {
        let mut app = App::new(Box::new(three_store()), settings());
        app.on_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));

        let backend = TestBackend::new(60, 12);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();

        let screen = render(&app, 60, 12);
        for ch in ['┌', '┐', '└', '┘'] {
            assert!(!screen.contains(ch), "unexpected border char {ch}:\n{screen}");
        }
        let lines: Vec<&str> = screen.lines().collect();
        // 下 3 行が題の欄: 横線 + title + 横線
        let top = lines[9];
        let title_row = lines[10];
        let bottom = lines[11];
        assert_eq!(top.chars().count(), 60, "{screen}");
        assert!(top.chars().all(|c| c == '─'), "{top}");
        assert!(title_row.starts_with("title │ "), "{title_row}");
        assert_eq!(bottom.chars().count(), 60, "{screen}");
        assert!(bottom.chars().all(|c| c == '─'), "{bottom}");

        let buf = terminal.backend().buffer();
        assert_eq!(buf[(0, 11)].fg, buf[(0, 9)].fg);

        // カーソルは title 行の入力先頭 (x = "title │ ".width() = 8, y = 10)
        let pos = terminal.get_cursor_position().unwrap();
        assert_eq!((pos.x, pos.y), (8, 10));
    }

    fn sample_source_row(id: &str, slug: &str, provenance: &str) -> crate::sources::SourceRow {
        crate::sources::SourceRow {
            id: id.to_string(),
            slug: slug.to_string(),
            title: "Webを支える技術".to_string(),
            author: Some("山本陽平".to_string()),
            year: Some(2010),
            kind: "book".to_string(),
            url: None,
            input: "978-4-7741-4204-3".to_string(),
            provenance: provenance.to_string(),
            accessed: None,
        }
    }

    #[test]
    fn source_proposal_shows_fields_with_their_origin() {
        let store = FakeStore {
            proposals: vec![Proposal::Source {
                row: sample_source_row(
                    "isbn:9784774142043",
                    "yamamoto2010",
                    r#"{"title":"NDL","author":"NDL","year":"NDL","slug":"rule*"}"#,
                ),
                changed: true,
            }],
            ..Default::default()
        };
        let mut app = App::new(Box::new(store), settings());
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));

        let screen = render(&app, 100, 20);
        let first_line = screen.lines().next().unwrap_or_default();
        assert_eq!(first_line.trim_end(), "review 1  (links 0 / hub 0 / source 1)");
        assert!(screen.contains("isbn:9784774142043"), "{screen}");
        assert!(screen.contains("title"), "{screen}");
        assert!(screen.contains("Webを支える技術"), "{screen}");
        assert!(screen.contains("(NDL)"), "{screen}");
        assert!(screen.contains("slug"), "{screen}");
        assert!(screen.contains("(rule *)"), "{screen}");
        assert!(!screen.contains("[a]") && !screen.contains("[o]"), "{screen}");
        let divider = screen.lines().nth(1).unwrap_or_default();
        assert!(!divider.contains('┬'), "{screen}");
    }

    #[test]
    fn unchanged_source_shows_fetch_state() {
        use crate::sources::FetchState;

        let mut store = FakeStore {
            proposals: vec![
                Proposal::Source {
                    row: sample_source_row("isbn:9784774142043", "", "{}"),
                    changed: false,
                },
                Proposal::Source {
                    row: sample_source_row("doi:10.1234/fetching", "", "{}"),
                    changed: false,
                },
                Proposal::Source {
                    row: sample_source_row("url:https://example.com", "", "{}"),
                    changed: false,
                },
            ],
            ..Default::default()
        };
        store
            .fetch_states
            .insert("isbn:9784774142043".to_string(), FetchState::Failed);
        store
            .fetch_states
            .insert("doi:10.1234/fetching".to_string(), FetchState::Fetching);

        let mut app = App::new(Box::new(store), settings());
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));

        let screen1 = render(&app, 100, 20);
        assert!(screen1.contains("fetch failed"), "{screen1}");

        app.on_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        let screen2 = render(&app, 100, 20);
        assert!(screen2.contains("fetching"), "{screen2}");

        app.on_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        let screen3 = render(&app, 100, 20);
        assert!(screen3.contains("not fetched"), "{screen3}");
    }

    #[test]
    fn help_on_source_proposal_lists_source_keys() {
        let store = FakeStore {
            proposals: vec![Proposal::Source {
                row: sample_source_row(
                    "isbn:9784774142043",
                    "yamamoto2010",
                    r#"{"title":"NDL","slug":"rule"}"#,
                ),
                changed: true,
            }],
            ..Default::default()
        };
        let mut app = App::new(Box::new(store), settings());
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));

        let keys: Vec<String> = app.help_keys().into_iter().map(|(k, _)| k).collect();
        for expected in ["a", "c", "o", "n / N", "u / Ctrl-r", "m", "Esc"] {
            assert!(
                keys.iter().any(|k| k == expected),
                "missing {expected} in {keys:?}"
            );
        }
        assert!(!keys.iter().any(|k| k == "A"), "unexpected A in {keys:?}");
        assert!(!keys.iter().any(|k| k == "d"), "unexpected d in {keys:?}");

        let screen = render(&app, 100, 30);
        assert!(screen.contains("Open the source page"), "{screen}");
        assert!(!screen.contains("Adopt with a reason"), "{screen}");
        assert!(!screen.contains("Reject and go to the next"), "{screen}");
    }
}
