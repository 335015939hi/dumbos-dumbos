use std::ffi::CString;

use crate::ui::dialog;
use crate::ui::menu;
use anyhow::Result;
use anyhow::anyhow;
use chrono::DateTime;
use crossterm::event::KeyCode;
use dumbtool::dumb;
use dumbtool::dumb::secret_code_allowed_chars;
use dumbtool::dumb::verify_chars_secretcode;
use dumbtool::dumbutil::create_code_filename;
use dumbtool::users::DumbUser;
use rand::seq::IndexedRandom;
use ratatui::DefaultTerminal;
use ratatui::style::Modifier;
use ratatui::style::Style;
use ratatui::widgets;
use ratatui::widgets::List;
use ratatui::widgets::ListState;

//defined in dumb.h
const CODE_TYPES: [&str; 10] = [
    "ok",
    "install-this",
    "export-files",
    "import-files",
    "adb-enable",
    "adb-disable",
    "wifi-enable",
    "wifi-disable",
    "singboxadd",
    "singboxdel",
];

fn choose_type(terminal: &mut DefaultTerminal, old_type: &str) -> Result<&'static str> {
    let mut old_selected = 0;
    for i in 0..CODE_TYPES.len() {
        if old_type == CODE_TYPES[i] {
            old_selected = i;
            break;
        }
    }
    let liststate = ListState::default().with_selected(Some(old_selected));
    let liststate = menu::simple(
        terminal,
        "Choose code type",
        &CODE_TYPES.map(String::from).to_vec(),
        liststate,
    )?;
    match liststate.selected() {
        None => Ok(CODE_TYPES[old_selected]),
        Some(s) => Ok(CODE_TYPES[s]),
    }
}

