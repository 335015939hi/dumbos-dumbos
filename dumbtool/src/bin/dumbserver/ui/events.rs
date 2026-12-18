use crate::ui::menu;
use crossterm::event::KeyCode;
use dumbtool::ipc::{Command, ResponseData};
use ratatui::DefaultTerminal;
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets;
use ratatui::widgets::Borders;
use ratatui::widgets::ListItem;

fn load_events() -> Vec<String> {
    match crate::operations::dispatch(
        crate::DIRECTORY.get().unwrap(),
        Command::Events { clear: false },
    ) {
        Ok(ResponseData::Lines(mut lines)) => {
            lines.reverse();
            lines
        }
        Ok(_) => vec!["Unexpected response from events query".into()],
        Err(e) => vec![format!("Error retrieving events: {e:#}")],
    }
}

fn event_color(line: &str) -> Color {
    if line.contains("[Error]") {
        Color::Red
    } else if line.contains("[Reject]") {
        Color::Yellow
    } else if line.contains("[Info]") {
        Color::Green
    } else if line.contains("[Action]") {
        Color::Cyan
    } else {
        Color::Reset
    }
}

pub fn main(terminal: &mut DefaultTerminal) -> std::io::Result<()> {
    let mut state = widgets::ListState::default().with_selected(Some(0));
    let mut lines = load_events();

    loop {
        let items: Vec<ListItem> = lines
            .iter()
            .map(|line| {
                ListItem::new(line.clone()).style(Style::default().fg(event_color(line)))
            })
            .collect();
        let menu = widgets::List::new(items)
            .block(widgets::Block::default().title("Events log").borders(Borders::ALL))
            .highlight_style(Style::default().add_modifier(Modifier::BOLD))
            .highlight_symbol("> ");
        let key = menu::navigate(
            terminal,
            &menu,
            &mut state,
            Some(format!("{}, r reloads", menu::DEFAULT_STATUS).as_str()),
        )?;
        match key {
            KeyCode::Char('q') | KeyCode::Esc => break,
            KeyCode::Char('r') | KeyCode::Char('R') => {
                lines = load_events();
            }
            _ => {}
        }
    }
    Ok(())
}
