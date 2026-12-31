//! Sends real signals. Each test runs its program in a process of its own, because a signal concerns the
//! whole process.
#![cfg(any(target_os = "linux", target_os = "macos", windows))]

use hokuchi_runtime::on_stop_signal;
use std::{
    env,
    io::{self, BufRead, BufReader, Lines},
    panic,
    process::{Child, ChildStdout, Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};
#[cfg(windows)]
use std::{fs, time::Instant};

const PROGRAM: &str = "HOKUCHI_TEST_PROGRAM";
/// The file for the messages of a program without another output.
#[cfg(windows)]
const FILE: &str = "HOKUCHI_TEST_FILE";

/// The signals of a test, and the exit code of a second one. A process of its own group gets no Ctrl+C on Windows.
#[cfg(unix)]
const SIGNALS: [(&str, i32); 2] = [("TERM", 143), ("INT", 130)];
#[cfg(windows)]
const SIGNALS: [(&str, i32); 1] = [("BREAK", CONTROL_C_EXIT)];
/// `STATUS_CONTROL_C_EXIT`
#[cfg(windows)]
const CONTROL_C_EXIT: i32 = 0xc000_013a_u32 as i32;

/// Another process that runs one of the programs below.
struct Program {
    child: Child,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Program {
    fn start(name: &str) -> io::Result<Self> {
        let mut command = Command::new(env::current_exe()?);
        command.args(["--exact", "programs", "--nocapture", "--ignored"]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
            command.creation_flags(CREATE_NEW_PROCESS_GROUP);
        }
        Self::spawn(command, name)
    }

    fn spawn(mut command: Command, name: &str) -> io::Result<Self> {
        let mut child = command.env(PROGRAM, name).stdout(Stdio::piped()).spawn()?;
        let output = child.stdout.take().expect("a pipe");
        let lines = BufReader::new(output).lines();
        Ok(Self { child, lines })
    }

    /// Waits until the program prints this line.
    fn wait_for(&mut self, line: &str) -> io::Result<()> {
        for found in &mut self.lines {
            if found?.ends_with(line) {
                return Ok(());
            }
        }
        panic!("the program ended before it printed {line}");
    }

    #[cfg(unix)]
    fn send(&self, signal: &str) -> io::Result<()> {
        let id = self.child.id().to_string();
        let status = Command::new("kill").args(["-s", signal, &id]).status()?;
        assert!(status.success());
        Ok(())
    }

    #[cfg(windows)]
    fn send(&self, _signal: &str) -> io::Result<()> {
        const CTRL_BREAK_EVENT: u32 = 1;
        #[link(name = "kernel32", kind = "raw-dylib")]
        unsafe extern "system" {
            safe fn GenerateConsoleCtrlEvent(event: u32, group: u32) -> i32;
        }
        match GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, self.child.id()) {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }

    fn end(mut self) -> io::Result<ExitStatus> {
        self.child.wait()
    }
}

/// The other tests start this one with the name of a program.
#[test]
#[ignore = "only the other tests run it"]
fn programs() -> io::Result<()> {
    let program = env::var(PROGRAM).unwrap_or_default();
    #[cfg(windows)]
    if program == "ignore and hang" {
        assert_ne!(SetConsoleCtrlHandler(ignore, 1), 0);
    }
    #[cfg(windows)]
    if program == "own handler" {
        assert_ne!(SetConsoleCtrlHandler(exit_with_7, 1), 0);
    }
    let (sender, receiver) = mpsc::channel();
    let other = sender.clone();
    let signal = on_stop_signal(move || sender.send("first").expect("a receiver"))?;
    let other_signal = on_stop_signal(move || other.send("second").expect("a receiver"))?;
    match program.as_str() {
        "stop" => {
            println!("ready");
            assert_eq!(receiver.recv(), Ok("first"));
            assert_eq!(receiver.recv(), Ok("second"));
            println!("stopping");
            let (sender, receiver) = mpsc::channel();
            let late = on_stop_signal(move || sender.send(()).expect("a receiver"))?;
            assert_eq!(receiver.try_recv(), Ok(()));
            let panics = panic::catch_unwind(|| on_stop_signal(|| panic!("a late action panics")));
            assert!(panics.is_err());
            drop((signal, other_signal, late));
            // Everything begins again after the last action.
            let (sender, receiver) = mpsc::channel();
            let again = on_stop_signal(move || sender.send(()).expect("a receiver"))?;
            assert!(receiver.try_recv().is_err());
            println!("again");
            assert_eq!(receiver.recv(), Ok(()));
            drop(again);
        }
        "hang" | "ignore and hang" => {
            println!("ready");
            assert!(receiver.recv().is_ok());
            println!("stopping");
            thread::sleep(Duration::from_secs(5));
        }
        "busy" => {
            let _panics = on_stop_signal(|| panic!("an action panics on purpose"))?;
            let _blocks = on_stop_signal(|| {
                println!("stopping");
                thread::sleep(Duration::from_secs(5));
            })?;
            println!("ready");
            thread::sleep(Duration::from_secs(5));
        }
        #[cfg(windows)]
        "window" => {
            let file = env::var_os(FILE).expect("a file");
            fs::write(&file, GetConsoleWindow().to_string())?;
            assert!(receiver.recv().is_ok());
            fs::write(&file, "stopping")?;
            // The system would end the process at once if the handler returned.
            thread::sleep(Duration::from_millis(500));
            fs::write(&file, "end")?;
        }
        "one left" => {
            // An action can own another one.
            drop(on_stop_signal(move || drop(signal))?);
            println!("ready");
            assert_eq!(receiver.recv(), Ok("second"));
        }
        _ => {
            drop((signal, other_signal));
            println!("ready");
            thread::sleep(Duration::from_millis(500));
        }
    }
    println!("end");
    Ok(())
}

#[test]
fn the_first_signal_runs_every_action() -> io::Result<()> {
    for (signal, _) in SIGNALS {
        let mut program = Program::start("stop")?;
        program.wait_for("ready")?;
        program.send(signal)?;
        program.wait_for("stopping")?;
        program.wait_for("again")?;
        program.send(signal)?;
        program.wait_for("end")?;
        assert!(program.end()?.success());
    }
    Ok(())
}

#[test]
fn the_second_signal_ends_the_process_at_once() -> io::Result<()> {
    for (signal, code) in SIGNALS {
        let mut program = Program::start("hang")?;
        program.wait_for("ready")?;
        program.send(SIGNALS[SIGNALS.len() - 1].0)?;
        program.wait_for("stopping")?;
        program.send(signal)?;
        assert_eq!(program.end()?.code(), Some(code));
    }
    Ok(())
}

#[test]
fn an_action_that_panics_or_blocks_does_not_hold_the_signals_up() -> io::Result<()> {
    let mut program = Program::start("busy")?;
    program.wait_for("ready")?;
    let (signal, code) = SIGNALS[0];
    program.send(signal)?;
    program.wait_for("stopping")?;
    program.send(signal)?;
    assert_eq!(program.end()?.code(), Some(code));
    Ok(())
}

#[test]
fn an_action_that_was_taken_back_does_not_run() -> io::Result<()> {
    let mut program = Program::start("one left")?;
    program.wait_for("ready")?;
    program.send(SIGNALS[0].0)?;
    assert!(program.end()?.success());
    Ok(())
}

#[cfg(unix)]
#[test]
fn signals_do_what_they_did_before_after_the_last_action() -> io::Result<()> {
    use std::os::unix::process::ExitStatusExt;

    for (signal, number) in [("TERM", 15), ("INT", 2)] {
        let mut program = Program::start("done")?;
        program.wait_for("ready")?;
        program.send(signal)?;
        assert_eq!(program.end()?.signal(), Some(number));

        // The shell makes the process ignore the signals.
        let mut command = Command::new("sh");
        let script = r#"trap '' TERM INT; exec "$0" --exact programs --nocapture --ignored"#;
        command.args(["-c", script]).arg(env::current_exe()?);
        let mut program = Program::spawn(command, "done")?;
        program.wait_for("ready")?;
        program.send(signal)?;
        assert!(program.end()?.success());
    }
    Ok(())
}

#[cfg(windows)]
#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    safe fn SetConsoleCtrlHandler(handler: extern "system" fn(u32) -> i32, is_added: i32) -> i32;
    safe fn GetConsoleWindow() -> isize;
}

#[cfg(windows)]
#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    safe fn PostMessageW(window: isize, message: u32, first: usize, second: isize) -> i32;
}

