//! Il ramo delle connessioni condivise: accesso al server, modifiche, password chieste al momento.

use ims_remote_book::shared::{self, diff, Item, Op, EDIT, READ, USE};

use super::*;
use crate::remote::{Job, Login, Remote, Reply};

const POLL: Duration = Duration::from_secs(20);
const TITLE: &str = "Connessioni condivise";

/// Che cosa fare quando arriva la password.
#[derive(Clone, Copy, PartialEq)]
pub enum After {
    Reconnect(HWND),
    /// In una finestra separata; `true`: su tutti i monitor.
    Window(bool),
    Transfer,
    Copy,
    /// La riga della configurazione da modificare.
    Edit(usize),
}

#[derive(Default)]
pub struct Shared {
    remote: Option<Remote>,
    login: Login,
    remember: bool,
    online: bool,
    admin: bool,
    /// Permessi alla radice.
    can: Vec<String>,
    rev: u64,
    /// L'albero come l'ha mandato il server l'ultima volta.
    base: Vec<Item>,
    /// Modifiche in viaggio: l'albero che hanno prodotto e il numero di `edits` a quel punto.
    sent: Option<(Vec<Item>, u32)>,
    edits: u32,
    waiting: Vec<(usize, After)>,
    next: Option<Instant>,
}

/// `nome`, `nome:porta` o un indirizzo copiato dal browser.
fn split_host(text: &str) -> Option<(String, u16)> {
    let t = text.trim().trim_start_matches("https://").trim_end_matches('/');
    let (host, port) = match t.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (t, shared::PORT),
    };
    (!host.is_empty() && !host.contains(['/', ' ', ':'])).then(|| (host.to_owned(), port))
}

fn what(right: &str) -> &'static str {
    match right {
        EDIT => "modificare questa cartella o connessione",
        shared::DELETE => "eliminare o spostare questa voce",
        READ => "leggere questa password",
        USE => "collegarti a questa connessione",
        _ => "farlo",
    }
}

impl App {
    pub(super) fn is_shared(&self, node: usize) -> bool {
        self.book.borrow().as_ref().is_some_and(|b| b.is_shared(node))
    }

    pub(super) fn is_shared_root(&self, node: usize) -> bool {
        self.book.borrow().as_ref().is_some_and(|b| b.shared == Some(node))
    }

    /// Le voci del menu da spegnere per questo nodo.
    pub(super) fn shared_off(&self, node: usize) -> Vec<u16> {
        let groups: [(&str, &[u16]); 4] = [
            (EDIT, &[NEW, NEW_FOLDER, DUPLICATE, RENAME, SORT, SORT_DOWN, MOVE_UP, MOVE_DOWN]),
            (shared::DELETE, &[DELETE]),
            (USE, &[CONNECT, CONNECT_NEW, CONNECT_WINDOW, CONNECT_MONITORS, TRANSFER]),
            (READ, &[COPY_PASSWORD]),
        ];
        groups.iter().filter(|(r, _)| !self.shared_can(node, r)).flat_map(|(_, ids)| ids.iter().copied()).collect()
    }

    fn shared_can(&self, node: usize, right: &str) -> bool {
        let (book, s) = (self.book.borrow(), self.shared.borrow());
        let Some(b) = book.as_ref().filter(|b| b.is_shared(node)) else { return true };
        if b.shared == Some(node) {
            return right == EDIT && s.can.iter().any(|c| c == right);
        }
        // Una voce appena creata il server non l'ha ancora descritta: deciderà lui.
        s.base.iter().find(|i| i.id == b.id(node)).is_none_or(|i| i.can.iter().any(|c| c == right))
    }

    /// Il server rifiuterebbe comunque: qui si evita di far vedere una modifica che poi sparisce.
    pub(super) fn allowed(&self, node: usize, right: &str) -> bool {
        let ok = self.shared_can(node, right);
        if !ok {
            self.status(&format!("Non hai il permesso di {}", what(right)));
        }
        ok
    }

    // ---- Accesso ---------------------------------------------------------------------------------

