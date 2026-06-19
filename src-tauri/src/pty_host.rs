use std::io::{Read, Write};
use std::sync::Arc;
use parking_lot::Mutex;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};

/// One embedded terminal session. Owns the PTY pair, a reader thread that
/// fans bytes to `on_data`, and a waiter thread that calls `on_exit`. Writes
/// and resizes are forwarded to the master.
pub struct PtyHost {
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn portable_pty::MasterPty + Send>>,
}

impl PtyHost {
    pub fn spawn(
        exe: &str,
        args: &[String],
        cwd: &str,
        env: &[(String, String)],
        cols: u16,
        rows: u16,
        on_data: impl Fn(Vec<u8>) + Send + 'static,
        on_exit: impl FnOnce(i32) + Send + 'static,
    ) -> anyhow::Result<Arc<PtyHost>> {
        let pty = native_pty_system();
        let pair = pty.openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;

        let mut cmd = CommandBuilder::new(exe);
        for a in args { cmd.arg(a); }
        cmd.cwd(cwd);
        for (k, v) in env { cmd.env(k, v); }

        let mut child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave); // close slave in parent so EOF propagates on exit

        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        let host = Arc::new(PtyHost {
            writer: Mutex::new(writer),
            master: Mutex::new(pair.master),
        });

        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => on_data(buf[..n].to_vec()),
                }
            }
        });

        std::thread::spawn(move || {
            let code = child.wait().map(|s| s.exit_code() as i32).unwrap_or(-1);
            on_exit(code);
        });

        Ok(host)
    }

    pub fn write_input(&self, data: &[u8]) {
        let mut w = self.writer.lock();
        let _ = w.write_all(data);
        let _ = w.flush();
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.master.lock().resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn spawns_and_streams_output() {
        // Cross-platform: `cmd /C echo` on Windows, `/bin/echo` elsewhere.
        let (exe, args): (&str, Vec<String>) = if cfg!(windows) {
            ("cmd", vec!["/C".into(), "echo".into(), "helm-pty".into()])
        } else {
            ("/bin/echo", vec!["helm-pty".into()])
        };
        let (tx, rx) = channel::<Vec<u8>>();
        let (etx, erx) = channel::<i32>();
        let _host = PtyHost::spawn(exe, &args, ".", &[], 80, 24,
            move |d| { let _ = tx.send(d); },
            move |c| { let _ = etx.send(c); },
        ).unwrap();

        let mut got = Vec::new();
        while let Ok(chunk) = rx.recv_timeout(Duration::from_secs(5)) {
            got.extend_from_slice(&chunk);
            if String::from_utf8_lossy(&got).contains("helm-pty") { break; }
        }
        assert!(String::from_utf8_lossy(&got).contains("helm-pty"));
        assert_eq!(erx.recv_timeout(Duration::from_secs(5)).unwrap(), 0);
    }
}
