use crate::dumbwebsocket::DumbConnection;
use crate::dumbwebsocket::get_connection;
use crate::ui::dialog;
use crate::ui::menu;
use anyhow::Result;
use anyhow::anyhow;
use anyhow::bail;
use crossterm::event::KeyCode;
use dumbtool::events;
use dumbtool::ipc::{Command, ResponseData};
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
use std::sync::Arc;

fn new_user_dialog(terminal: &mut DefaultTerminal, directory: &String) -> Result<()> {
    let mut fields: Vec<String> = vec![];
    let index_username = fields.len();
    fields.push("Username".into());
    let index_displayname = fields.len();
    fields.push("Display name".into());
    let data = menu::input_list(terminal, &fields)?;
    if let Some(data) = data {
        let username = data[index_username].clone();
        if username.is_empty() {
            bail!("empty username");
        }
        let displayname = if data[index_displayname].is_empty() {
            username.clone()
        } else {
            data[index_displayname].clone()
        };
        let user_arg = if displayname == username {
            username.clone()
        } else {
            format!("{username}/{displayname}")
        };
        match crate::operations::dispatch(
            directory,
            Command::CreateUsers {
                users: vec![user_arg],
            },
        )? {
            ResponseData::Ok => {}
            _ => bail!("unexpected response while creating user"),
        }

        // The creation operation is centralized in dumbserver. Reload the
        // resulting user to obtain the blob needed by the QR display.
        let user = DumbUser::get(directory, &username)??;
        show_user_qr_code(terminal, &user)?;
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
        let mut total_size: u64 = 0;
        for file in filelist {
            let basename = std::path::Path::new(&file).file_name().unwrap_or(file);
            let basename = basename.to_string_lossy().into_owned();

            let filesize = match util::file_size(file) {
                Ok(v) => {
                    total_size += v;
                    humansize::format_size(v, humansize::BINARY)
                }
                Err(e) => format!("{e}"),
            };

            let filetype: String = match std::process::Command::new("file").arg(file).output() {
                Ok(v) if v.status.success() => {
                    let output = String::from_utf8_lossy(&v.stdout).into_owned();
                    let file = file.to_string_lossy().into_owned();
                    output
                        .strip_prefix((file + ": ").as_str())
                        .unwrap_or(output.as_str())
                        .trim()
                        .into()
                }
                Ok(v) => {
                    (String::from_utf8_lossy(&v.stderr) + String::from_utf8_lossy(&v.stdout)).into()
                }
                Err(e) => format!("{e}"),
            };

            fields.push(format!("{basename} ({filesize}) ({filetype})"));
        }
        let total_size = humansize::format_size(total_size, humansize::BINARY);

        // Exclusive upper bound: this remains correct when there are no files.
        let file_count = fields.len();
        let index_back = fields.len();
        fields.push("--Back--".into());

        let key = menu::simple_navigate(
            terminal,
            format!("{user}'s files ({total_size})").as_str(),
            &fields,
            &mut liststate,
            Some("z tries decompress, ↑↓/jk moves, Enter/Space selects, q/Esc returns"),
        )?;
        match key {
            KeyCode::Enter | KeyCode::Char(' ') => match liststate.selected() {
                None => {}
                Some(selected) if selected == index_back => break,
                _ => {}
            },
            KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => break,
            KeyCode::Char('z') | KeyCode::Char('Z') => {
                if let Some(selected) = liststate.selected().filter(|i| *i < file_count) {
                    let file = &filelist[selected];
                    match std::process::Command::new("atool")
                        .arg("-c")
                        .arg(file)
                        .output()
                    {
                        Err(e) => {
                            let _ = dialog::error(terminal, &e.into());
                        }
                        Ok(output) if output.status.success() => {
                            if let Err(e) = fs::write(file, output.stdout) {
                                let _ = dialog::error(terminal, &e.into());
                            }
                        }
                        Ok(mut output) => {
                            let mut text = output.stdout;
                            text.append(&mut output.stderr);
                            let text = String::from_utf8_lossy(&text);
                            let _ = dialog::text(terminal, &text, Some("atool failed"));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn user_details_dialog(terminal: &mut DefaultTerminal, user: &DumbUser) -> Result<()> {
    let mut want_refresh = true;

    let mut fields = vec![];
    let mut menu = List::new(Vec::<String>::new());
    let mut uploaded_filelist_error = false;
    let mut uploaded_filelist = vec![];
    let mut index_uploaded_files = 0;
    let mut index_websocket = 0;
    let mut index_show_qrcode = 0;
    let mut index_back = 0;
    let runtime = tokio::runtime::Runtime::new()?;
    let mut connection: Result<Arc<DumbConnection>> = Err(anyhow!(""));

    let mut liststate = ListState::default().with_selected(Some(0));
    loop {
        if want_refresh {
            fields = vec![];
            fields.push(format!("User:{}", user.name()));
            fields.push(format!("Name:{}", user.fancyname()));

            uploaded_filelist_error = false;
            uploaded_filelist = match user.uploaded_data_files() {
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

            index_uploaded_files = fields.len();
            if uploaded_filelist_error {
                fields.push("Uploaded files reading error".into());
            } else {
                fields.push(format!("Uploaded files ({})", uploaded_filelist.len()));
            }

            index_websocket = fields.len();
            connection = get_connection(user.name());
            let connection_str = match &connection {
                Err(e) => format!("{e}"),
                Ok(c) => {
                    let port = runtime.block_on(c.tcp_port());
                    match port {
                        Some(port) => format!("Connection open on port {port}"),
                        None => format!("Connected"),
                    }
                }
            };
            fields.push(connection_str);

            index_show_qrcode = fields.len();
            fields.push("Show QR code".into());

            index_back = fields.len();
            fields.push("--Back--".into());

            menu = List::new(fields);
            menu = menu
                .highlight_style(Style::default().add_modifier(Modifier::BOLD))
                .highlight_symbol("> ");

            want_refresh = false;
        }

        let key = menu::navigate(terminal, &menu, &mut liststate, None)?;
        match key {
            KeyCode::Char('r') | KeyCode::Char('R') => want_refresh = true,
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => break,

            KeyCode::Char(' ') | KeyCode::Enter => match liststate.selected() {
                None => break,
                Some(selected) => {
                    if selected == index_back {
                        break;
                    } else if selected == index_uploaded_files && !uploaded_filelist_error {
                        user_details_dialog_uploaded_files(
                            terminal,
                            &uploaded_filelist,
                            user.fancyname(),
                        )?;
                    } else if selected == index_show_qrcode {
                        show_user_qr_code(terminal, user)?;
                    } else if selected == index_websocket {
                        match &connection {
                            Ok(connection) => {
                                let port = runtime.block_on(connection.tcp_port());
                                match port {
                                    Some(_) => {
                                        let _ = runtime.block_on(connection.close_tcp());
                                    }
                                    None => {
                                        let _ = runtime.block_on(connection.open_tcp());
                                    }
                                }
                                want_refresh = true;
                            }
                            Err(_) => {}
                        }
                    }
                }
            },
            _ => {}
        }
    }
    Ok(())
}

fn show_user_qr_code(terminal: &mut DefaultTerminal, user: &DumbUser) -> Result<()> {
    let blob = user.get_blob()?;
    let mut command = std::process::Command::new("qrencode");
    command
        .arg("-t")
        .arg("UTF8")
        .arg("-o")
        .arg("-")
        .arg("--")
        .arg(blob);
    crate::ui::main::pause_and_run_cmd(terminal, &mut command, true, true, Some(user.fancyname()))?;
    Ok(())
}

pub fn main(terminal: &mut DefaultTerminal) -> Result<()> {
    let directory = crate::DIRECTORY.get().unwrap();
    let mut state = widgets::ListState::default().with_selected(Some(0));
    loop {
        let users = DumbUser::get_all(directory)?;
        let mut usermenu: Vec<ListItem> = vec![];
        for user in &users {
            let connection = get_connection(user.name());
            let connection_str = match &connection {
                Err(_) => "disconnected",
                Ok(_) => "connected",
            };
            usermenu.push(ListItem::new(format!("{user} {connection_str}")));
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
            KeyCode::Char('q') | KeyCode::Esc => break,
            KeyCode::Enter | KeyCode::Char(' ') => match state.selected() {
                Some(selected) => {
                    if selected == new_user_index {
                        match new_user_dialog(terminal, directory) {
                            Ok(_) => {}
                            Err(e) => dialog::error(terminal, &e)?,
                        }
                    } else if selected == back_index {
                        break;
                    } else if let Some(user) = users.get(selected) {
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
