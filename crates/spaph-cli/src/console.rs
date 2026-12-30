//! Console thread, prompt/OSC shell, editor windows, and shutdown.

use crate::*;

pub(crate) fn osc_stop() -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    state::runtime().osc_stop()
}

pub(crate) fn stdin_stop() -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    state::runtime().stdin_stop()
}

pub(crate) fn save_terminal() {
    #[cfg(unix)]
    unsafe {
        if libc::isatty(0) != 0 {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut t) == 0 {
                state::runtime().set_saved_term(t);
            }
        }
    }
    #[cfg(windows)]
    unsafe {
        use winapi::um::consoleapi::GetConsoleMode;
        use winapi::um::processenv::GetStdHandle;
        use winapi::um::winbase::STD_INPUT_HANDLE;
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        let mut mode = 0;
        if GetConsoleMode(handle, &mut mode) != 0 {
            state::runtime().set_saved_console_mode(mode);
        }
    }
}

pub(crate) fn close_stdin() {
    #[cfg(unix)]
    unsafe {
        libc::close(0);
    }
    #[cfg(windows)]
    unsafe {
        use winapi::um::handleapi::CloseHandle;
        use winapi::um::processenv::GetStdHandle;
        use winapi::um::winbase::STD_INPUT_HANDLE;
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        CloseHandle(handle);
    }
}

pub(crate) fn restore_terminal() {
    #[cfg(unix)]
    unsafe {
        if libc::isatty(0) != 0 {
            if let Some(t) = state::runtime().saved_term() {
                libc::tcsetattr(0, libc::TCSANOW, t);
            } else {
                let _ = std::process::Command::new("stty").arg("sane").status();
            }
        }
    }
    #[cfg(windows)]
    unsafe {
        use winapi::um::consoleapi::SetConsoleMode;
        use winapi::um::processenv::GetStdHandle;
        use winapi::um::winbase::STD_INPUT_HANDLE;
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        if let Some(mode) = state::runtime().saved_console_mode() {
            SetConsoleMode(handle, mode);
        }
    }
}

/// Interval between console-loop passes that service open editor windows (about 60 Hz).
const EDITOR_FRAME: std::time::Duration = std::time::Duration::from_millis(16);

/// The thread that owns the console. Plugins are loaded here, and their editor windows must be
/// created and serviced here too (VST3 in particular is bound to the thread that loaded it).
pub(crate) fn on_console_thread() -> bool {
    state::runtime().on_console_thread()
}

/// Open the editor window of plugin `pid`. Returns at once; the window is serviced by
/// `pump_editors` from the console loop, so the prompt, MIDI and audio keep running.
pub(crate) fn open_editor_window(pid: u32) -> std::result::Result<(), String> {
    if !on_console_thread() {
        return Err("plugin show/hide must be used from the console or a script".into());
    }
    if state::runtime().editors().contains_key(&pid) {
        // Idempotent: opening an already-open editor is a no-op.
        return Ok(());
    }
    let inst = manager()
        .lock()
        .unwrap()
        .get_instance(pid)
        .ok_or_else(|| format!("plugin {} not found", pid))?;
    // The instance lock is held only while the window is created, not while it is open.
    let session = inst
        .lock()
        .unwrap()
        .open_editor_session()
        .map_err(|e| e.to_string())?;
    state::runtime()
        .editors()
        .insert(pid, state::OpenEditor(session));
    Ok(())
}

/// Service every open editor window once. Windows the user has closed are released.
pub(crate) fn pump_editors() {
    let mut map = state::runtime().editors();
    let closed: Vec<u32> = map
        .iter_mut()
        .filter_map(|(id, e)| if e.0.tick() { None } else { Some(*id) })
        .collect();
    for id in closed {
        if let Some(e) = map.remove(&id) {
            e.0.close();
        }
    }
}

/// Close the editor window of plugin `pid`. Returns `false` if no window was open.
pub(crate) fn close_editor_window(pid: u32) -> bool {
    let entry = state::runtime().editors().remove(&pid);
    match entry {
        Some(e) => {
            e.0.close();
            true
        }
        None => false,
    }
}

