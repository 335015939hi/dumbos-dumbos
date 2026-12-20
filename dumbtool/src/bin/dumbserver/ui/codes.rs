use crate::DIRECTORY;
use crate::ui::menu;
use anyhow::Result;
use chrono::DateTime;
use crossterm::event::Event::Key;
use crossterm::event::KeyCode;
use dumbtool::dumb::DumbPayload;
use dumbtool::users::DumbUser;
use ratatui::DefaultTerminal;
use ratatui::style::Color;
use ratatui::style::Modifier;
use ratatui::style::Style;
use ratatui::widgets::List;
use ratatui::widgets::ListItem;
use ratatui::widgets::ListState;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

fn print_payload(directory: &str, user: Option<&DumbUser>, code: &str) -> ListItem<'static> {
    let payload = match user {
        None => DumbPayload::get_global(&directory.into(), &code.into(), None, false),
        Some(user) => DumbPayload::get_private(&directory.into(), &code.into(), user, false),
    };
    let item = match payload {
        Ok(payload) => match payload {
            Some(payload) => {
                let expire = payload.effective_expire().unwrap_or((false, false, 0));
                let mut color = match expire.0 {
                    true => Color::Cyan,
                    false => {
                        if expire.2
                            > (SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .expect("Time went backwards")
                                .as_secs() as i64)
                        {
                            Color::Green
                        } else {
                            Color::Yellow
                        }
                    }
                };
                let payload_type = match payload.command() {
                    Ok(t) => {
                        if t == "" {
                            "no cmd".into()
                        } else {
                            t
                        }
                    }
                    Err(e) => {
                        color = Color::Red;
                        format!("Can't read command:{e}")
                    }
                };
                let expire = match expire.0 {
                    true => {
                        format!("+{}", expire.2)
                    }
                    false => {
                        let time = match DateTime::from_timestamp(expire.2, 0) {
                            None => "Invalid time".into(),
                            Some(t) => {
                                let t = t.with_timezone(&chrono::Local);
                                t.format("%Y-%m-%d %H:%M:%S").to_string()
                            }
                        };
                        time
                    }
                };
                ListItem::new(format!("{code} ({payload_type}) expire={expire}"))
                    .style(Style::default().fg(color))
            }
            None => ListItem::new(format!("{code}: Error retrieving (Not found)"))
                .style(Style::default().fg(Color::Red)),
        },
        Err(e) => ListItem::new(format!("{code}: Error retrieving ({e})"))
            .style(Style::default().fg(Color::Red)),
    };
    return item;
}

fn users_list(terminal: &mut DefaultTerminal, directory: &String) -> Result<()> {
    let user_list = DumbUser::get_all(directory).unwrap_or(vec![]);
    let mut list: Vec<String> = vec![];
    for user in user_list {
        let count = DumbPayload::list_private(&user).unwrap_or(vec![]).len();
        //if count > 0 {
        list.push(format!("{user} ({count})"));
        //}
    }
    let mut state = ListState::default();
    menu::simple(terminal, "Personal codes", &list, state)?;
    Ok(())
}

fn codes_list(
    terminal: &mut DefaultTerminal,
    directory: &String,
    user: Option<&DumbUser>,
) -> Result<()> {
    let codes_list = match user {
        None => DumbPayload::list_global(directory)?,
        Some(user) => DumbPayload::list_private(user)?,
    };
    let mut list_state = ListState::default();
    let mut list: Vec<ListItem> = vec![];

    for code in codes_list {
        list.push(print_payload(directory, user, &code));
    }

    let index_private = match user {
        None => {
            list.push("--Personal Codes--".into());
            list.len() - 1
        }
        Some(_) => 0,
    };
    let index_new = list.len();
    list.push("--New--".into());
    let index_back = list.len();
    list.push("--Back--".into());

    let list = List::new(list);
    let list = list
        .highlight_style(Style::default().add_modifier(Modifier::BOLD))
        .highlight_symbol("> ");

    loop {
        let key = menu::navigate(terminal, &list, &mut list_state, None)?;
        match key {
            KeyCode::Char(' ') | KeyCode::Enter => match list_state.selected() {
                None => break,
                Some(selected) => {
                    if selected == index_back {
                        break;
                    } else if selected == index_private && user.is_none() {
                        users_list(terminal, directory)?;
                    } else if selected == index_new {
                    } else {
                    }
                }
            },
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => {
                break;
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn main(terminal: &mut DefaultTerminal) -> Result<()> {
    let directory = DIRECTORY.get().unwrap();
    codes_list(terminal, directory, None)?;
    Ok(())
}
