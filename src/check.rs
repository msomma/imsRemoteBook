//! Controlla quali server rispondono, aprendo e chiudendo subito una connessione TCP.

use std::{
    collections::{HashMap, HashSet},
    net::{TcpStream, ToSocketAddrs},
    sync::{
        mpsc::{channel, Receiver, Sender},
        Arc, Mutex,
    },
    time::Duration,
};

pub type Target = (String, u16);

const THREADS: usize = 12;
const TIMEOUT: Duration = Duration::from_secs(3);

pub struct Checker {
    send: Sender<(Target, bool)>,
    receive: Receiver<(Target, bool)>,
    pending: HashSet<Target>,
    pub state: HashMap<Target, bool>,
}

fn answers(t: &Target) -> bool {
    let Ok(list) = (t.0.as_str(), t.1).to_socket_addrs() else { return false };
    list.take(2).any(|a| TcpStream::connect_timeout(&a, TIMEOUT).is_ok())
}

impl Default for Checker {
    fn default() -> Self {
        let (send, receive) = channel();
        Self { send, receive, pending: HashSet::new(), state: HashMap::new() }
    }
}

impl Checker {
    /// Avvia il controllo in secondo piano. Ogni indirizzo si prova una volta sola, anche se è in
    /// più connessioni o è già in corso.
    pub fn start(&mut self, targets: impl IntoIterator<Item = Target>) {
        let new: Vec<Target> = targets.into_iter().filter(|t| self.pending.insert(t.clone())).collect();
        let threads = new.len().min(THREADS);
        let queue = Arc::new(Mutex::new(new));
        for _ in 0..threads {
            let (queue, send) = (queue.clone(), self.send.clone());
            std::thread::spawn(move || loop {
                let next = queue.lock().unwrap_or_else(|e| e.into_inner()).pop();
                let Some(t) = next else { return };
                let ok = answers(&t);
                if send.send((t, ok)).is_err() {
                    return;
                }
            });
        }
    }

    /// Dimentica l'ultimo risultato, così si vede quando arriva quello nuovo.
    pub fn forget(&mut self, targets: &[Target]) {
        for t in targets {
            self.state.remove(t);
        }
    }

    /// Indirizzi il cui stato è cambiato dall'ultima chiamata.
    pub fn collect(&mut self) -> HashSet<Target> {
        let mut changed = HashSet::new();
        while let Ok((t, ok)) = self.receive.try_recv() {
            self.pending.remove(&t);
            if self.state.insert(t.clone(), ok) != Some(ok) {
                changed.insert(t);
            }
        }
        changed
    }
}
