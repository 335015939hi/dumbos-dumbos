use std::process::ExitStatus;

use crate::ui::menu;
use anyhow::Result;
use crossterm::event::Event;
use crossterm::event::KeyEventKind;
use crossterm::terminal;
use ratatui::DefaultTerminal;
use ratatui::widgets::ListState;

pub fn main() {
    match ratatui::run(app) {
        Ok(_) => {}
        Err(e) => {
            panic!("{e}");
        }
    }
}

fn app(terminal: &mut DefaultTerminal) -> Result<()> {
    let mut state = ListState::default().with_selected(Some(0));
    loop {
        state = menu::simple(
            terminal,
            "DumbOS Server",
            &vec![
                "Manage codes".into(),
                "Manage users".into(),
                "Events log".into(),
                "Shutdown server".into(),
            ],
            state,
        )?;
        match state.selected() {
            Some(selected) => match selected {
                //shutdown option
                3 => break,
                //manage codes option
                0 => {
                    crate::ui::codes::main(terminal)?;
                }
                //manage users
                1 => {
                    crate::ui::users::main(terminal)?;
                }
                //events log
                2 => {
                    crate::ui::events::main(terminal)?;
                }
                //anything else
                _ => {}
            },
            //go back
            None => {}
        }
    }
    Ok(())
}

pub fn pause(terminal: &mut DefaultTerminal) -> Result<()> {
    terminal::disable_raw_mode()?;

    crossterm::execute!(
        terminal.backend_mut(),
        terminal::LeaveAlternateScreen,
        crossterm::cursor::Show
    )?;

    Ok(())
}

pub fn resume(terminal: &mut DefaultTerminal) -> Result<()> {
    terminal::enable_raw_mode()?;

    crossterm::execute!(
        terminal.backend_mut(),
        terminal::EnterAlternateScreen,
        crossterm::cursor::Hide
    )?;

    terminal.clear()?;

    Ok(())
}

pub fn pause_and_run_cmd(
    terminal: &mut DefaultTerminal,
    command: &mut std::process::Command,
    wait_for_keypress: bool,
    clear_screen_first: bool,
    print_some_text: Option<&str>,
) -> Result<ExitStatus> {
    pause(terminal)?;

    if clear_screen_first {
        let _ = clearscreen::clear();
    }

    match print_some_text {
        None => {}
        Some(t) => println!("{t}"),
    }

    let result = command.status();

    if wait_for_keypress {
        println!("");
        println!("Press any key...");
        terminal::enable_raw_mode()?;
        loop {
            match crossterm::event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => break,
                _ => {}
            }
        }
        terminal::disable_raw_mode()?;
    }

    resume(terminal)?;
    Ok(result?)
}
