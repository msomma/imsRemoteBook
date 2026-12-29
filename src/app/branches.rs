//! I rami che arrivano dai plugin del server condiviso (vedi `ims_remote_book::branch`). Nell'albero
//! sono come quelli dei plugin di questo computer; i comandi però passano dal server.

use std::collections::BTreeMap;

use ims_remote_book::branch::{Branches, Command, Form, Outcome, FIELDS};

use super::*;
use crate::remote::Job;

const POLL: Duration = Duration::from_secs(5);
/// Senza rami basta accorgersi se ne compare uno.
const QUIET: Duration = Duration::from_secs(20);
/// Dopo un comando si guarda più spesso, per mostrarne subito l'effetto.
const EAGER: Duration = Duration::from_secs(1);
const EAGER_FOR: Duration = Duration::from_secs(12);
const MAX_FILE: u64 = 4 << 20;

#[derive(Default)]
pub struct State {
    rev: String,
    last: u64,
    asked: bool,
    next: Option<Instant>,
    eager: Option<Instant>,
    /// Da fare quando l'albero nuovo è arrivato: plugin e messaggio.
    after: Vec<(String, Message)>,
}

impl App {
    /// Toglie i rami del server: chi entra dopo potrebbe non doverli vedere.
    pub(super) fn branches_clear(&self) {
        self.branches.take();
        for p in self.plugins.borrow_mut().iter_mut().filter(|p| p.remote()) {
            p.pending = Some(Vec::new());
            p.orders.clear();
        }
    }

    /// Chiede i rami quando è ora e manda i comandi dati nell'albero.
    pub(super) fn branches_tick(&self) {
        let orders: Vec<(usize, Vec<String>)> = self.plugins.borrow_mut().iter_mut().enumerate().flat_map(|(p, x)| std::mem::take(&mut x.orders).into_iter().map(move |o| (p, o))).collect();
        for (p, order) in orders {
            self.branch_order(p, &order);
        }
        if !self.shared_online() {
            return;
        }
        let mut b = self.branches.borrow_mut();
        if !b.asked && b.next.is_none_or(|t| Instant::now() >= t) {
            b.asked = true;
            let job = Job::Branches { rev: b.rev.clone(), last: b.last };
            drop(b);
            self.shared_send(job);
        }
    }

    pub(super) fn branches_soon(&self) {
        let mut b = self.branches.borrow_mut();
        (b.next, b.eager) = (None, Some(Instant::now() + EAGER_FOR));
    }

    pub(super) fn branches_reply(&self, r: Result<Branches, String>) {
        let mut b = self.branches.borrow_mut();
        b.asked = false;
        let mut plugins = self.plugins.borrow_mut();
        // Un server più vecchio non conosce i rami: non è un errore da mostrare.
        let Ok(r) = r else {
            b.next = Some(Instant::now() + QUIET);
            return;
        };
        (b.rev, b.last) = (r.rev, r.last);
        if let Some(all) = r.branches {
            for p in plugins.iter_mut().filter(|p| p.remote() && !all.iter().any(|x| x.plugin == p.name)) {
                p.pending = Some(Vec::new());
            }
            for x in all {
                let at = plugins.iter().position(|p| p.remote() && p.name == x.plugin).unwrap_or_else(|| {
                    plugins.push(Plugin::from_server(&x.plugin));
                    plugins.len() - 1
                });
                plugins[at].pending = Some(x.nodes);
            }
        }
        let any = plugins.iter().any(|p| p.remote() && p.pending.as_ref().unwrap_or(&p.nodes).iter().any(|_| true));
        // Dopo l'albero, che `plugins_tick` mostra per primo.
        for (name, m) in b.after.drain(..) {
            if let Some(p) = plugins.iter().find(|p| p.remote() && p.name == name) {
                p.hear(m);
            }
        }
        let eager = b.eager.is_some_and(|t| Instant::now() < t);
        b.next = Some(Instant::now() + if eager { EAGER } else if any { POLL } else { QUIET });
        drop((b, plugins));
        if let Some(text) = r.news.last() {
            self.status(text);
        }
    }

