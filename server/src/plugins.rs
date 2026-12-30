//! I programmi della cartella `plugin-server`: che cosa ne vede ogni utente, e il dialogo con loro
//! (descritto in `ims_remote_book::branch`).

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command as Process, Stdio},
    sync::{
        mpsc::{channel, Receiver, Sender},
        Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use ims_remote_book::{
    branch::{Answer, Command, Offer, Offered, ADMIN},
    shared::SEE,
    tree::Node,
};
use serde::Deserialize;
use serde_json::json;

use crate::{
    api::lock,
    model::{granted, Grant, Rights, User},
};

/// Un comando risponde subito; le operazioni lunghe danno l'esito con una nota.
const PATIENCE: Duration = Duration::from_secs(15);
const AGAIN: Duration = Duration::from_secs(5);
const NOTES: usize = 20;

// ---- Permessi --------------------------------------------------------------------------------------

/// Un ramo visto da un utente.
struct View<'a> {
    offer: &'a Offer,
    grants: &'a [Grant],
    user: &'a User,
    at: HashMap<&'a str, &'a Offered>,
}

impl<'a> View<'a> {
    fn new(offer: &'a Offer, grants: &'a [Grant], user: &'a User) -> Self {
        // Il padre deve venire prima: così non esistono cerchi.
        let mut at: HashMap<&str, &Offered> = HashMap::new();
        for n in &offer.nodes {
            if !n.id.is_empty() && !at.contains_key(n.id.as_str()) && (n.parent.is_empty() || at.contains_key(n.parent.as_str())) {
                at.insert(&n.id, n);
            }
        }
        Self { offer, grants, user, at }
    }