pub fn main(
    terminal: &mut DefaultTerminal,
    directory: &str,
    user: Option<&DumbUser>,
) -> Result<()> {
    let mut want_refresh = true;
    let mut liststate = ListState::default().with_selected(Some(0));
    let mut list = vec![];
    let mut menu = List::new(list);
    let mut code = String::from("");
    let mut codetype = CODE_TYPES[0];
    let mut data: Vec<u8> = vec![];
    let mut expire = (false, true, 0);

    let mut index_code = 0;
    let mut index_codetype = 0;
    let mut index_cancel = 0;
    let mut index_finish = 0;
    let mut index_expire = 0;
    let mut index_expire_value = 0;

    //command-specific things
    let mut index_apkfile = 0;
    let mut index_singbox_source_file = 0;
    let mut index_singbox_name = 0;
    let mut singbox_config_name = String::from("");
    //general-purpose file path for those commands that read
    //from a file
    let mut file_path: String = "".into();

    loop {
        if want_refresh {
            list = vec![];
            index_apkfile = usize::MAX;
            index_singbox_source_file = usize::MAX;
            index_singbox_name = usize::MAX;
            index_expire_value = usize::MAX;

            if code == "" {
                let chars: Vec<char> = secret_code_allowed_chars().chars().collect();
                let mut rng = rand::rng();

                code = (0..32).map(|_| *chars.choose(&mut rng).unwrap()).collect();
            }
            index_code = list.len();
            list.push(format!("code: {code}"));

            index_codetype = list.len();
            list.push(format!("type: {codetype}"));

            if codetype == "install-this" {
                index_apkfile = list.len();
                list.push(format!("path to APK: {file_path}"));
            }

            if codetype == "singboxadd" || codetype == "singboxdel" {
                index_singbox_name = list.len();
                list.push(format!("sing-box config name: {singbox_config_name}"));
                if codetype == "singboxadd" {
                    index_singbox_source_file = list.len();
                    list.push(format!("sing-box config file path: {file_path}"));
                }
            }

            index_expire = list.len();
            list.push(format!(
                "expire type: {}",
                if expire.1 {
                    "default".into()
                } else if expire.0 {
                    "relative".into()
                } else {
                    if expire.2 == 0 {
                        "timestamp (never expire)".into()
                    } else {
                        match DateTime::from_timestamp(expire.2, 0) {
                            None => "timestamp (invalid)".into(),
                            Some(t) => {
                                let t = t.with_timezone(&chrono::Local);
                                t.format("timestamp (%Y-%m-%d %H:%M:%S)").to_string()
                            }
                        }
                    }
                }
            ));
            if !expire.1 {
                index_expire_value = list.len();
                list.push(format!("expire value: {}", expire.2));
            }

            index_finish = list.len();
            list.push("--Finish--".into());

            index_cancel = list.len();
            list.push("--Cancel--".into());

            menu = List::new(list);
            menu = menu
                .highlight_style(Style::default().add_modifier(Modifier::BOLD))
                .highlight_symbol("> ");
            menu = menu.block(
                widgets::Block::default()
                    .title(match user {
                        None => "Creating new code".into(),
                        Some(u) => format!("Creating new code for {}", u.fancyname()),
                    })
                    .borders(widgets::Borders::ALL),
            );

            want_refresh = false;
        }

        let key = menu::navigate(terminal, &menu, &mut liststate, None)?;
        match key {
            KeyCode::Char(' ') | KeyCode::Enter => match liststate.selected() {
                None => break,
                Some(selected) => {
                    if selected == index_cancel {
                        break;
                    } else if selected == index_code {
                        match dialog::input(terminal, Some("editing code name"), None, Some(&code))?
                        {
                            Some(new) => {
                                if !verify_chars_secretcode(&new) {
                                    let _ = dialog::text(
                                        terminal,
                                        &format!("Invalid characters in '{new}'"),
                                        None,
                                    );
                                } else {
                                    code = new;
                                    want_refresh = true;
                                }
                            }
                            None => {}
                        }
                    } else if selected == index_codetype {
                        codetype = choose_type(terminal, codetype)?;
                        want_refresh = true;
                    } else if selected == index_expire {
                        if expire.1 {
                            //default
                            expire.1 = false; //default off
                            expire.0 = true; //relative on
                        } else if expire.0 {
                            //relative
                            expire.0 = false; //relative off, default already off
                        } else {
                            //timestamp
                            expire.1 = true; //default on
                        }
                        want_refresh = true;
                    } else if selected == index_expire_value {
                        let title;
                        let desc;
                        //is it relative? default mode should not see this
                        if expire.0 {
                            title = "Valid for seconds";
                            desc = "The code will be valid for this many seconds after you use it";
                        } else {
                            title = "timestamp";
                            desc = "A Epoch timestamp in seconds after which the code will no longer be valid";
                        }
                        match dialog::input(
                            terminal,
                            Some(title),
                            Some(desc),
                            Some(&format!("{}", expire.2)),
                        )? {
                            None => {}
                            Some(text) => match text.parse::<i64>() {
                                Ok(v) => {
                                    expire.2 = v;
                                    want_refresh = true;
                                }
                                Err(e) => {
                                    let _ = dialog::error(terminal, &e.into());
                                }
                            },
                        }
                    } else if selected == index_apkfile {
                        match dialog::input(
                            terminal,
                            Some("Path to APK file"),
                            None,
                            Some(&file_path),
                        )? {
                            None => {}
                            Some(apk) => match std::fs::read(&apk) {
                                Ok(_) => {
                                    file_path = apk;
                                    want_refresh = true;
                                }
                                Err(e) => {
                                    let _ = dialog::error(terminal, &e.into());
                                }
                            },
                        }
                    } else if selected == index_singbox_source_file {
                        match dialog::input(
                            terminal,
                            Some("Path to sing-box config source file"),
                            None,
                            Some(&file_path),
                        )? {
                            None => {}
                            Some(sboxconf) => match std::fs::read(&sboxconf) {
                                Ok(_) => {
                                    file_path = sboxconf;
                                    want_refresh = true;
                                }
                                Err(e) => {
                                    let _ = dialog::error(terminal, &e.into());
                                }
                            },
                        }
                    } else if selected == index_singbox_name {
                        match dialog::input(
                            terminal,
                            Some("Path to sing-box config source file"),
                            None,
                            Some(&singbox_config_name),
                        )? {
                            Some(name) => {
                                singbox_config_name = name;
                                want_refresh = true;
                            }
                            None => {}
                        }
                    } else if selected == index_finish {
                        let mut make_the_payload = true;
                        if codetype == "install-this" || codetype == "singboxadd" {
                            data = match std::fs::read(&file_path) {
                                Ok(mut d) => {
                                    if codetype == "singboxadd" {
                                        let mut data = CString::new(singbox_config_name.clone())
                                            .unwrap()
                                            .into_bytes_with_nul();
                                        data.append(&mut d);
                                        data
                                    } else {
                                        d
                                    }
                                }
                                Err(e) => {
                                    let _ = dialog::error(terminal, &e.into());
                                    make_the_payload = false;
                                    vec![]
                                }
                            }
                        } else if codetype == "singboxdel" {
                            data = CString::new(singbox_config_name.clone())
                                .unwrap()
                                .into_bytes_with_nul();
                        }

                        if (codetype == "singboxadd" || codetype == "singboxdel")
                            && singbox_config_name == ""
                        {
                            make_the_payload = false;
                            let _ = dialog::error(
                                terminal,
                                &anyhow!("sing-box config name must not be empty"),
                            );
                        }

                        if make_the_payload {
                            match create_payload(directory, &code, user, codetype, expire, &data) {
                                Ok(_) => {
                                    break;
                                }
                                Err(e) => {
                                    let _ = dialog::error(terminal, &e);
                                }
                            }
                        }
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

fn create_payload(
    directory: &str,
    code: &str,
    user: Option<&DumbUser>,
    command: &str,
    expire: (bool, bool, i64),
    data: &Vec<u8>,
) -> Result<()> {
    let mut payload = dumb::create_new()?;

    payload.set_command(&command.into())?;

    if expire.1 {
        //is default
        payload.set_expire_default()?;
    } else if expire.0 {
        //is relative
        payload.set_expire_relative(expire.2)?;
    } else {
        //is absolute
        payload.set_expire_timestamp(expire.2)?;
    }

    if data.len() > 0 {
        payload.set_data(data)?;
    }

    let user = match user {
        Some(u) => u.name(),
        None => &"".into(),
    };
    let payload_path = create_code_filename(&directory.into(), user, &code.into())?;

    payload.write_to_file(&payload_path)?;

    Ok(())
}
