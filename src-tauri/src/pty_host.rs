use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::Arc;
use parking_lot::Mutex;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use uuid::Uuid;

type Sink = Box<dyn Fn(&[u8]) + Send + 'static>;

struct Sizes { cols: u16, rows: u16, local_cols: u16, local_rows: u16 }

/// One embedded terminal session. Fans PTY output to a permanent local sink
/// (the desktop xterm via Tauri events) AND any number of remote subscribers
/// (phones), with a ring buffer for replay and a shared-size policy.
pub struct PtyHost {
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn portable_pty::MasterPty + Send>>,
    subscribers: Mutex<HashMap<Uuid, Sink>>,
    ring: Mutex<Vec<u8>>,
    sizes: Mutex<Sizes>,
}

const RING_CAP: usize = 256 * 1024;

impl PtyHost {
    pub fn spawn(
        exe: &str,
        args: &[String],
        cwd: &str,
        env: &[(String, String)],
        cols: u16,
        rows: u16,
        local_sink: impl Fn(&[u8]) + Send + 'static,
        on_exit: impl FnOnce(i32) + Send + 'static,
    ) -> anyhow::Result<Arc<PtyHost>> {
        let pty = native_pty_system();
        let pair = pty.openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;

        let mut cmd = CommandBuilder::new(exe);
        for a in args { cmd.arg(a); }
        cmd.cwd(cwd);
        for (k, v) in env { cmd.env(k, v); }

        let mut child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        let host = Arc::new(PtyHost {
            writer: Mutex::new(writer),
            master: Mutex::new(pair.master),
            subscribers: Mutex::new(HashMap::new()),
            ring: Mutex::new(Vec::new()),
            sizes: Mutex::new(Sizes { cols, rows, local_cols: cols, local_rows: rows }),
        });

        let local_sink: Sink = Box::new(local_sink);
        let reader_host = host.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let bytes = &buf[..n];
                        local_sink(bytes);
                        {
                            let mut ring = reader_host.ring.lock();
                            ring.extend_from_slice(bytes);
                            let overflow = ring.len().saturating_sub(RING_CAP);
                            if overflow > 0 { ring.drain(0..overflow); }
                        }
                        let subs = reader_host.subscribers.lock();
                        for sink in subs.values() { sink(bytes); }
                    }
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

    /// Subscribe a remote consumer; immediately replays the ring so it sees
    /// recent context. Returns an id to unsubscribe with.
    pub fn subscribe(&self, sink: impl Fn(&[u8]) + Send + 'static) -> Uuid {
        let id = Uuid::new_v4();
        let snapshot = self.ring.lock().clone();
        let sink: Sink = Box::new(sink);
        if !snapshot.is_empty() { sink(&snapshot); }
        self.subscribers.lock().insert(id, sink);
        id
    }

    pub fn unsubscribe(&self, id: Uuid) {
        let empty = { let mut s = self.subscribers.lock(); s.remove(&id); s.is_empty() };
        if empty {
            let (c, r) = { let s = self.sizes.lock(); (s.local_cols, s.local_rows) };
            self.apply_size(c, r);
        }
    }

    /// Phone resize — owns the PTY size while attached.
    pub fn resize(&self, cols: u16, rows: u16) { self.apply_size(cols, rows); }

    /// Desktop view resize — drives the PTY only when no phone is attached.
    pub fn set_local_size(&self, cols: u16, rows: u16) {
        { let mut s = self.sizes.lock(); s.local_cols = cols.max(1); s.local_rows = rows.max(1); }
        if self.subscribers.lock().is_empty() { self.apply_size(cols, rows); }
    }

    fn apply_size(&self, cols: u16, rows: u16) {
        let (cols, rows) = (cols.clamp(1, 1000), rows.clamp(1, 1000));
        { let mut s = self.sizes.lock(); s.cols = cols; s.rows = rows; }
        let _ = self.master.lock().resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn spawns_streams_and_replays_to_subscriber() {
        let (exe, args): (&str, Vec<String>) = if cfg!(windows) {
            ("cmd", vec!["/C".into(), "echo".into(), "helm-pty".into()])
        } else {
            ("/bin/echo", vec!["helm-pty".into()])
        };
        let (tx, rx) = channel::<Vec<u8>>();
        let (etx, erx) = channel::<i32>();
        let host = PtyHost::spawn(exe, &args, ".", &[], 80, 24,
            move |d| { let _ = tx.send(d.to_vec()); },
            move |c| { let _ = etx.send(c); },
        ).unwrap();

        let mut got = Vec::new();
        while let Ok(chunk) = rx.recv_timeout(Duration::from_secs(5)) {
            got.extend_from_slice(&chunk);
            if String::from_utf8_lossy(&got).contains("helm-pty") { break; }
        }
        assert!(String::from_utf8_lossy(&got).contains("helm-pty"));
        assert_eq!(erx.recv_timeout(Duration::from_secs(5)).unwrap(), 0);

        // A late subscriber still gets the buffered output via ring replay.
        let (stx, srx) = channel::<Vec<u8>>();
        host.subscribe(move |d| { let _ = stx.send(d.to_vec()); });
        let replayed = srx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(String::from_utf8_lossy(&replayed).contains("helm-pty"));
    }
}