    /// Le aree che contengono un nodo, dalla più interna. `moved`: come se quel nodo avesse un altro padre.
    fn path(&self, id: &'a str, moved: &HashMap<&'a str, &'a str>) -> Vec<&'a str> {
        let (mut path, mut cur) = (Vec::new(), id);
        while let Some(n) = self.at.get(cur) {
            if n.area {
                path.push(n.id.as_str());
            }
            cur = moved.get(cur).copied().unwrap_or(&n.parent);
        }
        path
    }

    fn rights(&self, id: &'a str) -> Rights {
        if self.user.admin {
            return self.offer.rights.iter().map(|r| r.0.clone()).chain([ADMIN.to_owned()]).collect();
        }
        granted(self.grants, self.user, &self.path(id, &HashMap::new()))
    }

    /// Un cambio di posto non deve dare a chi lo fa permessi che lì non aveva.
    fn keeps(&self, moved: HashMap<&'a str, &'a str>) -> bool {
        self.user.admin || self.at.values().filter(|n| n.area).all(|n| granted(self.grants, self.user, &self.path(&n.id, &moved)).is_subset(&self.rights(&n.id)))
    }

    fn nodes(&self) -> Vec<Node> {
        let rights: HashMap<&str, Rights> = self.at.keys().map(|id| (*id, self.rights(id))).collect();
        let sees = |id: &str| rights[id].contains(SEE);
        // Di una cartella vietata che ne contiene una permessa si manda solo il nome.
        let mut shown = HashSet::new();
        for id in self.at.keys().filter(|id| sees(id)) {
            let mut cur = *id;
            while let Some(n) = self.at.get(cur).filter(|_| shown.insert(cur)) {
                cur = &n.parent;
            }
        }
        let nodes = self.offer.nodes.iter().filter(|n| self.at.get(n.id.as_str()).is_some_and(|a| std::ptr::eq(*a, *n)) && shown.contains(n.id.as_str()));
        nodes
            .map(|n| {
                let bare = Node { id: n.id.clone(), parent: n.parent.clone(), icon: n.icon.clone(), text: n.text.clone(), ..Default::default() };
                let can = &rights[n.id.as_str()];
                if !can.contains(SEE) {
                    return bare;
                }
                let menu = n.menu.iter().map(|(c, t, right)| {
                    let off = !c.is_empty() && !c.starts_with('-') && !right.is_empty() && !can.contains(right);
                    (if off { format!("-{c}") } else { c.clone() }, t.clone())
                });
                let flags = n.flags.chars().filter(|f| !"mfr".contains(*f) || can.contains(&self.offer.edit)).collect();
                Node { dot: n.dot, flags, menu: menu.collect(), data: n.data.clone(), note: n.note.clone(), bars: n.bars.clone(), ..bare }
            })
            .collect()
    }

    fn check(&self, c: &'a Command) -> Result<(), String> {
        let gone = "La voce non c'è più";
        let n = *self.at.get(c.node.as_str()).filter(|n| self.rights(&n.id).contains(SEE)).ok_or(gone)?;
        let may = |id: &'a str, right: &str| right.is_empty() || self.rights(id).contains(right);
        let deny = || Err(format!("Non hai il permesso di farlo su \"{}\"", n.text));
        let edit = self.offer.edit.as_str();
        match c.command.as_str() {
            "rename" if n.flags.contains('r') => {
                if !may(&n.id, edit) {
                    return deny();
                }
            }
            "move" if n.flags.contains('m') => {
                let to = *c.values.get("to").and_then(|t| self.at.get(t.as_str())).ok_or(gone)?;
                let inside = c.values.get("place").is_some_and(|p| p == "inside") && to.flags.contains('f');
                let parent = if inside || to.parent.is_empty() { to.id.as_str() } else { to.parent.as_str() };
                if !may(&n.id, edit) || !may(parent, edit) || !self.keeps([(n.id.as_str(), parent)].into()) {
                    return deny();
                }
            }
            command => {
                let Some((_, _, right)) = n.menu.iter().find(|m| !command.is_empty() && !command.starts_with('-') && m.0 == command) else {
                    return Err("Adesso questo comando non è possibile".into());
                };
                if !may(&n.id, right) {
                    return deny();
                }
                // Il contenuto di ciò che si elimina passa a chi lo conteneva.
                if command == "delete" {
                    let inside = self.at.values().filter(|x| x.parent == n.id).map(|x| (x.id.as_str(), n.parent.as_str())).collect();
                    if !may(&n.parent, right) || !self.keeps(inside) {
                        return deny();
                    }
                }
            }
        }
        Ok(())
    }
}

/// Ciò che l'utente può vedere di un ramo; vuoto se nulla.
pub fn nodes(offer: &Offer, grants: &[Grant], user: &User) -> Vec<Node> {
    View::new(offer, grants, user).nodes()
}

pub fn check(offer: &Offer, grants: &[Grant], user: &User, c: &Command) -> Result<(), String> {
    View::new(offer, grants, user).check(c)
}

// ---- Dialogo ---------------------------------------------------------------------------------------

#[derive(Default)]
struct Running {
    child: Option<Child>,
    input: Option<ChildStdin>,
    replies: Option<Receiver<Answer>>,
}

#[derive(Default)]
struct Notes {
    last: u64,
    /// (numero, utente, testo)
    all: VecDeque<(u64, String, String)>,
}

pub struct Host {
    pub name: String,
    path: PathBuf,
    /// `None` finché il plugin non ha detto che cosa offre.
    offer: Mutex<Option<Offer>>,
    running: Mutex<Running>,
    /// Un comando per volta: altrimenti un salvataggio vecchio potrebbe coprirne uno nuovo.
    pub turn: Mutex<()>,
    notes: Mutex<Notes>,
    count: Mutex<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Said {
    Tree(Offer),
    Reply(Box<Answer>),
    Note { user: String, text: String },
}

/// I programmi di una cartella, in ordine di nome.
pub fn find(dir: &Path) -> Vec<Host> {
    let runs = |p: &Path| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe"))
    };
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.sort();
    let (good, bad): (Vec<PathBuf>, Vec<PathBuf>) = all.into_iter().partition(|p| runs(p));
    for p in bad.iter().filter(|p| cfg!(unix) && p.is_file()) {
        eprintln!("{} non è eseguibile (chmod +x): lo salto", p.display());
    }
    good.into_iter().map(Host::new).collect()
}

impl Host {
    fn new(path: PathBuf) -> Self {
        // I numeri partono dall'ora: dopo un riavvio sono comunque più alti di prima.
        let last = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        Self {
            name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            path,
            offer: Mutex::default(),
            running: Mutex::default(),
            turn: Mutex::default(),
            notes: Mutex::new(Notes { last, all: VecDeque::new() }),
            count: Mutex::default(),
        }
    }