    /// All'avvio: rientra da solo se la password è ricordata.
    pub(super) fn shared_begin(&self) {
        let (host, user, cert, secret) = {
            let s = self.settings.borrow();
            (s.shared_host.clone(), s.shared_user.clone(), s.shared_cert.clone(), s.shared_password.clone())
        };
        let Some((host, port)) = split_host(&host) else { return };
        let password = win::unprotect(&secret);
        {
            let mut s = self.shared.borrow_mut();
            s.remember = password.is_some();
            s.login = Login { host, port, user, password: password.clone().unwrap_or_default(), cert };
        }
        self.shared_show();
        if password.is_some() {
            self.shared_connect();
        } else {
            self.status("Per le connessioni condivise fai doppio clic sul loro ramo ed entra");
        }
    }

    fn shared_connect(&self) {
        self.branches_clear();
        let mut s = self.shared.borrow_mut();
        s.remote = Some(Remote::start(s.login.clone()));
        (s.online, s.sent, s.next, s.rev) = (false, None, None, 0);
        s.waiting.clear();
    }

    /// Lascia il ramo com'è, ma smette di parlare con il server.
    fn shared_stop(&self) {
        {
            let mut s = self.shared.borrow_mut();
            (s.remote, s.online, s.sent, s.next) = (None, false, None, None);
            s.waiting.clear();
        }
        self.branches_clear();
        self.shared_show();
    }

    pub(super) fn shared_login(&self, note: &str) {
        let mut form = {
            let (set, s) = (self.settings.borrow(), self.shared.borrow());
            LoginForm { host: set.shared_host.clone(), user: set.shared_user.clone(), password: String::new(), remember: s.remember, note: note.to_owned() }
        };
        let (host, port) = loop {
            if !ask_login(self.main, &mut form) {
                return;
            }
            match split_host(&form.host) {
                Some(h) if !form.user.trim().is_empty() && !form.password.is_empty() => break h,
                Some(_) => form.note = "Scrivi utente e password".into(),
                None => form.note = "Indirizzo non valido: per esempio 192.168.1.10 o server:8443".into(),
            }
        };
        {
            let mut set = self.settings.borrow_mut();
            // Un altro server ha un altro certificato; un altro utente non deve vedere le voci del precedente.
            let other = set.shared_host != form.host.trim();
            if other {
                set.shared_cert.clear();
            }
            if other || set.shared_user != form.user.trim() {
                self.shared.borrow_mut().base.clear();
            }
            (set.shared_host, set.shared_user) = (form.host.trim().to_owned(), form.user.trim().to_owned());
            let cert = set.shared_cert.clone();
            let mut s = self.shared.borrow_mut();
            s.remember = form.remember;
            s.login = Login { host, port, user: set.shared_user.clone(), password: form.password, cert };
        }
        self.shared_remember();
        self.shared_connect();
        self.shared_show();
        self.status("Accesso al server condiviso in corso...");
    }

    fn shared_remember(&self) {
        let (on, password) = {
            let s = self.shared.borrow();
            (s.remember, s.login.password.clone())
        };
        self.settings.borrow_mut().shared_password = if on { win::protect(&password).unwrap_or_default() } else { String::new() };
        self.save_settings();
    }

    pub(super) fn shared_out(&self) {
        let q = "Togliere le connessioni condivise da questo programma?\n\nSul server resta tutto: potrai rientrare quando vuoi.";
        if message(self.main, q, MB_ICONQUESTION | MB_YESNO) != IDYES {
            return;
        }
        {
            let mut s = self.settings.borrow_mut();
            s.shared_host.clear();
            s.shared_password.clear();
            s.shared_cert.clear();
        }
        *self.shared.borrow_mut() = Shared::default();
        self.branches_clear();
        self.save_settings();
        self.shared_show();
    }