    /// Un ordine come lo riceverebbe un plugin di questo computer (vedi `tree`).
    fn branch_order(&self, p: usize, order: &[String]) {
        let f: Vec<&str> = order.iter().map(String::as_str).collect();
        let (name, node) = {
            let all = self.plugins.borrow();
            let id = if f[0] == "run" { f.get(2) } else { f.get(1) };
            (all[p].name.clone(), id.and_then(|id| all[p].nodes.iter().find(|n| n.id == *id)).cloned())
        };
        let Some(node) = node else { return };
        let offers = |c: &str| node.menu.iter().any(|m| m.0 == c);
        let mut values = Vec::new();
        let command = match f[..] {
            ["run", c, _] => c.to_owned(),
            // Un riepilogo si aggiorna; una foglia fa ciò che il suo menu lega a Invio.
            ["open", _] if node.is('t') => {
                self.branches_soon();
                if !offers("refresh") {
                    return;
                }
                "refresh".into()
            }
            ["open", _] => match node.menu.iter().find(|m| m.1.ends_with("\tInvio")) {
                Some((c, _)) => c.clone(),
                None => return,
            },
            ["delete", _] if offers("delete") || offers("-delete") => if offers("delete") { "delete" } else { "-delete" }.into(),
            ["rename", _, text] => {
                values.push(("text".to_owned(), text.to_owned()));
                "rename".into()
            }
            ["move", _, to, place] => {
                values.extend([("to".to_owned(), to.to_owned()), ("place".to_owned(), place.to_owned())]);
                "move".into()
            }
            _ => return,
        };
        if command.starts_with('-') {
            return self.status("Adesso non è possibile, o non ne hai il permesso");
        }
        self.branch_send(Command { plugin: name, node: node.id, command, values: values.into_iter().collect(), sure: false });
    }

    fn branch_send(&self, c: Command) {
        if !self.shared_online() {
            return self.status("Il server condiviso non è raggiungibile: il comando non è partito");
        }
        self.shared_send(Job::Command(c));
    }

    pub(super) fn branch_done(&self, mut c: Command, r: Result<Outcome, String>) {
        let o = match r {
            Ok(o) => o,
            Err(e) => {
                self.branches_soon();
                return self.report(Err(e));
            }
        };
        if !o.ask.is_empty() {
            if message(self.main, &o.ask, MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2) == IDYES {
                c.sure = true;
                self.branch_send(c);
            }
            return;
        }
        if let Some(form) = o.form {
            match self.fill_form(form, &c.values) {
                Ok(Some(values)) => {
                    c.values = values;
                    self.branch_send(c);
                }
                Ok(None) => {}
                Err(e) => self.report(Err(e)),
            }
            return;
        }
        for (id, make) in [(o.expand, Message::Expand as fn(String) -> Message), (o.edit, Message::Edit)] {
            if !id.is_empty() {
                self.branches.borrow_mut().after.push((c.plugin.clone(), make(id)));
            }
        }
        if !o.status.is_empty() {
            self.status(&o.status);
        }
        if !o.copy.is_empty() {
            if let Err(e) = win::set_clipboard(self.main, &o.copy, false) {
                self.status(&e.to_string());
            }
        }
        // Solo il browser: un altro indirizzo farebbe partire qualsiasi programma.
        if o.url.starts_with("https://") {
            if let Err(e) = win::open_url(&o.url) {
                self.status(&e.to_string());
            }
        }
        self.branches_soon();
    }

