//! Sends real signals. Each test runs its program in a process of its own, because a signal concerns the
//! whole process.
#![cfg(any(target_os = "linux", target_os = "macos"))]

use hokuchi_runtime::on_stop_signal;
use std::{
    env,
    io::{self, BufRead, BufReader, Lines},
    os::unix::process::ExitStatusExt,
    panic,
    process::{Child, ChildStdout, Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

const PROGRAM: &str = "HOKUCHI_TEST_PROGRAM";

/// Another process that runs one of the programs below.
struct Program {
    child: Child,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Program {
    /// Starts a program after a few shell commands.
    fn start(name: &str, setup: &str) -> io::Result<Self> {
        let mut child = Command::new("sh")
            .arg("-c")
            .arg(format!(
                r#"{setup} exec "$0" --exact programs --nocapture --ignored"#
            ))
            .arg(env::current_exe()?)
            .env(PROGRAM, name)
            .stdout(Stdio::piped())
            .spawn()?;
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

    fn send(&self, signal: &str) -> io::Result<()> {
        let id = self.child.id().to_string();
        let status = Command::new("kill").args(["-s", signal, &id]).status()?;
        assert!(status.success());
        Ok(())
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
        "hang" => {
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
    for signal in ["TERM", "INT"] {
        let mut program = Program::start("stop", "")?;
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
    for (signal, code) in [("TERM", 143), ("INT", 130)] {
        let mut program = Program::start("hang", "")?;
        program.wait_for("ready")?;
        program.send("INT")?;
        program.wait_for("stopping")?;
        program.send(signal)?;
        assert_eq!(program.end()?.code(), Some(code));
    }
    Ok(())
}

#[test]
fn an_action_that_panics_or_blocks_does_not_hold_the_signals_up() -> io::Result<()> {
    let mut program = Program::start("busy", "")?;
    program.wait_for("ready")?;
    program.send("TERM")?;
    program.wait_for("stopping")?;
    program.send("TERM")?;
    assert_eq!(program.end()?.code(), Some(143));
    Ok(())
}

#[test]
fn an_action_that_was_taken_back_does_not_run() -> io::Result<()> {
    let mut program = Program::start("one left", "")?;
    program.wait_for("ready")?;
    program.send("TERM")?;
    assert!(program.end()?.success());
    Ok(())
}

#[test]
fn signals_do_what_they_did_before_after_the_last_action() -> io::Result<()> {
    for (signal, number) in [("TERM", 15), ("INT", 2)] {
        let mut program = Program::start("done", "")?;
        program.wait_for("ready")?;
        program.send(signal)?;
        assert_eq!(program.end()?.signal(), Some(number));

        // The shell makes the process ignore the signals.
        let mut program = Program::start("done", "trap '' TERM INT;")?;
        program.wait_for("ready")?;
        program.send(signal)?;
        assert!(program.end()?.success());
    }
    Ok(())
}