    pub fn offer(&self) -> Option<Offer> {
        lock(&self.offer).clone()
    }

    /// Le note per un utente dopo quella numero `seen`, e il numero dell'ultima.
    pub fn news(&self, user: &str, seen: u64) -> (Vec<String>, u64) {
        let n = lock(&self.notes);
        (n.all.iter().filter(|x| seen > 0 && x.0 > seen && x.1 == user).map(|x| x.2.clone()).collect(), n.last)
    }

    /// Tiene in vita il plugin, per sempre. `note` riceve utente e testo di ogni esito.
    pub fn keep(&self, load: impl Fn() -> Option<String>, note: impl Fn(&str, &str)) -> ! {
        loop {
            if let Err(e) = self.session(&load, &note) {
                eprintln!("Plugin {}: {e}", self.name);
            }
            *lock(&self.offer) = None;
            self.stop();
            std::thread::sleep(AGAIN);
        }
    }

    fn session(&self, load: &impl Fn() -> Option<String>, note: &impl Fn(&str, &str)) -> Result<(), String> {
        let mut child = Process::new(&self.path).arg("-server").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| format!("non parte: {e}"))?;
        let (mut input, output) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let (out, replies): (Sender<Answer>, _) = channel();
        let kept = load();
        {
            // Prima ciò che aveva conservato, e solo poi i comandi.
            let mut r = lock(&self.running);
            r.child = Some(child);
            write(&mut input, &json!({ "load": kept }))?;
            (r.input, r.replies) = (Some(input), Some(replies));
        }
        let (mut lines, mut buf) = (BufReader::new(output), Vec::new());
        while lines.read_until(b'\n', &mut buf).map_err(|e| e.to_string())? > 0 {
            match serde_json::from_slice(&buf) {
                Ok(Said::Tree(t)) => *lock(&self.offer) = Some(t),
                Ok(Said::Reply(a)) => drop(out.send(*a)),
                Ok(Said::Note { user, text }) => {
                    note(&user, &text);
                    let mut n = lock(&self.notes);
                    n.last += 1;
                    let last = n.last;
                    n.all.push_back((last, user.clone(), text));
                    if n.all.iter().filter(|x| x.1 == user).count() > NOTES {
                        let old = n.all.iter().position(|x| x.1 == user).unwrap();
                        n.all.remove(old);
                    }
                }
                // Il contenuto non si mostra: può esserci una password.
                Err(e) => eprintln!("Plugin {}: riga non riconosciuta (colonna {})", self.name, e.column()),
            }
            buf.clear();
        }
        Err("si è chiuso, lo riavvio".into())
    }

    /// Lo ferma; `keep` lo fa ripartire da ciò che è conservato.
    pub fn stop(&self) {
        let old = std::mem::take(&mut *lock(&self.running));
        drop(old.input);
        if let Some(mut c) = old.child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// Chi chiama ha già controllato i permessi, e tiene `turn`.
    pub fn run(&self, user: &str, c: &Command) -> Result<Answer, String> {
        let n = {
            let mut n = lock(&self.count);
            *n += 1;
            *n
        };
        let sent = {
            let mut r = lock(&self.running);
            let line = json!({ "run": { "n": n, "user": user, "node": c.node, "command": c.command, "values": c.values, "sure": c.sure } });
            r.input.as_mut().ok_or("Il plugin non è in funzione".to_owned()).and_then(|i| write(i, &line)).and(Ok(r.replies.take()))
        };
        let replies = sent?.ok_or("Il plugin non è in funzione")?;
        let end = Instant::now() + PATIENCE;
        let answer = loop {
            match replies.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(a) if a.n == n => break a,
                Ok(_) => {}
                Err(_) => {
                    // Potrebbe finire più tardi e perdere il salvataggio: riparte da ciò che è conservato.
                    self.stop();
                    return Err("Il plugin non ha risposto: controlla se il comando è stato eseguito".into());
                }
            }
        };
        let mut r = lock(&self.running);
        if r.input.is_some() && r.replies.is_none() {
            r.replies = Some(replies);
        }
        drop(r);
        if answer.error.is_empty() { Ok(answer) } else { Err(answer.error) }
    }
}

