use crate::ui::dialog;
use crate::ui::menu;
use anyhow::Result;
use anyhow::bail;
use crossterm::event::KeyCode;
use dumbtool::events;
use dumbtool::users::DumbUser;
use dumbtool::util;
use ratatui::DefaultTerminal;
use ratatui::style::Modifier;
use ratatui::style::Style;
use ratatui::widgets;
use ratatui::widgets::List;
use ratatui::widgets::ListItem;
use ratatui::widgets::ListState;
use std::ffi::OsString;
use std::fs;

fn new_user_dialog(terminal: &mut DefaultTerminal, directory: &String) -> Result<()> {
    let mut fields: Vec<String> = vec![];
    let index_username = fields.len();
    fields.push("Username".into());
    let index_dispalyname = fields.len();
    fields.push("Display name".into());
    let data = menu::input_list(terminal, &fields)?;
    match data {
        Some(data) => {
            let username = &data[index_username];
            if username.len() == 0 {
                bail!("empty username");
            }
            let mut displayname = &data[index_dispalyname];
            if displayname.len() == 0 {
                displayname = username;
            }
            let user = dumbtool::users::DumbUser::new(directory, username, Some(displayname))?;
            let _ = show_user_qr_code(terminal, &user);
        }
        None => {}
    }
    Ok(())
}

fn user_details_dialog_uploaded_files(
    terminal: &mut DefaultTerminal,
    filelist: &Vec<OsString>,
    user: &String,
) -> Result<()> {
    let mut liststate = ListState::default();

    loop {
        let mut fields: Vec<String> = vec![];
        let index_first_file = fields.len();
        let mut totalsize: u64 = 0;
        for file in filelist {
            let basename = std::path::Path::new(&file).file_name().unwrap_or(file);
            let basename = basename.to_string_lossy().into_owned();

            let filesize = match util::file_size(file) {
                Ok(v) => {
                    totalsize += v;
                    humansize::format_size(v, humansize::BINARY)
                }
                Err(e) => {
                    format!("{e}")
                }
            };

            let filetype: String = match std::process::Command::new("file").arg(file).output() {
                Ok(v) => {
                    if v.status.success() {
                        let v: String = String::from_utf8_lossy(&v.stdout).into();
                        let file = file.to_string_lossy().into_owned();
                        let v = v.strip_prefix((file + ": ").as_str()).unwrap_or(v.as_str());
                        let v = v.trim();
                        v.into()
                    } else {
                        (String::from_utf8_lossy(&v.stderr) + String::from_utf8_lossy(&v.stdout))
                            .into()
                    }
                }
                Err(e) => {
                    format!("{e}")
                }
            };

            let file = format!("{basename} ({filesize}) ({filetype})");
            fields.push(file);
        }
        let index_last_file = fields.len() - 1;

        let totalsize = humansize::format_size(totalsize, humansize::BINARY);

        let index_back = fields.len();
        fields.push("--Back--".into());

        let key = menu::simple_navigate(
            terminal,
            format!("{user}'s files ({totalsize})").as_str(),
            &fields,
            &mut liststate,
            Some("z tries decompress, ↑↓/jk moves, Enter/Space selects, q/Esc returns"),
        )?;
        match key {
            KeyCode::Enter | KeyCode::Char(' ') => match liststate.selected() {
                None => {}
                Some(selected) => {
                    if selected == index_back {
                        break;
                    }
                }
            },
            KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => {
                break;
            }
            KeyCode::Char('z') | KeyCode::Char('Z') => match liststate.selected() {
                None => {}
                Some(selected) => {
                    if selected >= index_first_file && selected <= index_last_file {
                        let file = &filelist[selected - index_first_file];
                        match std::process::Command::new("atool")
                            .arg("-c")
                            .arg(file)
                            .output()
                        {
                            Err(e) => {
                                let _ = dialog::error(terminal, &e.into());
                            }
                            Ok(mut output) => {
                                if output.status.success() {
                                    let output = output.stdout;
                                    match fs::write(file, output) {
                                        Ok(_) => {}
                                        Err(e) => {
                                            let _ = dialog::error(terminal, &e.into());
                                        }
                                    }
                                } else {
                                    let mut text = output.stdout;
                                    text.append(&mut output.stderr);
                                    let text = String::from_utf8_lossy(&text);
                                    let _ = dialog::text(terminal, &text, Some("atool failed"));
                                }
                            }
                        }
                    }
                }
            },
            _ => {}
        }
    }
    Ok(())
}