    /// `None` se l'utente rinuncia. Un file si sceglie prima, una volta sola.
    fn fill_form(&self, form: Form, before: &BTreeMap<String, String>) -> Result<Option<BTreeMap<String, String>>, String> {
        let mut values = BTreeMap::new();
        let mut shown = Form { title: form.title, note: form.note, fields: Vec::new() };
        for mut f in form.fields.into_iter().take(FIELDS) {
            if f.kind != "file" {
                shown.fields.push(f);
                continue;
            }
            let text = match before.get(&f.key) {
                Some(t) => t.clone(),
                None => {
                    let Some(path) = rfd::FileDialog::new().set_title(f.label.trim_end_matches(':')).pick_file() else { return Ok(None) };
                    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_FILE) {
                        return Err("Il file è troppo grande: non è quello giusto".into());
                    }
                    String::from_utf8_lossy(&std::fs::read(&path).map_err(|e| format!("Il file non si legge: {e}"))?).into_owned()
                }
            };
            values.insert(std::mem::take(&mut f.key), text);
        }
        if !ask_form(self.main, &mut shown) {
            return Ok(None);
        }
        values.extend(shown.fields.into_iter().map(|f| (f.key, f.value)));
        Ok(Some(values))
    }
}

// ---- Finestra con i campi chiesti da un plugin ---------------------------------------------------------

/// Nella finestra 120: la nota, poi per ogni riga l'etichetta e il campo.
const NOTE: i32 = 121;
const LABEL: i32 = 130;
const INPUT: i32 = 140;

fn ask_form(parent: HWND, form: &mut Form) -> bool {
    // SAFETY: la finestra 120 è nelle risorse; `form` vive finché la finestra è aperta.
    unsafe { DialogBoxParamW(GetModuleHandleW(null()), 120 as _, parent, Some(form_proc), form as *mut _ as isize) == 1 }
}

unsafe extern "system" fn form_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> isize {
    match m {
        WM_INITDIALOG => {
            SetWindowLongPtrW(h, GWLP_USERDATA, l);
            let f = &*(l as *const Form);
            SetWindowTextW(h, wide(&f.title).as_ptr());
            SetDlgItemTextW(h, NOTE, wide(&f.note).as_ptr());
            for n in 0..FIELDS {
                let (label, input) = (GetDlgItem(h, LABEL + n as i32), GetDlgItem(h, INPUT + n as i32));
                match f.fields.get(n) {
                    Some(x) => {
                        SetWindowTextW(label, wide(&x.label).as_ptr());
                        SetWindowTextW(input, wide(&x.value).as_ptr());
                        send(input, EM_SETLIMITTEXT, 512, 0);
                        if x.kind == "secret" {
                            send(input, EM_SETPASSWORDCHAR, 0x25CF, 0);
                        }
                    }
                    None => {
                        ShowWindow(label, SW_HIDE);
                        ShowWindow(input, SW_HIDE);
                    }
                }
            }
            // Le righe che non servono non lasciano un vuoto: salgono i pulsanti e il bordo.
            let mut unit = RECT { left: 0, top: 0, right: 4, bottom: 20 * FIELDS.saturating_sub(f.fields.len()) as i32 };
            MapDialogRect(h, &mut unit);
            for id in [IDOK, IDCANCEL] {
                let (b, mut r) = (GetDlgItem(h, id), std::mem::zeroed::<RECT>());
                GetWindowRect(b, &mut r);
                let mut p = POINT { x: r.left, y: r.top };
                ScreenToClient(h, &mut p);
                SetWindowPos(b, null_mut(), p.x, p.y - unit.bottom, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
            }
            let mut r = std::mem::zeroed::<RECT>();
            GetWindowRect(h, &mut r);
            SetWindowPos(h, null_mut(), 0, 0, r.right - r.left, r.bottom - r.top - unit.bottom, SWP_NOMOVE | SWP_NOZORDER);
            // Il cursore va sul primo campo vuoto.
            let first = f.fields.iter().position(|x| x.value.is_empty()).unwrap_or(0);
            SetFocus(GetDlgItem(h, INPUT + first as i32));
            0
        }
        WM_COMMAND if w as i32 & 0xFFFF == IDOK => {
            let f = &mut *(GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Form);
            for (n, x) in f.fields.iter_mut().enumerate() {
                x.value = text_of(GetDlgItem(h, INPUT + n as i32));
            }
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
