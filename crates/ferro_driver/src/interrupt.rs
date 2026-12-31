//! What a command must not leave behind when it is interrupted: the
//! processes it started and its temporary directories.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Mutex, MutexGuard, mpsc};
use std::time::Duration;

/// Everything there is to clean up. An interrupt takes the lock for good:
/// nothing new starts then, and nobody mistakes a process it killed for one
/// that failed by itself.
static LEFT: Mutex<Left> = Mutex::new(Left {
    children: vec![],
    dirs: vec![],
});

struct Left {
    children: Vec<Child>,
    dirs: Vec<PathBuf>,
}

fn left() -> MutexGuard<'static, Left> {
    LEFT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Creates the directory `dir`, which an interrupt removes.
pub(crate) fn create_dir(dir: &Path) -> io::Result<()> {
    let mut left = left();
    left.dirs.push(dir.to_path_buf());
    std::fs::create_dir_all(dir)
}

/// Removes a directory that `temp_dir` made.
pub fn remove_dir(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
    left().dirs.retain(|d| d != dir);
}

/// Runs `cmd` to its end, with an empty standard input. Returns what it
/// wrote to its standard output and error, in the order it was written. An
/// interrupt kills it.
pub fn run(cmd: Command) -> io::Result<(ExitStatus, Vec<u8>)> {
    let ran = run_for(cmd, None)?;
    Ok((ran.status, ran.output))
}

/// How a command that `run_for` ran ended.
pub struct Ran {
    pub status: ExitStatus,
    /// What it wrote to its standard output and error.
    pub output: Vec<u8>,
    /// Whether it was killed because it ran for too long.
    pub timed_out: bool,
}

/// Like `run`, but kills the command if it runs for longer than `limit`.
pub fn run_for(mut cmd: Command, limit: Option<Duration>) -> io::Result<Ran> {
    let (mut reader, writer) = io::pipe()?;
    cmd.stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer);
    #[cfg(unix)]
    signals::start_group(&mut cmd);
    let id = {
        let mut left = left();
        let child = cmd.spawn()?;
        let id = child.id();
        left.children.push(child);
        id
    };
    // `cmd` holds the other end of the pipe, which would never close.
    drop(cmd);
    let mut output = vec![];
    let (done, finished) = mpsc::channel();
    let (read, timed_out) = std::thread::scope(|scope| {
        let reading = scope.spawn(|| {
            let read = reader.read_to_end(&mut output);
            let _ = done.send(());
            read
        });
        // The output closes when the command ends.
        let timed_out = limit.is_some_and(|limit| {
            let late = finished.recv_timeout(limit) == Err(mpsc::RecvTimeoutError::Timeout);
            if late {
                kill(id);
            }
            late
        });
        (reading.join().expect("reading doesn't panic"), timed_out)
    });
    let mut left = left();
    let at = left.children.iter().position(|c| c.id() == id);
    let mut child = left
        .children
        .swap_remove(at.expect("a child is removed once"));
    // It has closed its output, so this doesn't hold up the others.
    let status = child.wait()?;
    read?;
    Ok(Ran {
        status,
        output,
        timed_out,
    })
}

/// Kills the process `id` that `run_for` started, and what it started in
/// turn if it has a group of its own. It hasn't been waited for yet.
fn kill(id: u32) {
    let mut left = left();
    #[cfg(unix)]
    if signals::kill_group(id) {
        return;
    }
    if let Some(child) = left.children.iter_mut().find(|c| c.id() == id) {
        let _ = child.kill();
    }
}

/// From now on, a signal that asks `ferro` to stop cleans up before it does.
/// Without this, or on systems without such signals, it ends at once.
pub fn clean_up_on_signals() -> io::Result<()> {
    #[cfg(unix)]
    signals::watch()?;
    Ok(())
}

#[cfg(unix)]
mod signals {
    use std::ffi::c_void;
    use std::io::{self, Read};
    use std::os::fd::IntoRawFd;
    use std::os::unix::process::CommandExt;
    use std::process::Command;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::time::Duration;

    /// SIGHUP, SIGINT, SIGQUIT and SIGTERM: the terminal was closed, Ctrl-C,
    /// Ctrl-\ and `kill`. They have these numbers on every Unix.
    const STOP: [i32; 4] = [1, 2, 3, 15];
    const SIGKILL: i32 = 9;
    const SIG_DFL: usize = 0;
    const SIG_IGN: usize = 1;

    // The standard library links to the C library, but has no names for
    // these functions.
    unsafe extern "C" {
        fn signal(signal: i32, handler: usize) -> usize;
        fn raise(signal: i32) -> i32;
        fn kill(pid: i32, signal: i32) -> i32;
        fn write(fd: i32, buf: *const c_void, len: usize) -> isize;
    }

    /// Where the handler reports signals.
    static REPORT: AtomicI32 = AtomicI32::new(-1);

    /// Hardly anything is allowed in here, so it only wakes the thread that
    /// does the work.
    extern "C" fn on_signal(signal: i32) {
        let byte = signal as u8;
        // SAFETY: `write` may be called in a handler, and gets one byte.
        unsafe { write(REPORT.load(Ordering::Relaxed), (&raw const byte).cast(), 1) };
    }

    pub fn watch() -> io::Result<()> {
        let (mut reader, writer) = io::pipe()?;
        std::thread::Builder::new().spawn(move || {
            let mut byte = [0];
            if reader.read_exact(&mut byte).is_ok() {
                stop(byte[0] as i32);
            }
        })?;
        REPORT.store(writer.into_raw_fd(), Ordering::Relaxed);
        for s in STOP {
            let handler = on_signal as extern "C" fn(i32) as usize;
            // SAFETY: `on_signal` has the type of a handler. A signal that
            // is ignored, as under `nohup`, stays that.
            unsafe {
                if signal(s, handler) == SIG_IGN {
                    signal(s, SIG_IGN);
                }
            }
        }
        Ok(())
    }

    /// Puts the process that `cmd` starts into a group of its own if somebody
    /// watches for signals. Then Ctrl-C in a terminal only reaches `ferro`,
    /// and killing the group ends what the process started as well: `cc` is
    /// only a driver for other programs.
    pub fn start_group(cmd: &mut Command) {
        if REPORT.load(Ordering::Relaxed) != -1 {
            cmd.process_group(0);
        }
    }

    /// Kills the group of the process `id`, if `start_group` gave it one.
    pub fn kill_group(id: u32) -> bool {
        if REPORT.load(Ordering::Relaxed) == -1 {
            return false;
        }
        // SAFETY: the process hasn't been waited for, so the number of its
        // group is still its own.
        unsafe { kill(-(id as i32), SIGKILL) == 0 }
    }

    /// Cleans up, and ends the process the way `signal` would have.
    fn stop(s: i32) -> ! {
        let mut left = super::left();
        for child in &mut left.children {
            // SAFETY: the process hasn't been waited for, so the number of
            // its group is still its own.
            unsafe { kill(-(child.id() as i32), SIGKILL) };
        }
        for child in &mut left.children {
            let _ = child.wait();
        }
        for dir in &left.dirs {
            // The compiler may be writing to it, so that it isn't empty
            // after all.
            for _ in 0..20 {
                let _ = std::fs::remove_dir_all(dir);
                if !dir.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        // SAFETY: the default action of the signal.
        unsafe {
            signal(s, SIG_DFL);
            raise(s);
        }
        std::process::exit(128 + s)
    }
}
