use crate::ui::menu;
use crossterm::event::KeyCode;
use dumbtool::events::Event;
use dumbtool::ipc::{Command, ResponseData};
use ratatui::DefaultTerminal;
use ratatui::style::{Modifier, Style};
use ratatui::widgets;
use ratatui::widgets::Borders;
use ratatui::widgets::ListItem;

fn event_error(message: &str) -> Event {
    let mut event = Event::error(&"loading events".to_owned(), &message.to_owned());
    event.time = chrono::Utc::now().timestamp();
    event
}

fn load_events() -> Vec<Event> {
    match crate::operations::dispatch(
        crate::DIRECTORY.get().unwrap(),
        Command::Events { clear: false },
    ) {
        Ok(ResponseData::Events(mut events)) => {
            events.reverse();
            events
        }
        Ok(_) => vec![event_error("Unexpected response from events query")],
        Err(e) => vec![event_error(&format!("Error retrieving events: {e:#}"))],
    }
}

pub fn main(terminal: &mut DefaultTerminal) -> std::io::Result<()> {
    let mut state = widgets::ListState::default().with_selected(Some(0));
    let mut events_list = load_events();

    loop {
        let items: Vec<ListItem> = events_list
            .iter()
            .map(|event| {
                ListItem::new(event.to_string()).style(Style::default().fg(event.color()))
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
                events_list = load_events();
            }
            _ => {}
        }
    }
    Ok(())
}
