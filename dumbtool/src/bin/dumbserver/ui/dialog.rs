use std::io;

use anyhow::Error;
use anyhow::Result;
use crossterm::event;
use crossterm::event::Event;
use crossterm::event::KeyCode;
use crossterm::event::KeyEventKind;
use crossterm::event::KeyModifiers;
use ratatui::DefaultTerminal;
use ratatui::layout::Alignment;
use ratatui::layout::Constraint;
use ratatui::layout::Direction;
use ratatui::layout::Layout;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::style::Style;
use ratatui::widgets::Block;
use ratatui::widgets::Borders;
use ratatui::widgets::Clear;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Wrap;
use unicode_width::UnicodeWidthStr;

pub fn text(terminal: &mut DefaultTerminal, text: &str, title: Option<&str>) -> Result<()> {
    let mut scroll: u16 = 0;

    loop {
        terminal.draw(|frame| {
            let popup = centered_rect(frame.area(), 80, 60);

            // Clear whatever was behind the dialog.
            frame.render_widget(Clear, popup);

            let block = Block::default()
                .title(title.unwrap_or(""))
                .borders(Borders::ALL);

            let inner = block.inner(popup);
            frame.render_widget(block, popup);

            let sections = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(1), Constraint::Length(1)])
                .split(inner);

            // Error message.
            frame.render_widget(
                Paragraph::new(text)
                    .wrap(Wrap { trim: true })
                    .scroll((scroll, 0)),
                sections[0],
            );

            // Help text.
            frame.render_widget(
                Paragraph::new(" ↑/↓: scroll | PgUp/PgDn: page | Enter/Esc: close ")
                    .alignment(Alignment::Center)
                    .style(Style::default().fg(Color::DarkGray)),
                sections[1],
            );
        })?;

        match event::read()? {
            Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
                match key.code {
                    KeyCode::Enter | KeyCode::Esc => break,

                    KeyCode::Up => {
                        scroll = scroll.saturating_sub(1);
                    }
                    KeyCode::Down => {
                        scroll = scroll.saturating_add(1);
                    }
                    KeyCode::PageUp => {
                        scroll = scroll.saturating_sub(5);
                    }
                    KeyCode::PageDown => {
                        scroll = scroll.saturating_add(5);
                    }

                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn error(terminal: &mut DefaultTerminal, error: &Error) -> io::Result<()> {
    // Include the entire error chain.
    let message = format!("{error:#}");
    let mut scroll: u16 = 0;

    loop {
        terminal.draw(|frame| {
            let popup = centered_rect(frame.area(), 80, 60);

            // Clear whatever was behind the dialog.
            frame.render_widget(Clear, popup);

            let block = Block::default()
                .title(" Error ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Red));

            let inner = block.inner(popup);
            frame.render_widget(block, popup);

            let sections = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(1), Constraint::Length(1)])
                .split(inner);

            // Error message.
            frame.render_widget(
                Paragraph::new(message.as_str())
                    .wrap(Wrap { trim: true })
                    .scroll((scroll, 0)),
                sections[0],
            );

            // Help text.
            frame.render_widget(
                Paragraph::new(" ↑/↓: scroll | PgUp/PgDn: page | Enter/Esc: close ")
                    .alignment(Alignment::Center)
                    .style(Style::default().fg(Color::DarkGray)),
                sections[1],
            );
        })?;

        match event::read()? {
            Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
                match key.code {
                    KeyCode::Enter | KeyCode::Esc => break,

                    KeyCode::Up => {
                        scroll = scroll.saturating_sub(1);
                    }
                    KeyCode::Down => {
                        scroll = scroll.saturating_add(1);
                    }
                    KeyCode::PageUp => {
                        scroll = scroll.saturating_sub(5);
                    }
                    KeyCode::PageDown => {
                        scroll = scroll.saturating_add(5);
                    }

                    _ => {}
                }
            }

            _ => {}
        }
    }

    Ok(())
}