/// Close every editor window (shutdown and disconnect). Only the console thread may do this;
/// from any other thread the windows are left open and are closed by the console later.
pub(crate) fn close_all_editor_windows() {
    if !on_console_thread() {
        return;
    }
    let all: Vec<state::OpenEditor> = state::runtime().editors().drain().map(|(_, e)| e).collect();
    for e in all {
        e.0.close();
    }
}

/// Join `h`, waiting at most `timeout`. The stdin reader is normally blocked
/// in rustyline's read on the terminal or pipe, and closing stdin from this
/// thread does not wake a blocked read — so an unbounded join hangs every
/// shutdown that did not start from a typed line (web restart, OSC) until
/// the outer shutdown timeout fires. The reader exits promptly when it can
/// respond (its ack-wait polls the stop flag every 100 ms); when it cannot,
/// leave it detached: the process exit that follows terminates it, and
/// `restore_terminal` has already restored the terminal state.
fn join_bounded(h: std::thread::JoinHandle<()>, timeout: std::time::Duration) -> bool {
    spaph_app::run_with_timeout(
        move || {
            let _ = h.join();
        },
        timeout,
    )
}

pub(crate) fn cleanup_connections() {
    tracing::debug!("shutdown: closing editor windows");
    close_all_editor_windows();
    tracing::debug!("shutdown: stopping audio");
    disconnect_all_audio();
    tracing::debug!("shutdown: stopping MIDI");
    disconnect_all_midi();
    tracing::debug!("shutdown: stopping OSC server");
    osc_stop().store(true, std::sync::atomic::Ordering::Relaxed);
    if let Some(h) = state::runtime().osc_thread().take() {
        let _ = h.join();
    }
    stdin_stop().store(true, std::sync::atomic::Ordering::Relaxed);
    close_stdin();
    if let Some(h) = state::runtime().stdin_thread().take()
        && !join_bounded(h, std::time::Duration::from_millis(500))
    {
        tracing::debug!("shutdown: stdin reader still blocked after 500ms; detaching it");
    }
    restore_terminal();
}

/// Seconds allowed for the whole shutdown (stop audio/MIDI/OSC, then unload plugins).
const SHUTDOWN_TIMEOUT_SECS: u64 = 6;

/// Exit code for a web-requested restart (`EX_TEMPFAIL`). The packaged
/// launchers (`start.sh`/`start.bat`) relaunch spaph only on this code, so a
/// plain `quit` (0) or a crash still ends the program.
pub(crate) const RESTART_EXIT_CODE: i32 = 75;

/// Stop everything and unload all plugins, then exit with `code`.
///
/// Plugins are dropped on the console thread, as `plugin unload all` does: a plugin with an
/// open editor (Pianoteq 9) hangs its teardown on any other thread. The remaining shutdown
/// steps run on a helper thread with a timeout, so a hung step cannot freeze the program:
/// after the timeout a warning is printed and the process exits anyway.
pub(crate) fn shutdown(code: i32) -> ! {
    // Editor windows must be closed on the console thread that created them, so do it here
    // rather than inside the timed helper thread below.
    close_all_editor_windows();
    spaph_audio::disarm_all();
    let plugins = manager().lock().unwrap().take_all();
    tracing::debug!("shutdown: unloading {} plugin(s)", plugins.len());
    drop(plugins);
    tracing::debug!("shutdown: plugins unloaded");
    let finished = spaph_app::run_with_timeout(
        || {
            cleanup_connections();
            // Full stop: also drops plugins that were kept only for their links.
            spaph_audio::disarm_all();
            // Stop the output stream before the process exits. With ASIO the driver keeps its
            // callback running until the stream is dropped, which can block at exit.
            tracing::debug!("shutdown: stopping output stream");
            spaph_audio::stop_stream();
            tracing::debug!("shutdown: output stream stopped");
        },
        std::time::Duration::from_secs(SHUTDOWN_TIMEOUT_SECS),
    );
    if finished {
        tracing::debug!("shutdown: complete");
    } else {
        eprintln!(
            "warning: shutdown did not finish within {}s (a plugin may be hung); forcing exit",
            SHUTDOWN_TIMEOUT_SECS
        );
    }
    std::process::exit(code);
}