    pub(super) fn shared_password(&self) {
        let mut label = "Nuova password, almeno 10 caratteri:";
        loop {
            let Some(new) = ask_password(self.main, "Password del server condiviso", label) else {
                if !self.shared.borrow().online {
                    self.shared_stop();
                }
                return;
            };
            if new.chars().count() < 10 {
                label = "Troppo corta. Nuova password, almeno 10 caratteri:";
                continue;
            }
            if ask_password(self.main, "Password del server condiviso", "Ripeti la nuova password:").is_some_and(|b| b == new) {
                return self.shared_send(Job::Password { new });
            }
            label = "Le due password sono diverse. Nuova password:";
        }
    }

    pub(super) fn shared_admin(&self) {
        let l = self.shared.borrow().login.clone();
        self.report(win::open_url(&format!("https://{}:{}/", l.host, l.port)).map(|_| "Gestione aperta nel browser: l'avviso sul certificato è normale, il server se l'è fatto da sé".into()).map_err(|e| e.to_string()));
    }

    pub(super) fn shared_send(&self, job: Job) {
        if let Some(r) = &self.shared.borrow().remote {
            r.send(job);
        }
    }

    pub(super) fn shared_refresh(&self) {
        self.shared_send(Job::Tree { rev: 0 });
    }

    // ---- Albero ------------------------------------------------------------------------------------

    /// Ricostruisce il ramo da ciò che il server ha mandato l'ultima volta.
    pub(super) fn shared_fill(&self, b: &mut Book) {
        let s = self.shared.borrow();
        let state = match &s.remote {
            Some(_) if s.online => String::new(),
            Some(_) => " (in attesa del server)".into(),
            None => " (non collegato)".into(),
        };
        let items = (!s.login.host.is_empty()).then_some(s.base.as_slice());
        b.set_shared(&format!("{TITLE}{state}"), items);
    }

    fn shared_show(&self) {
        {
            let mut book = self.book.borrow_mut();
            if book.is_none() && self.shared.borrow().login.host.is_empty() {
                return;
            }
            let b = book.get_or_insert_with(Book::empty);
            self.shared_fill(b);
            if let Some(c) = self.current.get().filter(|c| !b.order().contains(c)) {
                // Chi sparisce dal ramo condiviso lascia la scelta al ramo.
                self.current.set(b.shared.filter(|_| b.nodes[c].parent.is_none()));
            }
        }
        self.fill_tree();
        self.fill_props();
    }

    /// Dopo ogni modifica: il file va salvato solo se è cambiato lui, il resto va subito al server.
    pub(super) fn changed(&self) {
        let Some(local) = self.book.borrow().as_ref().map(Book::local_state) else { return };
        let dirty = local != *self.saved.borrow();
        self.set_dirty(dirty);
        self.shared.borrow_mut().edits += 1;
        self.shared_push();
    }

    fn shared_push(&self) {
        let r = {
            let (book, mut s) = (self.book.borrow(), self.shared.borrow_mut());
            let Some(b) = book.as_ref().filter(|b| b.shared.is_some()) else { return };
            if s.sent.is_some() {
                return; // quando torna la risposta si manda il resto
            }
            let now = b.shared_items();
            let ops = diff(&s.base, &now);
            if ops.is_empty() {
                return;
            }
            match (&s.remote, s.online) {
                (Some(r), true) => {
                    r.send(Job::Ops(ops));
                    s.sent = Some((now, s.edits));
                    Ok(())
                }
                _ => Err("Il server condiviso non è raggiungibile: la modifica alle connessioni condivise non è stata fatta"),
            }
        };
        if let Err(e) = r {
            self.shared_show();
            self.report(Err(e.into()));
        }
    }

