//! The process that runs the Lisp routines of a drawing (ADR-0005): this program, started again with the
//! argument [`HOST`]. A routine that fails or hangs there cannot reach the window.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::Duration;

use draftbuilder_commands::interaction::{Received, RoutineProcess};
use draftbuilder_commands::routine::MAX_REQUEST_BYTES;

/// The first argument of the process that runs routines.
pub const HOST: &str = "lisp-host";

/// The process and the lines it wrote.
struct Host {
    child: Child,
    input: ChildStdin,
    lines: Receiver<Vec<u8>>,
}

impl Drop for Host {
    fn drop(&mut self) {
        // It may have ended by itself.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl RoutineProcess for Host {
    fn send(&mut self, line: &str) -> std::io::Result<()> {
        writeln!(self.input, "{line}")?;
        self.input.flush()
    }

    fn receive(&mut self, wait: Duration) -> Received {
        match self.lines.recv_timeout(wait) {
            Ok(line) => Received::Line(line),
            Err(RecvTimeoutError::Timeout) => Received::Nothing,
            Err(RecvTimeoutError::Disconnected) => Received::Ended,
        }
    }
}

/// Starts the process.
///
/// # Errors
///
/// When the program cannot be started again.
pub fn start() -> std::io::Result<Box<dyn RoutineProcess>> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg(HOST)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(std::io::ErrorKind::BrokenPipe.into());
    };
    let (sender, lines) = sync_channel(1);
    let host = Host {
        child,
        input,
        lines,
    };
    std::thread::Builder::new().spawn(move || {
        let mut output = BufReader::new(output);
        loop {
            let mut line = Vec::new();
            let read = output
                .by_ref()
                .take(MAX_REQUEST_BYTES)
                .read_until(b'\n', &mut line);
            // A line that is cut short is the end too: the process is gone, or sends too much.
            if read.is_err() || line.last() != Some(&b'\n') || sender.send(line).is_err() {
                break;
            }
        }
    })?;
    Ok(Box::new(host))
}
