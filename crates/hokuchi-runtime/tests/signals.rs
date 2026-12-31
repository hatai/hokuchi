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

const PROGRAM: &str = "HOKUCHI_TEST_PROGRAM";

/// The signals of a test, and the exit code of a second one. On Windows, a process of its own group ignores Ctrl+C
/// until `on_stop_signal` ends that.
#[cfg(unix)]
const SIGNALS: [(&str, i32); 2] = [("TERM", 143), ("INT", 130)];
#[cfg(windows)]
const SIGNALS: [(&str, i32); 2] = [("INT", CONTROL_C_EXIT), ("BREAK", CONTROL_C_EXIT)];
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
    fn send(&self, signal: &str) -> io::Result<()> {
        const CTRL_C_EVENT: u32 = 0;
        const CTRL_BREAK_EVENT: u32 = 1;
        #[link(name = "kernel32", kind = "raw-dylib")]
        unsafe extern "system" {
            safe fn GenerateConsoleCtrlEvent(event: u32, group: u32) -> i32;
        }
        let event = if signal == "INT" {
            CTRL_C_EVENT
        } else {
            CTRL_BREAK_EVENT
        };
        match GenerateConsoleCtrlEvent(event, self.child.id()) {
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