    /// Le modifiche sono passate. Se nel frattempo ce ne sono state altre, partono adesso.
    fn shared_done(&self, tree: shared::Tree) {
        let more = {
            let (book, mut s) = (self.book.borrow(), self.shared.borrow_mut());
            let Some((then, edits)) = s.sent.take() else { return };
            let now = book.as_ref().filter(|_| edits != s.edits).map(Book::shared_items);
            let mut ops = now.as_ref().map_or(Vec::new(), |n| diff(&then, n));
            for op in &mut ops {
                if let Op::Update { id, rev, .. } = op {
                    *rev = tree.items.iter().find(|i| i.id == *id).map_or(0, |i| i.rev);
                }
            }
            (s.base, s.rev, s.can) = (tree.items.clone(), tree.rev, tree.can.clone());
            match (now, &s.remote) {
                (Some(n), Some(r)) if !ops.is_empty() => {
                    r.send(Job::Ops(ops));
                    s.sent = Some((n, s.edits));
                    true
                }
                _ => false,
            }
        };
        if !more {
            self.shared_show();
            self.status("Modifica salvata sul server condiviso");
        }
    }

    // ---- Password ----------------------------------------------------------------------------------

    /// `true` se per proseguire serve il server: l'azione riparte da sola quando risponde.
    pub(super) fn wait_secret(&self, node: usize, read: bool, after: After) -> bool {
        if self.granted.get() == Some(node) || !self.is_shared(node) {
            return false;
        }
        let id = self.book.borrow().as_ref().map_or(String::new(), |b| b.id(node).to_owned());
        let mut s = self.shared.borrow_mut();
        if s.waiting.contains(&(node, after)) {
            return true;
        }
        s.waiting.push((node, after));
        match &s.remote {
            Some(r) => r.send(Job::Secret { node, id, read }),
            None => {
                drop(s);
                self.shared_secret(node, Err("Non sei collegato al server condiviso: fai doppio clic sul suo ramo".into()));
            }
        }
        true
    }

    pub(super) fn drop_secret(&self, node: usize) {
        if let Some(b) = self.book.borrow_mut().as_mut() {
            b.set_secret(node, HashMap::new());
        }
    }

    fn shared_secret(&self, node: usize, r: Result<HashMap<String, String>, String>) {
        // Le risposte arrivano nell'ordine delle domande.
        let after = {
            let mut s = self.shared.borrow_mut();
            let Some(at) = s.waiting.iter().position(|w| w.0 == node) else { return };
            s.waiting.remove(at).1
        };
        match r {
            Ok(all) => {
                if let Some(b) = self.book.borrow_mut().as_mut() {
                    b.set_secret(node, all);
                }
                self.granted.set(Some(node));
                match after {
                    After::Reconnect(pane) => {
                        let n = self.sessions.borrow().iter().position(|s| s.pane == pane);
                        if let Some(n) = n {
                            self.reconnect(n);
                        }
                    }
                    After::Window(all) => self.connect_window(node, all),
                    After::Transfer => self.transfer(node),
                    After::Copy if self.current.get() == Some(node) => self.copy("Password"),
                    After::Edit(row) if self.current.get() == Some(node) => self.begin_edit(row),
                    After::Copy | After::Edit(_) => {}
                }
                self.granted.set(None);
                // Mentre la si modifica serve ancora: la toglie `end_edit`.
                if self.editor.borrow().is_none() {
                    self.drop_secret(node);
                }
            }
            Err(e) => {
                if let After::Reconnect(pane) = after {
                    let n = self.sessions.borrow().iter().position(|s| s.pane == pane);
                    if let Some(n) = n {
                        self.sessions.borrow_mut()[n].content = Content::Ended(e.clone());
                        self.pane_button(pane, true);
                    }
                    return self.status(&e);
                }
                self.report(Err(e));
            }
        }
    }

    // ---- Risposte del server -------------------------------------------------------------------------

    pub(super) fn shared_tick(&self) {
        self.branches_tick();
        // Un avviso aperto fa girare i messaggi: le risposte aspettano che si chiuda.
        let hold = send(self.tree, TVM_GETEDITCONTROL, 0, 0) != 0 || self.editor.borrow().is_some() || matches!(self.drag.get(), Drag::Node(_) | Drag::Extra(_));
        if hold || self.shared_busy.replace(true) {
            return;
        }
        loop {
            let reply = self.shared.borrow().remote.as_ref().and_then(|r| r.inbox.try_recv().ok());
            let Some(reply) = reply else { break };
            self.shared_reply(reply);
        }
        self.shared_busy.set(false);
        let mut s = self.shared.borrow_mut();
        if s.next.is_some_and(|t| Instant::now() >= t) && s.sent.is_none() {
            s.next = None;
            let rev = if s.online { s.rev } else { 0 };
            if let Some(r) = &s.remote {
                r.send(Job::Tree { rev });
            }
        }
    }

