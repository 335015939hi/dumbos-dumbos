use crate::ui::menu;
use crossterm::event::KeyCode;
use dumbtool::events;
use dumbtool::events::Event;
use dumbtool::events::EventsList;
use ratatui::DefaultTerminal;
use ratatui::style::Modifier;
use ratatui::style::Style;
use ratatui::widgets;
use ratatui::widgets::Borders;
use ratatui::widgets::ListItem;

pub fn main(terminal: &mut DefaultTerminal) -> std::io::Result<()> {
    let mut state = widgets::ListState::default().with_selected(Some(0));
    let mut events_list = EventsList::new();
    loop {
        let mut events_menu_list: Vec<ListItem> = vec![];
        for event in events_list.get() {
            let event = widgets::ListItem::new(format!("{event}"))
                .style(Style::default().fg(event.color()));
            events_menu_list.push(event);
        }
        let menu: widgets::List = widgets::List::new(events_menu_list);
        let menu = menu.block(
            widgets::Block::default()
                .title("Events log")
                .borders(Borders::ALL),
        );
        let menu = menu
            .highlight_style(Style::default().add_modifier(Modifier::BOLD))
            .highlight_symbol("> ");
        let key = menu::navigate(
            terminal,
            &menu,
            &mut state,
            Some(format!("{}, r reloads", menu::DEFAULT_STATUS).as_str()),
        )?;
        match key {
            KeyCode::Char('q') | KeyCode::Esc => {
                break;
            }
            KeyCode::Char('r') | KeyCode::Char('R') => {
                events_list.reload();
            }

            _ => {}
        }
    }

    Ok(())
}