/// Block until the main thread acknowledges the last command. Returns `false` if the
/// session is ending (ack channel closed or stop requested), so the caller should exit.
pub(crate) fn wait_for_ack(
    ack_rx: &std::sync::mpsc::Receiver<()>,
    stop: &std::sync::atomic::AtomicBool,
) -> bool {
    loop {
        match ack_rx.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(()) => return true,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    return false;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return false,
        }
    }
}

/// A command waiting for the console thread: typed at the prompt, or received over OSC.
struct ConsoleMsg {
    text: String,
    from_osc: bool,
}

/// Run `f` on the console thread and wait for its result.
///
/// Plugin loading and editor windows are owned by the console thread. Web handlers run on
/// Tokio worker threads, so they must hand these operations back to the console instead of
/// loading an instance themselves: a plugin loaded on another thread can get the wrong GUI
/// thread affinity, leaving its editor blank or freezing it.
#[cfg(feature = "web")]
pub(crate) fn run_on_console_thread<T, F>(f: F) -> std::result::Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    if on_console_thread() {
        return Ok(f());
    }
    let (result_tx, result_rx) = std::sync::mpsc::sync_channel(1);
    state::runtime()
        .send_console_job(Box::new(move || {
            let _ = result_tx.send(f());
        }))
        .map_err(|()| "console thread is not running".to_string())?;
    result_rx
        .recv()
        .map_err(|_| "console thread stopped before running the command".to_string())
}

/// True if `line` would end the program (`quit` / `exit` as its first word).
pub(crate) fn is_quit_command(line: &str) -> bool {
    matches!(
        split_args(line).first().map(String::as_str),
        Some("quit") | Some("exit")
    )
}

/// Run a command received over OSC. It runs on the console thread like a typed command, but
/// is non-interactive (see `IN_OSC`), and it cannot end the program.
pub(crate) fn run_osc_line(line: &str) {
    if is_quit_command(line) {
        eprintln!("warning: 'quit' is ignored over OSC");
        return;
    }
    state::execution().set_in_osc(true);
    let _ = run_line(line);
    state::execution().set_in_osc(false);
}