    fn shared_reply(&self, reply: Reply) {
        match reply {
            Reply::Tree(tree) => {
                let first = {
                    let mut s = self.shared.borrow_mut();
                    s.next = Some(Instant::now() + POLL);
                    if s.sent.is_some() {
                        return; // è di prima delle modifiche in viaggio
                    }
                    let first = !s.online;
                    (s.online, s.admin, s.rev, s.can, s.base) = (true, tree.admin, tree.rev, tree.can, tree.items);
                    first
                };
                self.shared_show();
                if first {
                    self.status(&format!("Collegato al server condiviso come {}", tree.user));
                    let root = self.book.borrow().as_ref().and_then(|b| b.shared);
                    self.check_servers(root, false);
                }
            }
            Reply::Done(tree) => self.shared_done(tree),
            Reply::Same => self.shared.borrow_mut().next = Some(Instant::now() + POLL),
            Reply::Offline(e) => {
                let was = {
                    let mut s = self.shared.borrow_mut();
                    s.next = Some(Instant::now() + POLL);
                    std::mem::replace(&mut s.online, false)
                };
                if was {
                    self.shared_show();
                }
                self.status(&e);
            }
            Reply::Refused(e) => {
                self.shared.borrow_mut().sent = None;
                self.shared_show();
                self.shared_refresh();
                self.report(Err(format!("Modifica alle connessioni condivise non fatta.\n\n{e}")));
            }
            Reply::Secret(node, r) => self.shared_secret(node, r),
            Reply::Denied(e) => {
                self.shared_stop();
                self.shared_login(&e);
            }
            Reply::MustChange => {
                message(self.main, "La password che hai usato per il server condiviso è provvisoria: scegline una tua.", MB_ICONINFORMATION);
                self.shared_password();
            }
            Reply::PasswordChanged(Ok(new)) => {
                self.shared.borrow_mut().login.password = new;
                self.shared_remember();
                self.shared_refresh();
                self.status("Password del server condiviso cambiata");
            }
            Reply::PasswordChanged(Err(e)) => {
                self.report(Err(e));
                self.shared_refresh();
            }
            Reply::Cert(seen) => self.shared_cert(seen),
            Reply::Branches(r) => self.branches_reply(r),
            Reply::Command(c, r) => self.branch_done(c, *r),
        }
    }

    fn shared_cert(&self, seen: String) {
        let known = !self.shared.borrow().login.cert.is_empty();
        // Su due righe: tutta in una la finestra la taglia.
        let shown = seen.split_at_checked(48).map_or(seen.clone(), |(a, b)| format!("{a}\n{b}"));
        let (text, flags) = if known {
            (format!("ATTENZIONE: il server condiviso si presenta con un certificato diverso dal solito.\n\nSuccede se è stato reinstallato, ma anche se qualcuno si è messo in mezzo per leggere le password. Prima di accettare controlla con chi lo gestisce che l'impronta sia questa:\n\n{shown}\n\nAccettare il nuovo certificato?"), MB_ICONWARNING | MB_YESNO | MB_DEFBUTTON2)
        } else {
            (format!("È la prima volta che ti colleghi a questo server. Confronta questa impronta con quella che il server mostra quando parte:\n\n{shown}\n\nÈ la stessa?"), MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2)
        };
        if message(self.main, &text, flags) != IDYES {
            self.shared_stop();
            return self.status("Certificato non accettato: non è stata inviata nessuna password");
        }
        self.shared.borrow_mut().login.cert = seen.clone();
        self.settings.borrow_mut().shared_cert = seen;
        self.save_settings();
        self.shared_connect();
    }

    pub(super) fn shared_online(&self) -> bool {
        self.shared.borrow().online
    }

