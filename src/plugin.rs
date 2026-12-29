//! I programmi della cartella `plugin`, avviati una volta e ascoltati finché vivono.

use std::{
    io::{BufRead, BufReader, Write},
    os::windows::io::AsRawHandle,
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{channel, Receiver, Sender},
};

use ims_remote_book::tree::{self, Message, Node, Reader};
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::AllowSetForegroundWindow};

pub struct Plugin {
    pub name: String,
    /// `None` per un ramo che arriva dal server condiviso.
    child: Option<Child>,
    input: Option<ChildStdin>,
    pub inbox: Receiver<Message>,
    pub nodes: Vec<Node>,
    /// L'ultimo albero arrivato, che aspetta il momento buono per essere mostrato.
    pub pending: Option<Vec<Node>>,
    pub alive: bool,
    /// Dal server condiviso: i comandi dati, che aspettano di partire.
    pub orders: Vec<Vec<String>>,
    /// Dal server condiviso: l'altro capo di `inbox`.
    voice: Option<Sender<Message>>,
}

fn programs() -> Vec<PathBuf> {
    let dir = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("plugin")));
    let mut all: Vec<PathBuf> = dir
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")))
        .collect();
    all.sort();
    all
}

/// I plugin partiti, e un avviso per ognuno che non parte.
pub fn start_all(owner: HWND) -> (Vec<Plugin>, Vec<String>) {
    let (mut all, mut bad) = (Vec::new(), Vec::new());
    for path in programs() {
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let owner = (owner as usize).to_string();
        match Command::new(&path).args(["-tree", &owner]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
            Ok(mut child) => {
                let (out, inbox) = channel();
                let input = child.stdin.take();
                if let Some(pipe) = child.stdout.take() {
                    std::thread::spawn(move || {
                        let (mut lines, mut reader, mut buf) = (BufReader::new(pipe), Reader::default(), Vec::new());
                        while matches!(lines.read_until(b'\n', &mut buf), Ok(n) if n > 0) {
                            if let Some(m) = reader.line(&String::from_utf8_lossy(&buf)) {
                                if out.send(m).is_err() {
                                    return;
                                }
                            }
                            buf.clear();
                        }
                    });
                }
                all.push(Plugin { name, child: Some(child), input, inbox, nodes: Vec::new(), pending: None, alive: true, orders: Vec::new(), voice: None });
            }
            Err(e) => bad.push(format!("Il plugin {name} non parte: {e}")),
        }
    }
    (all, bad)
}

impl Plugin {
    pub fn from_server(name: &str) -> Self {
        let (voice, inbox) = channel();
        Self { name: name.into(), child: None, input: None, inbox, nodes: Vec::new(), pending: None, alive: true, orders: Vec::new(), voice: Some(voice) }
    }

    pub fn remote(&self) -> bool {
        self.voice.is_some()
    }

    /// Un messaggio come se l'avesse scritto il plugin.
    pub fn hear(&self, m: Message) {
        if let Some(v) = &self.voice {
            let _ = v.send(m);
        }
    }

    pub fn send(&mut self, fields: &[&str]) {
        let Some(child) = &self.child else {
            return self.orders.push(fields.iter().map(|f| f.to_string()).collect());
        };
        // SAFETY: semplice permesso: i messaggi del plugin devono comparire davanti a noi.
        unsafe { AllowSetForegroundWindow(child.id()) };
        if let Some(i) = &mut self.input {
            let _ = i.write_all(tree::command(fields).as_bytes());
        }
    }

    /// Chiudergli l'ingresso è il segnale di uscire.
    pub fn stop(&mut self) {
        self.input = None;
    }

    /// Aspetta che esca, per lasciargli chiudere i suoi collegamenti; poi lo ferma.
    pub fn wait(&mut self, milliseconds: u32) {
        let Some(child) = &mut self.child else { return };
        // SAFETY: processo figlio nostro, ancora posseduto da `child`.
        let done = unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(child.as_raw_handle(), milliseconds) } == 0;
        if !done {
            let _ = child.kill();
        }
    }
}