pub(crate) fn run_shell(osc_port: u16) {
    // Start OSC server
    let bind = format!("0.0.0.0:{}", osc_port);
    let stop = osc_stop();
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
    // Console lines and OSC commands both end up on the console thread through this channel:
    // that thread owns the editor windows, so `plugin show/hide/unload` work from OSC too.
    let (msg_tx, msg_rx) = std::sync::mpsc::channel::<ConsoleMsg>();
    // Web requests that need the console thread (plugin load/unload) wait here.
    #[cfg(feature = "web")]
    let job_rx = state::runtime()
        .take_console_job_receiver()
        .expect("console job receiver already taken");
    let osc_tx = msg_tx.clone();
    let handle = std::thread::spawn(move || {
        let on_command = move |cmd: String| {
            let _ = osc_tx.send(ConsoleMsg {
                text: cmd,
                from_osc: true,
            });
        };
        if let Err(e) = spaph_osc::run_server(&bind, on_command, stop.clone()) {
            eprintln!("OSC server error: {}", e);
        }
    });
    *state::runtime().osc_thread() = Some(handle);
    eprintln!("OSC listening on 0.0.0.0:{}", osc_port);

    // Save terminal state before rustyline changes it, so we can restore on exit.
    save_terminal();

    // Readline in a background thread so the main thread is free for the audio stream.
    // Acknowledgements from the main thread: a new prompt is shown only after the previous
    // command has finished, so command output never interleaves with the prompt.
    let (ack_tx, ack_rx) = std::sync::mpsc::channel::<()>();
    let stdin_stop_flag = stdin_stop();
    stdin_stop_flag.store(false, std::sync::atomic::Ordering::Relaxed);
    let handle = std::thread::spawn(move || {
        let mut rl = match DefaultEditor::new() {
            Ok(e) => e,
            Err(e) => {
                eprintln!("readline init failed: {}", e);
                return;
            }
        };
        loop {
            if stdin_stop_flag.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            match rl.readline("spaph> ") {
                Ok(line) => {
                    let _ = rl.add_history_entry(line.as_str());
                    let msg = ConsoleMsg {
                        text: line.trim().to_string(),
                        from_osc: false,
                    };
                    if msg_tx.send(msg).is_err() {
                        break;
                    }
                }
                Err(ReadlineError::Interrupted) | Err(ReadlineError::Eof) => {
                    let _ = msg_tx.send(ConsoleMsg {
                        text: "quit".to_string(),
                        from_osc: false,
                    });
                    break;
                }
                Err(e) => {
                    if !stdin_stop().load(std::sync::atomic::Ordering::Relaxed) {
                        eprintln!("readline error: {}", e);
                    }
                    // The OSC thread also holds a sender, so end the console loop explicitly.
                    let _ = msg_tx.send(ConsoleMsg {
                        text: "quit".to_string(),
                        from_osc: false,
                    });
                    break;
                }
            }
            // Wait for the command to finish before prompting again.
            if !wait_for_ack(&ack_rx, &stdin_stop_flag) {
                break;
            }
        }
        // Dropping rl here restores the terminal (rustyline's Drop).
    });
    *state::runtime().stdin_thread() = Some(handle);

    // Wait for commands, but wake up regularly to service open editor windows. The prompt
    // itself runs on its own thread, so this loop never blocks the console.
    loop {
        // Run web requests before waiting for the next console line, so a prompt sitting
        // idle does not delay them.
        #[cfg(feature = "web")]
        while let Ok(job) = job_rx.try_recv() {
            job();
        }
        match msg_rx.recv_timeout(EDITOR_FRAME) {
            Ok(msg) if msg.from_osc => run_osc_line(&msg.text),
            Ok(msg) => {
                if !run_line(&msg.text) {
                    break;
                }
                let _ = ack_tx.send(());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        #[cfg(feature = "web")]
        while let Ok(job) = job_rx.try_recv() {
            job();
        }
        // A web restart request lands here as a console job that only sets the
        // flag; ending the loop takes the same teardown path as `quit`, and
        // `run_main` turns the flag into RESTART_EXIT_CODE.
        if state::runtime().restart_requested() {
            break;
        }
        pump_editors();
    }
    // Close editor windows on this thread, which created them.
    close_all_editor_windows();
    // Disconnecting the ack channel wakes the reader thread so it exits without needing input.
    drop(ack_tx);
    // Signal the stdin thread to stop and wait briefly for it to restore the terminal.
    stdin_stop().store(true, std::sync::atomic::Ordering::Relaxed);
    restore_terminal();
    // Teardown (including the audio stream) runs in shutdown(), under its timeout.
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quit_detected_as_first_word() {
        assert!(is_quit_command("quit"));
        assert!(is_quit_command("  exit  "));
        assert!(is_quit_command("quit now"));
    }
    #[test]
    fn other_commands_are_not_quit() {
        assert!(!is_quit_command("master 0.5"));
        assert!(!is_quit_command("load quit.spaph"));
        assert!(!is_quit_command(""));
    }
    #[test]
    fn join_bounded_waits_for_a_finished_thread() {
        let h = std::thread::spawn(|| {});
        assert!(join_bounded(h, std::time::Duration::from_secs(5)));
    }
    #[test]
    fn join_bounded_gives_up_on_a_blocked_thread() {
        // Simulates the stdin reader blocked in readline(): join_bounded must
        // return false promptly instead of hanging shutdown for 6s. The
        // detached helper thread stays asleep past the test's exit.
        let h = std::thread::spawn(|| std::thread::sleep(std::time::Duration::from_secs(30)));
        let start = std::time::Instant::now();
        assert!(!join_bounded(h, std::time::Duration::from_millis(50)));
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "bounded join took {:?}",
            start.elapsed()
        );
    }
}