fn write(input: &mut ChildStdin, line: &serde_json::Value) -> Result<(), String> {
    input.write_all((line.to_string() + "\n").as_bytes()).and_then(|_| input.flush()).map_err(|_| "Il plugin si è chiuso".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, parent: &str, flags: &str, menu: &[(&str, &str)]) -> Offered {
        let menu = menu.iter().map(|(c, r)| (c.to_string(), c.to_string(), r.to_string())).collect();
        let data = vec![("Dato".into(), format!("segreto di {id}"))];
        Offered { id: id.into(), parent: parent.into(), text: id.into(), flags: flags.into(), area: !id.starts_with('m'), menu, data, dot: 2, ..Default::default() }
    }

    /// r > a > (s1 > m1), aa; r > b > s2
    fn offer() -> Offer {
        let folder = [("new", "gestire"), ("delete", "gestire")];
        Offer {
            rights: [SEE, "spegnere", "gestire"].map(|r| (r.to_owned(), r.to_owned())).to_vec(),
            edit: "gestire".into(),
            nodes: vec![
                node("r", "", "f", &[("new", "gestire")]),
                node("a", "r", "mfr", &folder),
                node("s1", "a", "mrt", &[("delete", "gestire")]),
                node("m1", "s1", "", &[("off", "spegnere"), ("-on", "spegnere"), ("", ""), ("ip", ""), ("console", ADMIN)]),
                node("aa", "a", "mfr", &folder),
                node("b", "r", "mfr", &folder),
                node("s2", "b", "mrt", &[("delete", "gestire")]),
                node("orfano", "boh", "", &[]),
            ],
        }
    }

    fn grant(folder: &str, can: &[&str]) -> Grant {
        Grant { who: "anna".into(), folder: folder.into(), can: can.iter().map(|c| c.to_string()).collect() }
    }

    fn anna() -> User {
        User { id: "anna".into(), ..Default::default() }
    }

    fn run(node: &str, command: &str, values: &[(&str, &str)]) -> Command {
        Command { node: node.into(), command: command.into(), values: values.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Default::default() }
    }

    fn ids(n: &[Node]) -> Vec<&str> {
        n.iter().map(|n| n.id.as_str()).collect()
    }

    #[test]
    fn chi_vede_cosa() {
        let (o, anna) = (offer(), anna());
        assert!(nodes(&o, &[], &anna).is_empty());
        let n = nodes(&o, &[grant("s1", &[SEE])], &anna);
        assert_eq!(ids(&n), ["r", "a", "s1", "m1"]);
        // Delle cartelle di passaggio solo il nome.
        assert_eq!((n[1].text.as_str(), n[1].data.len(), n[1].menu.len(), n[1].flags.as_str(), n[1].dot), ("a", 0, 0, "", 0));
        assert_eq!(n[2].flags, "t");
        let menu: Vec<&str> = n[3].menu.iter().map(|m| m.0.as_str()).collect();
        assert_eq!(menu, ["-off", "-on", "", "ip", "-console"]);
        assert!(!serde_json::to_string(&n).unwrap().contains("segreto di a"));
        // Un'eccezione chiude una cartella dentro una aperta.
        let n = nodes(&o, &[grant("r", &[SEE, "gestire"]), grant("a", &[])], &anna);
        assert_eq!(ids(&n), ["r", "b", "s2"]);
        assert_eq!((n[1].flags.as_str(), n[1].menu[0].0.as_str()), ("mfr", "new"));
        let capo = User { admin: true, ..Default::default() };
        let n = nodes(&o, &[], &capo);
        assert_eq!((n.len(), n[3].menu[4].0.as_str()), (7, "console"));
    }

    #[test]
    fn comandi() {
        let (o, anna) = (offer(), anna());
        let see = [grant("r", &[SEE]), grant("a", &[SEE, "spegnere"]), grant("b", &[])];
        let ok = |g: &[Grant], c: Command| check(&o, g, &anna, &c);
        assert!(ok(&see, run("m1", "off", &[])).is_ok() && ok(&see, run("m1", "ip", &[])).is_ok());
        // Spento, senza permesso, riservato, inventato, su qualcosa che non vede o che non c'è.
        for (n, c) in [("m1", "on"), ("m1", "-on"), ("m1", "console"), ("m1", "boh"), ("m1", ""), ("s1", "delete"), ("s1", "rename"), ("m1", "rename"), ("r", "new"), ("orfano", "x"), ("boh", "x")] {
            assert!(ok(&see, run(n, c, &[])).is_err(), "{n} {c}");
        }
        assert_eq!(ok(&see, run("s2", "delete", &[])).unwrap_err(), "La voce non c'è più");
        let capo = User { admin: true, ..Default::default() };
        assert!(check(&o, &[], &capo, &run("m1", "console", &[])).is_ok());
        assert!(check(&o, &[], &capo, &run("s1", "move", &[("to", "b"), ("place", "inside")])).is_ok());
    }

    #[test]
    fn spostare_non_apre_nulla() {
        let (o, anna) = (offer(), anna());
        let g = [grant("a", &[SEE, "gestire"]), grant("b", &[SEE, "gestire", "spegnere"])];
        let mv = |n: &str, to: &str, place: &str| check(&o, &g, &anna, &run(n, "move", &[("to", to), ("place", place)]));
        assert!(mv("s1", "aa", "inside").is_ok());
        assert!(mv("s2", "a", "inside").is_ok());
        // Di là potrebbe spegnere ciò che qui non può.
        assert!(mv("s1", "b", "inside").is_err() && mv("s1", "s2", "after").is_err() && mv("s1", "s2", "inside").is_err());
        // La radice non la gestisce, nemmeno passando accanto a una sua cartella.
        assert!(mv("aa", "r", "inside").is_err() && mv("aa", "b", "before").is_err() && mv("aa", "boh", "inside").is_err());
        assert!(check(&o, &g, &anna, &run("a", "delete", &[])).is_err());
        assert!(check(&o, &g, &anna, &run("aa", "delete", &[])).is_ok());
        // Eliminando la cartella il contenuto erediterebbe di più.
        let g = [grant("r", &[SEE, "gestire", "spegnere"]), grant("a", &[SEE, "gestire"])];
        assert!(check(&o, &g, &anna, &run("a", "delete", &[])).is_err() && check(&o, &g, &anna, &run("b", "delete", &[])).is_ok());
    }

    /// Un plugin finto, fatto con la shell: parte, risponde, muore e riparte.
    #[cfg(unix)]
    #[test]
    fn dialogo() {
        use std::{os::unix::fs::PermissionsExt, sync::Arc};
        let dir = std::env::temp_dir().join(format!("ims-plugin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Finto");
        std::fs::write(&file, "#!/bin/sh\nread a\necho '{\"tree\":{\"rights\":[],\"edit\":\"\",\"nodes\":[]}}'\nread b\necho boh\necho '{\"note\":{\"user\":\"anna\",\"text\":\"fatto\"}}'\ncase \"$a$b\" in *mio*command*) echo '{\"reply\":{\"n\":1,\"status\":\"ok\",\"save\":\"nuovo\"}}';; esac\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.join("appunti.txt"), "").unwrap();
        let mut all = find(&dir);
        assert_eq!(all.len(), 1);
        let host = Arc::new(all.pop().unwrap());
        let (h, notes) = (host.clone(), Arc::new(Mutex::new(Vec::new())));
        let heard = notes.clone();
        std::thread::spawn(move || h.keep(|| Some("mio".into()), |u, t| lock(&heard).push(format!("{u}: {t}"))));
        let wait = |f: &dyn Fn() -> bool| (0..500).any(|_| f() || { std::thread::sleep(Duration::from_millis(10)); false });
        assert!(wait(&|| host.offer().is_some()));
        let start = host.news("anna", 0).1;
        let a = host.run("anna", &run("x", "y", &[])).unwrap();
        assert_eq!((a.outcome.status.as_str(), a.save.as_deref()), ("ok", Some("nuovo")));
        assert_eq!(host.news("anna", start), (vec!["fatto".to_owned()], start + 1));
        assert!(host.news("luca", start).0.is_empty() && *lock(&notes) == ["anna: fatto"]);
        assert!(wait(&|| host.offer().is_none()));
        assert!(host.run("anna", &run("x", "y", &[])).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