fn user_details_dialog(terminal: &mut DefaultTerminal, user: &DumbUser) -> Result<()> {
    let mut fields: Vec<String> = vec![];
    fields.push(format!("User:{}", user.name()));
    fields.push(format!("Name:{}", user.fancyname()));

    let mut uploaded_filelist_error = false;
    let uploaded_filelist = match user.uploaded_data_files() {
        Ok(v) => v,
        Err(e) => {
            events::Event::error(
                &format!("retrieving upload filelist for user {}", user.name()),
                &format!("{e}"),
            )
            .dispatch();
            uploaded_filelist_error = true;
            vec!["Error getting list".into()]
        }
    };

    let index_uploaded_files = fields.len();
    if uploaded_filelist_error {
        fields.push("Uploaded files reading error".into());
    } else {
        fields.push(format!("Uploaded files ({})", uploaded_filelist.len()));
    }
    let index_show_qrcode = fields.len();
    fields.push("Show QR code".into());

    let index_back = fields.len();
    fields.push("--Back--".into());

    let mut liststate = ListState::default();

    loop {
        liststate = menu::simple(terminal, "user", &fields, liststate)?;
        match liststate.selected() {
            None => break,
            Some(selected) => {
                if selected == index_back {
                    break;
                } else if selected == index_uploaded_files {
                    if !uploaded_filelist_error {
                        user_details_dialog_uploaded_files(
                            terminal,
                            &uploaded_filelist,
                            user.fancyname(),
                        )?;
                    }
                } else if selected == index_show_qrcode {
                    let _ = show_user_qr_code(terminal, user);
                }
            }
        }
    }
    Ok(())
}

fn show_user_qr_code(terminal: &mut DefaultTerminal, user: &DumbUser) -> Result<()> {
    let blob = user.get_blob()?;
    let mut command = std::process::Command::new("qrencode");
    command.arg("-t").arg("UTF8").arg("-o").arg("-").arg(blob);
    crate::ui::main::pause_and_run_cmd(terminal, &mut command, true)?;
    Ok(())
}

pub fn main(terminal: &mut DefaultTerminal) -> Result<()> {
    let directory = crate::DIRECTORY.get().unwrap();
    let mut state = widgets::ListState::default().with_selected(Some(0));
    loop {
        let users = DumbUser::get_all(&directory)?;
        let mut usermenu: Vec<ListItem> = vec![];
        for user in &users {
            let user = ListItem::new(format!("{user}"));
            usermenu.push(user);
        }
        let new_user_index = usermenu.len();
        usermenu.push(ListItem::new("--Create new user--"));
        let back_index = usermenu.len();
        usermenu.push(ListItem::new("--Back--"));
        let usermenu = List::new(usermenu)
            .highlight_style(Style::default().add_modifier(Modifier::BOLD))
            .highlight_symbol("> ");
        let key = menu::navigate(terminal, &usermenu, &mut state, None)?;
        match key {
            KeyCode::Char('q') | KeyCode::Esc => {
                break;
            }
            KeyCode::Enter | KeyCode::Char(' ') => match state.selected() {
                Some(selected) => {
                    if selected == new_user_index {
                        match new_user_dialog(terminal, directory) {
                            Ok(_) => {}
                            Err(e) => {
                                dialog::error(terminal, &e)?;
                            }
                        }
                    } else if selected == back_index {
                        break;
                    } else {
                        let user = &users[selected];
                        let _ = user_details_dialog(terminal, user);
                    }
                }
                None => {}
            },
            _ => {}
        }
    }
    Ok(())
}