fn centered_rect(area: Rect, percent_x: u16, percent_y: u16) -> Rect {
    let width = (u32::from(area.width) * u32::from(percent_x) / 100) as u16;
    let height = (u32::from(area.height) * u32::from(percent_y) / 100) as u16;

    let width = width.min(area.width);
    let height = height.min(area.height);

    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

pub fn input(
    terminal: &mut DefaultTerminal,
    title: Option<&str>,
    description: Option<&str>,
    start_text: Option<&str>,
) -> Result<Option<String>> {
    let mut value = start_text.unwrap_or_default().to_string();
    let mut cursor = value.len(); // Byte offset, always on a char boundary.

    loop {
        terminal.draw(|frame| {
            let popup = centered_rect(frame.area(), 80, 40);

            frame.render_widget(Clear, popup);

            let block = Block::default()
                .title(title.unwrap_or(" Input "))
                .borders(Borders::ALL);

            let inner = block.inner(popup);
            frame.render_widget(block, popup);

            let sections = if description.is_some() {
                Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Min(1),
                        Constraint::Length(1),
                        Constraint::Length(1),
                    ])
                    .split(inner)
            } else {
                Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Min(1), Constraint::Length(1)])
                    .split(inner)
            };

            let (input_area, help_area) = if let Some(description) = description {
                frame.render_widget(
                    Paragraph::new(description)
                        .wrap(Wrap { trim: true })
                        .style(Style::default().fg(Color::Gray)),
                    sections[0],
                );

                (sections[1], sections[2])
            } else {
                (sections[0], sections[1])
            };

            // Calculate horizontal scrolling so the cursor remains visible.
            let cursor_col = UnicodeWidthStr::width(&value[..cursor]).min(u16::MAX as usize) as u16;

            let horizontal_scroll = cursor_col.saturating_sub(input_area.width.saturating_sub(1));

            frame.render_widget(
                Paragraph::new(value.as_str()).scroll((0, horizontal_scroll)),
                input_area,
            );

            // Position the terminal cursor.
            if input_area.width > 0 && input_area.height > 0 {
                let visible_cursor = cursor_col
                    .saturating_sub(horizontal_scroll)
                    .min(input_area.width - 1);

                frame.set_cursor_position((input_area.x + visible_cursor, input_area.y));
            }

            frame.render_widget(
                Paragraph::new(
                    " Enter: confirm | Esc: cancel | ←/→: move | Backspace/Delete: edit ",
                )
                .alignment(Alignment::Center)
                .style(Style::default().fg(Color::DarkGray)),
                help_area,
            );
        })?;

        match event::read()? {
            Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
                match key.code {
                    KeyCode::Enter => return Ok(Some(value)),
                    KeyCode::Esc => return Ok(None),

                    KeyCode::Char(c)
                        if !key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                    {
                        value.insert(cursor, c);
                        cursor += c.len_utf8();
                    }

                    KeyCode::Backspace => {
                        if let Some((previous, _)) = value[..cursor].char_indices().next_back() {
                            value.drain(previous..cursor);
                            cursor = previous;
                        }
                    }

                    KeyCode::Delete => {
                        if let Some(c) = value[cursor..].chars().next() {
                            value.drain(cursor..cursor + c.len_utf8());
                        }
                    }

                    KeyCode::Left => {
                        if let Some((previous, _)) = value[..cursor].char_indices().next_back() {
                            cursor = previous;
                        }
                    }

                    KeyCode::Right => {
                        if let Some(c) = value[cursor..].chars().next() {
                            cursor += c.len_utf8();
                        }
                    }

                    KeyCode::Home => cursor = 0,
                    KeyCode::End => cursor = value.len(),

                    _ => {}
                }
            }

            // Handle terminal bracketed paste.
            Event::Paste(pasted) => {
                let pasted: String = pasted.chars().filter(|c| !c.is_control()).collect();

                value.insert_str(cursor, &pasted);
                cursor += pasted.len();
            }

            _ => {}
        }
    }
}
