use crate::DIRECTORY;
use crate::ui::codecreatenew;
use crate::ui::dialog;
use crate::ui::menu;
use anyhow::Result;
use anyhow::bail;
use chrono::DateTime;
use crossterm::event::KeyCode;
use dumbtool::dumb::DumbPayload;
use dumbtool::dumbutil::create_code_filename;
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
        None => DumbPayload::get_global_header_only(&directory.into(), &code.into(), None, false),
        Some(user) => {
            DumbPayload::get_private_header_only(&directory.into(), &code.into(), user, false)
        }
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
                        } else if expire.2 == 0 {
                            Color::Magenta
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
                        let time = if expire.2 == 0 {
                            "infinity".into()
                        } else {
                            match DateTime::from_timestamp(expire.2, 0) {
                                None => "Invalid time".into(),
                                Some(t) => {
                                    let t = t.with_timezone(&chrono::Local);
                                    t.format("%Y-%m-%d %H:%M:%S").to_string()
                                }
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
    for user in &user_list {
        let count = DumbPayload::list_private(user).unwrap_or(vec![]).len();
        list.push(format!("{user} ({count})"));
    }
    let mut state = ListState::default().with_selected(Some(0));
    loop {
        state = menu::simple(terminal, "Personal codes", &list, state)?;
        match state.selected() {
            None => break,
            Some(selected) => {
                let user = &user_list[selected];
                codes_list(terminal, directory, Some(user))?;
            }
        }
    }
    Ok(())
}

fn codes_list(
    terminal: &mut DefaultTerminal,
    directory: &String,
    user: Option<&DumbUser>,
) -> Result<()> {
    let mut want_refresh = true;

    let mut codes_list = vec![];
    let mut list_state = ListState::default().with_selected(Some(0));
    let mut list = vec![];
    let mut menu = List::new(list);
    let mut index_new = 0;
    let mut index_back = 0;
    let mut index_private = 0;

    loop {
        if want_refresh {
            codes_list = match user {
                None => DumbPayload::list_global(directory)?,
                Some(user) => DumbPayload::list_private(user)?,
            };
            list = vec![];

            for code in &codes_list {
                list.push(print_payload(directory, user, code));
            }

            index_private = match user {
                None => {
                    list.push("--Personal Codes--".into());
                    list.len() - 1
                }
                Some(_) => 0,
            };
            index_new = list.len();
            list.push("--New--".into());
            index_back = list.len();
            list.push("--Back--".into());

            menu = List::new(list);
            menu = menu
                .highlight_style(Style::default().add_modifier(Modifier::BOLD))
                .highlight_symbol("> ");

            want_refresh = false;
        }

        let key = menu::navigate(terminal, &menu, &mut list_state, None)?;
        match key {
            KeyCode::Char(' ') | KeyCode::Enter => match list_state.selected() {
                None => break,
                Some(selected) => {
                    if selected == index_back {
                        break;
                    } else if selected == index_private && user.is_none() {
                        users_list(terminal, directory)?;
                    } else if selected == index_new {
                        let _ = codecreatenew::main(terminal, directory, user);
                        want_refresh = true;
                    } else {
                        let _ = manage_code(terminal, directory, &codes_list[selected], user);
                        want_refresh = true;
                    }
                }
            },
            KeyCode::Char('r') | KeyCode::Char('R') => want_refresh = true,
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => {
                break;
            }
            _ => {}
        }
    }
    Ok(())
}

fn manage_code(
    terminal: &mut DefaultTerminal,
    directory: &str,
    code: &str,
    user: Option<&DumbUser>,
) -> Result<()> {
    let mut want_refresh = true;
    let mut liststate = ListState::default().with_selected(Some(0));
    let mut list = vec![];
    let mut index_codename = 0;
    let mut menu = List::new(list);
    let mut index_expiry = 0;
    let mut expire;
    let mut index_back = 0;
    let mut index_command = 0;
    let mut index_delete = 0;
    let mut payload_data = vec![];
    let mut index_write_out_data = 0;
    let mut index_read_data_from_file = 0;
    let mut index_qrcode = 0;

    let payload = match user {
        None => DumbPayload::get_global(&directory.into(), &code.into(), None, false)?,
        Some(user) => DumbPayload::get_private(&directory.into(), &code.into(), user, false)?,
    };
    let payload = match payload {
        None => bail!("code {code} not found"),
        Some(p) => p,
    };

    loop {
        if want_refresh {
            list = vec![];

            index_qrcode = list.len();
            list.push("Show QR code".into());

            index_codename = list.len();
            list.push(format!("code: '{code}'"));

            expire = payload.effective_expire().unwrap_or((false, false, 0));
            let expire_str = match expire.0 {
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
            index_expiry = list.len();
            list.push(format!("expire: {expire_str}"));

            index_command = list.len();
            list.push(format!("command: {}", payload.command()?));

            payload_data = payload.data()?;
            list.push(format!("data size: {} bytes", payload_data.len()));

            index_read_data_from_file = list.len();
            list.push("  read data from file".into());

            index_write_out_data = list.len();
            list.push("  write data to file".into());

            index_back = list.len();
            list.push("--Back--".into());

            list.push("".into());

            index_delete = list.len();
            list.push(">>DELETE<<".into());

            menu = List::new(list);
            menu = menu
                .highlight_style(Style::default().add_modifier(Modifier::BOLD))
                .highlight_symbol("> ");

            want_refresh = false;
        }
        let key = menu::navigate(terminal, &menu, &mut liststate, None)?;
        match key {
            KeyCode::Char(' ') | KeyCode::Enter => match liststate.selected() {
                None => break,
                Some(selected) => {
                    if selected == index_codename {
                        let new_name =
                            dialog::input(terminal, Some("editing code name"), None, Some(code))?;
                        match new_name {
                            Some(new_name) => {
                                let user = match user {
                                    None => &"".into(),
                                    Some(u) => u.name(),
                                };
                                let new_path =
                                    create_code_filename(&directory.into(), user, &new_name.into());
                                match new_path {
                                    Ok(new_path) => match payload.write_to_file(&new_path) {
                                        Err(e) => {
                                            //failed to write to file
                                            let _ = dialog::error(terminal, &e.into());
                                        }
                                        Ok(_) => {
                                            match std::fs::remove_file(&payload.source_path) {
                                                Err(e) => {
                                                    //failed to delete old file
                                                    let _ = dialog::error(terminal, &e.into());
                                                }
                                                Ok(_) => {}
                                            }
                                            break;
                                        }
                                    },
                                    Err(e) => {
                                        // bad new path
                                        let _ = dialog::error(terminal, &e.into());
                                    }
                                }
                            }
                            None => {}
                        }
                    } else if selected == index_expiry {
                    } else if selected == index_command {
                    } else if selected == index_read_data_from_file {
                    } else if selected == index_write_out_data {
                    } else if selected == index_qrcode {
                        let mut command = std::process::Command::new("qrencode");
                        command
                            .arg("-t")
                            .arg("UTF8")
                            .arg("-o")
                            .arg("-")
                            .arg("--")
                            .arg(code);
                        crate::ui::main::pause_and_run_cmd(
                            terminal,
                            &mut command,
                            true,
                            true,
                            Some(code),
                        )?;
                    } else if selected == index_delete {
                        if payload.source_path != "" {
                            let _ = std::fs::remove_file(&payload.source_path);
                            break;
                        }
                    } else if selected == index_back {
                        break;
                    }
                }
            },
            KeyCode::Char('r') | KeyCode::Char('R') => want_refresh = true,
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