    pub(super) fn shared_is_admin(&self) -> bool {
        self.shared.borrow().admin
    }

    pub(super) fn shared_sending(&self) -> bool {
        self.shared.borrow().sent.is_some()
    }

    // ---- Dal file alle condivise ---------------------------------------------------------------------------

    /// Copia una voce del file accanto a (o dentro) una condivisa; l'originale resta.
    pub(super) fn share_node(&self, node: usize, target: usize, place: Place) {
        let parent = {
            let b = self.book.borrow();
            let Some(b) = b.as_ref() else { return };
            if place == Place::Inside { Some(target) } else { b.nodes[target].parent }
        };
        let Some(parent) = parent.filter(|p| self.allowed(*p, EDIT)) else { return };
        if let Some(b) = self.book.borrow_mut().as_mut() {
            let copy = b.copy_to(node, parent, (place != Place::Inside).then_some(target));
            if place == Place::Before {
                b.shift(copy, true);
            }
            b.nodes[parent].expanded = true;
        }
        self.changed();
        self.fill_tree();
        self.fill_props();
        self.status("Copiata nelle connessioni condivise: l'originale resta nel tuo file");
    }

    pub(super) fn share_all(&self) {
        let (root, count) = {
            let b = self.book.borrow();
            let Some((b, root)) = b.as_ref().and_then(|b| Some((b, b.shared?))) else { return };
            (root, b.order().iter().filter(|i| !b.is_shared(**i) && !b.nodes[**i].is_folder).count())
        };
        if count == 0 {
            return self.status("Nel tuo file non ci sono connessioni da copiare");
        }
        let q = format!("Copiare sul server le {count} connessioni del tuo file, con le loro password?\n\nLe vedrà solo chi ne ha il permesso. Il tuo file resta com'è.");
        if message(self.main, &q, MB_ICONQUESTION | MB_YESNO) != IDYES {
            return;
        }
        if let Some(b) = self.book.borrow_mut().as_mut() {
            for i in b.roots.clone() {
                b.copy_to(i, root, None);
            }
        }
        self.changed();
        self.fill_tree();
        self.status(&format!("Copia di {count} connessioni sul server in corso..."));
    }
}

// ---- Finestra di accesso -----------------------------------------------------------------------------

struct LoginForm {
    host: String,
    user: String,
    password: String,
    remember: bool,
    note: String,
}

fn ask_login(parent: HWND, form: &mut LoginForm) -> bool {
    // SAFETY: la finestra 110 è nelle risorse; `form` vive finché la finestra è aperta.
    unsafe { DialogBoxParamW(GetModuleHandleW(null()), 110 as _, parent, Some(login_proc), form as *mut _ as isize) == 1 }
}

unsafe extern "system" fn login_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> isize {
    match m {
        WM_INITDIALOG => {
            SetWindowLongPtrW(h, GWLP_USERDATA, l);
            let f = &*(l as *const LoginForm);
            for (id, text) in [(111, &f.host), (112, &f.user), (115, &f.note)] {
                SetDlgItemTextW(h, id, wide(text).as_ptr());
            }
            CheckDlgButton(h, 114, f.remember as u32);
            // Il cursore va sul primo campo da riempire.
            let first = if f.host.is_empty() { 111 } else if f.user.is_empty() { 112 } else { 113 };
            SetFocus(GetDlgItem(h, first));
            0
        }
        WM_COMMAND if w as i32 & 0xFFFF == IDOK => {
            let f = &mut *(GetWindowLongPtrW(h, GWLP_USERDATA) as *mut LoginForm);
            f.host = text_of(GetDlgItem(h, 111));
            f.user = text_of(GetDlgItem(h, 112));
            f.password = text_of(GetDlgItem(h, 113));
            f.remember = IsDlgButtonChecked(h, 114) != 0;
            EndDialog(h, 1);
            1
        }
        WM_COMMAND if w as i32 & 0xFFFF == IDCANCEL => {
            EndDialog(h, 0);
            1
        }
        _ => 0,
    }
}