#[cfg(windows)]
extern "system" fn exit_with_7(_event: u32) -> i32 {
    std::process::exit(7);
}

#[cfg(windows)]
extern "system" fn ignore(_event: u32) -> i32 {
    1
}

#[cfg(windows)]
#[test]
fn a_handler_of_the_program_cannot_ignore_the_second_signal() -> io::Result<()> {
    let mut program = Program::start("ignore and hang")?;
    program.wait_for("ready")?;
    program.send("BREAK")?;
    program.wait_for("stopping")?;
    program.send("BREAK")?;
    assert_eq!(program.end()?.code(), Some(CONTROL_C_EXIT));
    Ok(())
}

#[cfg(windows)]
#[test]
fn a_signal_does_what_it_did_before_after_the_last_action() -> io::Result<()> {
    for (name, code) in [("done", CONTROL_C_EXIT), ("own handler", 7)] {
        let mut program = Program::start(name)?;
        program.wait_for("ready")?;
        program.send("BREAK")?;
        assert_eq!(program.end()?.code(), Some(code));
    }
    Ok(())
}

/// Asks again and again for a value, until it is there. Three calls end before nextest stops the test.
#[cfg(windows)]
#[track_caller]
fn wait_for_some<T>(get: impl Fn() -> Option<T>) -> T {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        if let Some(value) = get() {
            return value;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("nothing after 2 seconds");
}

#[cfg(windows)]
#[test]
fn a_program_can_end_itself_after_somebody_closed_its_window() -> io::Result<()> {
    const WM_CLOSE: u32 = 0x10;

    let file = env::temp_dir().join(format!("hokuchi-window-{}", std::process::id()));
    let read = || fs::read_to_string(&file).unwrap_or_default();
    // Only `conhost` itself makes a real window. A new console can belong to Windows Terminal, whose programs
    // get no message. The program has no other output than this window, so it writes into a file.
    let mut child = Command::new("conhost.exe")
        .arg(env::current_exe()?)
        .args(["--exact", "programs", "--nocapture", "--ignored"])
        .envs([(PROGRAM, "window".as_ref()), (FILE, file.as_os_str())])
        .spawn()?;
    let window = wait_for_some(|| read().parse().ok());
    assert_ne!(window, 0);
    assert_ne!(PostMessageW(window, WM_CLOSE, 0, 0), 0);
    wait_for_some(|| (read() != window.to_string()).then_some(()));
    wait_for_some(|| (read() == "end").then_some(()));
    child.wait()?;
    fs::remove_file(&file)
}
