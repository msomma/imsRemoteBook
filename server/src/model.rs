//! Utenti, gruppi, permessi e connessioni. Qui si decide che cosa può fare ognuno: niente rete né file.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use ims_remote_book::branch::Offer;
use ims_remote_book::shared::{inherited, marker, Attrs, Item, Op, Tree, DELETE, EDIT, READ, SECRETS, SEE, USE};
use serde::{Deserialize, Serialize};

pub const RIGHTS: [&str; 5] = [SEE, USE, READ, EDIT, DELETE];
pub const MIN_PASSWORD: usize = 10;

pub type Rights = BTreeSet<String>;
type Res<T> = Result<T, String>;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub name: String,
    pub admin: bool,
    pub disabled: bool,
    pub groups: Vec<String>,
    pub hash: String,
    /// La password l'ha scelta un altro: va cambiata prima di fare qualsiasi cosa.
    pub must_change: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
}

/// I permessi di un utente o di un gruppo su una cartella (vuota: la radice) e su ciò che contiene.
#[derive(Clone, Serialize, Deserialize)]
pub struct Grant {
    pub who: String,
    pub folder: String,
    pub can: Rights,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    pub parent: String,
    pub folder: bool,
    pub rev: u64,
    /// Password comprese, in chiaro: a cifrare è il file intero.
    pub attrs: Attrs,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Data {
    pub rev: u64,
    pub users: Vec<User>,
    pub groups: Vec<Group>,
    pub grants: Vec<Grant>,
    /// I fratelli stanno nel loro ordine.
    pub nodes: Vec<Node>,
    /// Per nome del plugin. Resta anche se il plugin non c'è più: potrebbe tornare.
    #[serde(default)]
    pub plugins: BTreeMap<String, Kept>,
}

/// Ciò che si conserva di un plugin.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Kept {
    pub store: Option<String>,
    pub grants: Vec<Grant>,
}

/// I permessi lungo una strada, dalla cartella più interna alla radice. Una scelta fatta per l'utente
/// vince su quelle dei suoi gruppi, che si sommano. Per ognuno conta la cartella più vicina.
pub fn granted(grants: &[Grant], user: &User, path: &[&str]) -> Rights {
    let nearest = |who: &str| path.iter().find_map(|f| grants.iter().find(|g| g.who == who && g.folder == *f)).map(|g| &g.can);
    match nearest(&user.id) {
        Some(own) => own.clone(),
        None => user.groups.iter().filter_map(|g| nearest(g)).flatten().cloned().collect(),
    }
}

/// Sostituisce i permessi di `who` su `folder`. Restituisce la frase per il registro.
fn set_grant(grants: &mut Vec<Grant>, known: &[&str], who: (String, &str), folder: (String, &str), can: Option<Rights>) -> Res<String> {
    let ((who, name), (folder, place)) = (who, folder);
    let Some(mut can) = can else {
        grants.retain(|g| g.who != who || g.folder != folder);
        return Ok(format!("ha tolto i permessi propri di \"{name}\" su \"{place}\""));
    };
    if can.iter().any(|r| !known.contains(&r.as_str())) {
        return Err("Permesso sconosciuto".into());
    }
    if !can.is_empty() {
        can.insert(SEE.into());
    }
    let list = if can.is_empty() { "nessuno".into() } else { can.iter().cloned().collect::<Vec<_>>().join(", ") };
    grants.retain(|g| g.who != who || g.folder != folder);
    grants.push(Grant { who, folder, can });
    Ok(format!("ha dato a \"{name}\" su \"{place}\" i permessi: {list}"))
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Admin {
    /// `id` vuoto: nuovo. `hash` lo calcola chi chiama, a partire dalla password.
    SaveUser { id: String, name: String, admin: bool, disabled: bool, groups: Vec<String>, #[serde(default)] password: String },
    DeleteUser { id: String },
    SaveGroup { id: String, name: String },
    DeleteGroup { id: String },
    /// `None`: torna a valere ciò che è scelto più in alto.
    Grant { who: String, folder: String, can: Option<Rights>, #[serde(default)] plugin: String },
}

pub fn new_id() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("generatore casuale di sistema");
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn valid_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn valid_attr(key: &str, value: &str) -> bool {
    let name = (1..=64).contains(&key.len()) && key.as_bytes()[0].is_ascii_alphabetic() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    name && !matches!(key, "Id" | "Type" | "Expanded") && value.len() <= 16 * 1024 && !value.chars().any(char::is_control)
}

fn clean_name(name: &str) -> Res<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err("Il nome va da 1 a 64 caratteri".into());
    }
    Ok(name.to_owned())
}

fn no<T>(what: &str, n: &Node) -> Res<T> {
    Err(format!("Non hai il permesso di {what} \"{}\"", n.name()))
}

impl Node {
    pub fn name(&self) -> &str {
        self.attrs.get("Name").map_or("", String::as_str)
    }

    fn inherits(&self, key: &str) -> bool {
        !self.parent.is_empty() && self.attrs.iter().any(|(k, v)| inherited(k) == Some(key) && v.eq_ignore_ascii_case("true"))
    }
}

/// I nodi per id, per non scorrere l'elenco a ogni passo.
struct Index<'a> {
    data: &'a Data,
    at: HashMap<&'a str, &'a Node>,
}

impl<'a> Index<'a> {
    fn new(data: &'a Data) -> Self {
        Self { data, at: data.nodes.iter().map(|n| (n.id.as_str(), n)).collect() }
    }

    fn get(&self, id: &str) -> Option<&'a Node> {
        self.at.get(id).copied()
    }

    fn rights(&self, user: &User, id: &str) -> Rights {
        if user.admin {
            return RIGHTS.iter().map(|r| r.to_string()).collect();
        }
        let mut path = Vec::new();
        let mut cur = id;
        while let Some(n) = self.get(cur) {
            if n.folder {
                path.push(n.id.as_str());
            }
            cur = &n.parent;
        }
        path.push("");
        granted(&self.data.grants, user, &path)
    }

    /// Il nodo che possiede davvero un valore.
    fn owner(&self, n: &'a Node, key: &str) -> &'a Node {
        let mut n = n;
        while n.inherits(key) {
            match self.get(&n.parent) {
                Some(p) => n = p,
                None => break,
            }
        }
        n
    }

    /// Per ogni password, che cosa può farne l'utente passando da uno qualsiasi dei nodi che la usano.
    fn known(&self, user: &User) -> HashMap<(&'a str, &'static str), Rights> {
        let mut all: HashMap<_, Rights> = HashMap::new();
        for n in &self.data.nodes {
            let rights = self.rights(user, &n.id);
            for k in SECRETS {
                let o = self.owner(n, k);
                if o.attrs.contains_key(k) {
                    all.entry((o.id.as_str(), k)).or_default().extend(rights.iter().filter(|r| [USE, READ].contains(&r.as_str())).cloned());
                }
            }
        }
        all
    }
}

impl Data {
    pub fn user_named(&self, name: &str) -> Option<&User> {
        let name = name.trim().to_lowercase();
        self.users.iter().find(|u| u.name.to_lowercase() == name)
    }

    fn children(&self) -> HashMap<&str, Vec<&Node>> {
        let mut all: HashMap<&str, Vec<&Node>> = HashMap::new();
        self.nodes.iter().for_each(|n| all.entry(&n.parent).or_default().push(n));
        all
    }

    /// Ciò che l'utente può vedere. Di una cartella vietata che ne contiene una permessa si mandano solo
    /// il nome e i valori che servono là sotto.
    pub fn tree(&self, user: &User) -> Tree {
        let ix = Index::new(self);
        let rights: HashMap<&str, Rights> = self.nodes.iter().map(|n| (n.id.as_str(), ix.rights(user, &n.id))).collect();
        let sees = |n: &Node| rights[n.id.as_str()].contains(SEE);
        let mut bare: HashMap<&str, HashSet<&str>> = HashMap::new();
        for n in self.nodes.iter().filter(|n| sees(n)) {
            let mut cur = n;
            while let Some(p) = ix.get(&cur.parent) {
                if !sees(p) {
                    bare.entry(&p.id).or_default();
                }
                cur = p;
            }
            for k in n.attrs.keys().filter_map(|k| inherited(k)) {
                let mut cur = n;
                while cur.inherits(k) {
                    let Some(p) = ix.get(&cur.parent) else { break };
                    if let Some(needed) = bare.get_mut(p.id.as_str()) {
                        needed.insert(k);
                    }
                    cur = p;
                }
            }
        }
        let children = self.children();
        let mut items = Vec::new();
        let mut stack: Vec<&Node> = children.get("").into_iter().flatten().rev().copied().collect();
        while let Some(n) = stack.pop() {
            let needed = bare.get(n.id.as_str());
            if !sees(n) && needed.is_none() {
                continue;
            }
            stack.extend(children.get(n.id.as_str()).into_iter().flatten().rev());
            let attrs = n
                .attrs
                .iter()
                .filter(|(k, _)| sees(n) || *k == "Name" || needed.unwrap().contains(inherited(k).unwrap_or(k)))
                .map(|(k, v)| (k.clone(), if SECRETS.contains(&k.as_str()) { marker(&n.id) } else { v.clone() }))
                .collect();
            let can = rights[n.id.as_str()].iter().cloned().collect();
            items.push(Item { id: n.id.clone(), parent: n.parent.clone(), folder: n.folder, rev: n.rev, attrs, can });
        }
        Tree { rev: self.rev, user: user.name.clone(), admin: user.admin, can: ix.rights(user, "").into_iter().collect(), items }
    }

    /// Le password di un nodo, comprese quelle ereditate. `read`: per mostrarle o copiarle, non per collegarsi.
    pub fn secrets(&self, user: &User, id: &str, read: bool) -> Res<(String, HashMap<String, String>)> {
        let ix = Index::new(self);
        let rights = ix.rights(user, id);
        let Some(n) = ix.get(id).filter(|_| rights.contains(SEE)) else { return Err("La connessione non c'è più".into()) };
        if !rights.contains(if read { READ } else { USE }) {
            return no(if read { "leggere la password di" } else { "collegarti a" }, n);
        }
        let all = SECRETS.iter().filter_map(|k| Some((k.to_string(), ix.owner(n, k).attrs.get(*k)?.clone()))).collect();
        Ok((n.name().to_owned(), all))
    }

    /// Esegue tutte le operazioni o nessuna. Restituisce che cosa scrivere nel registro.
    pub fn apply(&mut self, user: &User, ops: Vec<Op>) -> Res<Vec<String>> {
        let mut new = self.clone();
        new.rev += 1;
        let (mut log, mut copied) = (Vec::new(), Vec::new());
        for op in ops {
            log.push(new.apply_one(user, op, &mut copied)?);
        }
        if !user.admin {
            // Spostare, copiare o far ereditare non deve aprire password che prima erano chiuse.
            let before = Index::new(self).known(user);
            let after = Index::new(&new).known(user);
            let none = Rights::new();
            for ((id, k), rights) in &after {
                let source = copied.iter().find(|(new, key, _)| new == id && key == k).map(|(_, _, from)| from.as_str());
                let existed = self.nodes.iter().any(|n| n.id == *id && n.attrs.contains_key(*k));
                if (source.is_some() || existed) && !rights.is_subset(before.get(&(source.unwrap_or(id), *k)).unwrap_or(&none)) {
                    return Err("Così avresti accesso a una password che non ti è permessa".into());
                }
            }
        }
        *self = new;
        Ok(log)
    }

    fn node(&self, id: &str) -> Res<&Node> {
        self.nodes.iter().find(|n| n.id == id).ok_or_else(|| "La voce è stata eliminata da un altro utente".into())
    }

    fn check_parent(&self, user: &User, parent: &str) -> Res<()> {
        if !parent.is_empty() && !self.node(parent)?.folder {
            return Err("Non è una cartella".into());
        }
        if !Index::new(self).rights(user, parent).contains(EDIT) {
            return Err(self.node(parent).map_or("Non hai il permesso di modificare la radice".into(), |n| no::<()>("modificare", n).unwrap_err()));
        }
        Ok(())
    }

    fn place(&mut self, n: Node, after: &str) {
        let at = match self.nodes.iter().position(|x| x.id == after && x.parent == n.parent) {
            Some(p) => p + 1,
            None if after.is_empty() => 0,
            None => self.nodes.len(), // il fratello non c'è più
        };
        self.nodes.insert(at, n);
    }

    /// Un valore arrivato dal programma. `*id` è la password di un altro nodo, da copiare.
    fn take(&self, id: &str, key: &str, value: String, copied: &mut Vec<(String, &'static str, String)>) -> Res<Option<String>> {
        if !valid_attr(key, &value) {
            return Err(format!("Valore non valido: {}", key.chars().take(64).collect::<String>()));
        }
        let Some(k) = SECRETS.iter().find(|k| **k == key) else { return Ok(Some(value)) };
        let from = value.strip_prefix('*').and_then(|f| self.nodes.iter().find(|n| n.id == f));
        match from {
            Some(from) => {
                if from.id != id {
                    copied.push((id.to_owned(), k, from.id.clone()));
                }
                Ok(from.attrs.get(key).cloned())
            }
            None => Ok(Some(value).filter(|v| !v.is_empty())),
        }
    }

    fn apply_one(&mut self, user: &User, op: Op, copied: &mut Vec<(String, &'static str, String)>) -> Res<String> {
        let rev = self.rev;
        match op {
            Op::Create { id, parent, after, folder, attrs } => {
                if !valid_id(&id) || self.nodes.iter().any(|n| n.id == id) {
                    return Err("Identificativo non valido o già usato".into());
                }
                self.check_parent(user, &parent)?;
                let mut own = Attrs::new();
                for (k, v) in attrs {
                    if let Some(v) = self.take(&id, &k, v, copied)? {
                        own.insert(k, v);
                    }
                }
                let n = Node { id, parent, folder, rev, attrs: own };
                let said = format!("ha creato \"{}\"", n.name());
                self.place(n, &after);
                Ok(said)
            }
            Op::Update { id, rev: seen, attrs } => {
                let n = self.node(&id)?;
                if !Index::new(self).rights(user, &id).contains(EDIT) {
                    return no("modificare", n);
                }
                if n.rev != seen {
                    return Err(format!("\"{}\" è stata modificata da un altro utente nel frattempo", n.name()));
                }
                let (old, mut own, mut keys) = (n.name().to_owned(), n.attrs.clone(), Vec::new());
                for (k, v) in attrs {
                    match v.map_or(Ok(None), |v| self.take(&id, &k, v, copied))? {
                        Some(v) => own.insert(k.clone(), v),
                        None => own.remove(&k),
                    };
                    keys.push(k);
                }
                let n = self.nodes.iter_mut().find(|n| n.id == id).unwrap();
                (n.attrs, n.rev) = (own, rev);
                Ok(format!("ha modificato \"{old}\" ({})", keys.join(", ")))
            }
            Op::Move { id, parent, after } => {
                let n = self.node(&id)?.clone();
                self.check_parent(user, &parent)?;
                if n.parent != parent {
                    if !Index::new(self).rights(user, &id).contains(DELETE) {
                        return no("spostare", &n);
                    }
                    let mut cur = parent.as_str();
                    while !cur.is_empty() {
                        if cur == id {
                            return Err("Una cartella non può stare dentro sé stessa".into());
                        }
                        cur = &self.node(cur)?.parent;
                    }
                }
                self.nodes.retain(|x| x.id != id);
                let said = format!("ha spostato \"{}\"", n.name());
                self.place(Node { parent, ..n }, &after);
                Ok(said)
            }
            Op::Delete { id } => {
                let name = self.node(&id)?.name().to_owned();
                let children = self.children();
                let (mut gone, mut todo) = (HashSet::new(), vec![id.as_str()]);
                while let Some(g) = todo.pop() {
                    gone.insert(g.to_owned());
                    todo.extend(children.get(g).into_iter().flatten().map(|n| n.id.as_str()));
                }
                let ix = Index::new(self);
                for g in &gone {
                    let rights = ix.rights(user, g);
                    if !rights.contains(DELETE) {
                        // Ciò che non può vedere non va nominato.
                        return if *g == id || rights.contains(SEE) { no("eliminare", self.node(g)?) } else { Err(format!("\"{name}\" contiene voci che non puoi eliminare")) };
                    }
                }
                self.nodes.retain(|n| !gone.contains(&n.id));
                self.grants.retain(|g| !gone.contains(&g.folder));
                Ok(format!("ha eliminato \"{name}\" ({} voci)", gone.len()))
            }
        }
    }

    /// Un comando della pagina di gestione. Con la frase per il registro, l'utente le cui sessioni vanno chiuse.
    pub fn admin(&mut self, op: Admin, offers: &[(String, Offer)], hash: impl FnOnce(&str) -> String) -> Res<(String, Option<String>)> {
        let mut new = self.clone();
        new.rev += 1;
        let done = new.admin_one(op, offers, hash)?;
        if !new.users.iter().any(|u| u.admin && !u.disabled) {
            return Err("Deve restare almeno un amministratore attivo".into());
        }
        *self = new;
        Ok(done)
    }

    /// Chi non c'è più non deve lasciare permessi in giro.
    fn forget(&mut self, who: &str) {
        self.grants.retain(|g| g.who != who);
        self.plugins.values_mut().for_each(|p| p.grants.retain(|g| g.who != who));
    }

    fn admin_one(&mut self, op: Admin, offers: &[(String, Offer)], hash: impl FnOnce(&str) -> String) -> Res<(String, Option<String>)> {
        match op {
            Admin::SaveUser { id, name, admin, disabled, groups, password } => {
                let name = clean_name(&name)?;
                if self.user_named(&name).is_some_and(|u| u.id != id) {
                    return Err("C'è già un utente con questo nome".into());
                }
                if groups.iter().any(|g| !self.groups.iter().any(|x| x.id == *g)) {
                    return Err("Il gruppo non c'è più".into());
                }
                if (id.is_empty() || !password.is_empty()) && password.chars().count() < MIN_PASSWORD {
                    return Err(format!("La password deve avere almeno {MIN_PASSWORD} caratteri"));
                }
                let mut u = match self.users.iter().position(|u| u.id == id) {
                    Some(at) => self.users.remove(at),
                    None if id.is_empty() => User { id: new_id(), ..Default::default() },
                    None => return Err("L'utente non c'è più".into()),
                };
                let said = format!("ha {} l'utente \"{name}\"{}", if id.is_empty() { "creato" } else { "modificato" }, if password.is_empty() { "" } else { ", con una nuova password" });
                (u.name, u.admin, u.disabled, u.groups) = (name, admin, disabled, groups);
                if !password.is_empty() {
                    (u.hash, u.must_change) = (hash(&password), true);
                }
                let close = (disabled || !password.is_empty()).then(|| u.id.clone());
                self.users.push(u);
                self.users.sort_by_key(|u| u.name.to_lowercase());
                Ok((said, close))
            }
            Admin::DeleteUser { id } => {
                let name = self.users.iter().find(|u| u.id == id).ok_or("L'utente non c'è più")?.name.clone();
                self.users.retain(|u| u.id != id);
                self.forget(&id);
                Ok((format!("ha eliminato l'utente \"{name}\""), Some(id)))
            }
            Admin::SaveGroup { id, name } => {
                let name = clean_name(&name)?;
                if self.groups.iter().any(|g| g.name.to_lowercase() == name.to_lowercase() && g.id != id) {
                    return Err("C'è già un gruppo con questo nome".into());
                }
                if id.is_empty() {
                    self.groups.push(Group { id: new_id(), name: name.clone() });
                } else {
                    self.groups.iter_mut().find(|g| g.id == id).ok_or("Il gruppo non c'è più")?.name = name.clone();
                }
                self.groups.sort_by_key(|g| g.name.to_lowercase());
                Ok((format!("ha salvato il gruppo \"{name}\""), None))
            }
            Admin::DeleteGroup { id } => {
                let name = self.groups.iter().find(|g| g.id == id).ok_or("Il gruppo non c'è più")?.name.clone();
                self.groups.retain(|g| g.id != id);
                self.forget(&id);
                self.users.iter_mut().for_each(|u| u.groups.retain(|g| *g != id));
                Ok((format!("ha eliminato il gruppo \"{name}\""), None))
            }
            Admin::Grant { who, folder, can, plugin } => {
                let name = (self.users.iter().map(|u| (&u.id, &u.name)))
                    .chain(self.groups.iter().map(|g| (&g.id, &g.name)))
                    .find(|(id, _)| **id == who)
                    .ok_or("L'utente o il gruppo non c'è più")?
                    .1
                    .clone();
                if !plugin.is_empty() {
                    let offer = offers.iter().find(|o| o.0 == plugin).map(|o| &o.1).ok_or("Il plugin non è in funzione")?;
                    let node = offer.nodes.iter().find(|n| n.area && n.id == folder).ok_or("La cartella non c'è più")?;
                    let known: Vec<&str> = offer.rights.iter().map(|r| r.0.as_str()).collect();
                    let grants = &mut self.plugins.entry(plugin).or_default().grants;
                    return Ok((set_grant(grants, &known, (who, &name), (folder, &node.text), can)?, None));
                }
                let place = match self.nodes.iter().find(|n| n.id == folder) {
                    Some(n) if n.folder => n.name().to_owned(),
                    None if folder.is_empty() => "tutto".into(),
                    _ => return Err("La cartella non c'è più".into()),
                };
                Ok((set_grant(&mut self.grants, &RIGHTS, (who, &name), (folder, &place), can)?, None))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, parent: &str, attrs: &[(&str, &str)]) -> Node {
        let mut attrs: Attrs = attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        attrs.entry("Name".into()).or_insert(id.into());
        Node { id: id.into(), parent: parent.into(), folder: id.starts_with("cartella"), rev: 1, attrs }
    }

    fn grant(who: &str, folder: &str, can: &[&str]) -> Grant {
        Grant { who: who.into(), folder: folder.into(), can: can.iter().map(|c| c.to_string()).collect() }
    }

    fn user(id: &str, groups: &[&str]) -> User {
        User { id: id.into(), name: id.into(), groups: groups.iter().map(|g| g.to_string()).collect(), ..Default::default() }
    }

    /// clienti(password) > rossi > server-uno (eredita la password); interni > server-due
    fn data(grants: Vec<Grant>) -> Data {
        Data {
            rev: 1,
            users: vec![User { admin: true, ..user("capo", &[]) }, user("anna", &["tecnici"]), user("luca", &["tecnici", "stagisti"])],
            groups: vec![Group { id: "tecnici".into(), name: "Tecnici".into() }, Group { id: "stagisti".into(), name: "Stagisti".into() }],
            plugins: BTreeMap::new(),
            grants,
            nodes: vec![
                node("cartella-clienti", "", &[("Password", "segreta"), ("Username", "admin"), ("Descr", "riservata")]),
                node("cartella-rossi", "cartella-clienti", &[("InheritPassword", "true"), ("InheritUsername", "true")]),
                node("server-uno", "cartella-rossi", &[("InheritPassword", "true"), ("InheritUsername", "true"), ("Hostname", "h1")]),
                node("cartella-interni", "", &[]),
                node("server-due", "cartella-interni", &[("Password", "altra")]),
            ],
        }
    }

    fn who(d: &Data, id: &str) -> User {
        d.users.iter().find(|u| u.id == id).unwrap().clone()
    }

    fn ids(t: &Tree) -> Vec<&str> {
        t.items.iter().map(|i| i.id.as_str()).collect()
    }

    fn mv(id: &str, parent: &str) -> Vec<Op> {
        vec![Op::Move { id: id.into(), parent: parent.into(), after: String::new() }]
    }

    fn set(id: &str, key: &str, value: &str) -> Vec<Op> {
        vec![Op::Update { id: id.into(), rev: 1, attrs: [(key.to_owned(), Some(value.to_owned()))].into() }]
    }

    #[test]
    fn chi_vede_cosa() {
        let d = data(vec![grant("tecnici", "cartella-rossi", &[SEE, USE])]);
        let t = d.tree(&who(&d, "anna"));
        assert_eq!(ids(&t), ["cartella-clienti", "cartella-rossi", "server-uno"]);
        // Della cartella vietata arrivano il nome e ciò che serve sotto, mai una password.
        let keys: Vec<_> = t.items[0].attrs.keys().map(String::as_str).collect();
        assert_eq!((keys, t.items[0].can.len()), (vec!["Name", "Password", "Username"], 0));
        let all = serde_json::to_string(&d.tree(&who(&d, "capo"))).unwrap();
        assert!(!all.contains("segreta") && !all.contains("altra") && all.contains("*server-due"));
        assert!(!serde_json::to_string(&t).unwrap().contains("riservata"));

        let nobody = data(vec![]);
        assert!(nobody.tree(&who(&nobody, "anna")).items.is_empty());
    }

    #[test]
    fn vince_il_piu_vicino_e_l_utente_sul_gruppo() {
        let d = data(vec![
            grant("tecnici", "", &[SEE, USE]),
            grant("stagisti", "cartella-interni", &[SEE, EDIT]),
            grant("tecnici", "cartella-interni", &[]),
            grant("anna", "", &[SEE, READ]),
        ]);
        let r = |u: &str, id: &str| Index::new(&d).rights(&who(&d, u), id).into_iter().collect::<Vec<_>>();
        assert_eq!(r("luca", "server-uno"), [USE, SEE]);
        assert_eq!(r("luca", "server-due"), [EDIT, SEE]);
        assert_eq!(r("anna", "server-due"), [READ, SEE]);
        assert_eq!(r("capo", "server-due").len(), 5);
    }

    #[test]
    fn password_solo_a_chi_puo() {
        let d = data(vec![grant("tecnici", "cartella-rossi", &[SEE, USE])]);
        let anna = who(&d, "anna");
        assert_eq!(d.secrets(&anna, "server-uno", false).unwrap().1["Password"], "segreta");
        assert!(d.secrets(&anna, "server-uno", true).unwrap_err().contains("leggere"));
        assert_eq!(d.secrets(&anna, "server-due", false).unwrap_err(), "La connessione non c'è più");
        assert!(d.secrets(&anna, "cartella-clienti", false).is_err());
    }

    #[test]
    fn operazioni_vietate() {
        let mut d = data(vec![grant("anna", "", &[SEE, USE]), grant("anna", "cartella-rossi", &[SEE, EDIT]), grant("luca", "", &[SEE, EDIT, DELETE]), grant("luca", "cartella-rossi", &[SEE])]);
        let (anna, luca) = (who(&d, "anna"), who(&d, "luca"));
        let before = serde_json::to_string(&d).unwrap();
        for (u, ops) in [
            (&anna, set("server-due", "Hostname", "x")),
            (&anna, mv("server-uno", "cartella-interni")),
            (&anna, mv("server-uno", "")),
            (&anna, vec![Op::Delete { id: "server-uno".into() }]),
            // Dentro c'è una cartella che non può eliminare.
            (&luca, vec![Op::Delete { id: "cartella-clienti".into() }]),
            (&luca, mv("cartella-clienti", "cartella-clienti")),
            (&luca, mv("server-due", "server-uno")),
            (&luca, set("server-due", "Id", "x")),
            (&luca, set("server-due", "a b", "x")),
            // La prima è permessa, ma vale tutto o niente.
            (&luca, [set("server-due", "Hostname", "x"), set("server-uno", "Hostname", "x")].concat()),
        ] {
            assert!(d.apply(u, ops.clone()).is_err(), "{ops:?}");
        }
        assert_eq!(serde_json::to_string(&d).unwrap(), before);
        assert!(d.apply(&luca, set("server-due", "Hostname", "x")).is_ok());
        // Chi aveva letto la versione precedente non sovrascrive.
        assert!(d.apply(&luca, set("server-due", "Hostname", "y")).unwrap_err().contains("nel frattempo"));
    }

    #[test]
    fn nessun_giro_per_leggere_le_password() {
        let all = [SEE, USE, READ, EDIT, DELETE];
        let grants = || vec![grant("anna", "cartella-interni", &all), grant("anna", "cartella-rossi", &[SEE, EDIT, DELETE]), grant("luca", "cartella-rossi", &all)];
        let create = |attrs: &[(&str, &str)], parent: &str| {
            vec![Op::Create { id: "nuovo-server".into(), parent: parent.into(), after: String::new(), folder: false, attrs: attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }]
        };
        let mut d = data(grants());
        d.nodes.push(node("server-tre", "cartella-rossi", &[("Password", "terza")]));
        let (anna, luca) = (who(&d, "anna"), who(&d, "luca"));
        // Spostandola dove può leggere, o copiandola con il suo segno.
        assert!(d.apply(&anna, mv("server-tre", "cartella-interni")).is_err());
        assert!(d.apply(&anna, create(&[("Password", "*server-tre")], "cartella-interni")).is_err());
        assert!(d.apply(&anna, set("server-due", "Password", "*server-tre")).is_err());
        assert!(d.apply(&anna, create(&[("Password", "*server-due")], "cartella-interni")).is_ok());
        assert_eq!(d.secrets(&anna, "nuovo-server", true).unwrap().1["Password"], "altra");
        // Facendo ereditare da una cartella chiusa.
        let mut d = data(grants());
        d.nodes[1].attrs.remove("InheritPassword");
        assert!(d.apply(&luca, set("cartella-rossi", "InheritPassword", "true")).is_err());
        // Se invece già la usava lì, può farlo anche per una voce nuova.
        let mut d = data(grants());
        assert!(d.apply(&luca, create(&[("InheritPassword", "true")], "cartella-rossi")).is_ok());
        assert_eq!(d.secrets(&luca, "nuovo-server", true).unwrap().1["Password"], "segreta");
        // Una password scritta da lui, anche se comincia con l'asterisco.
        assert!(d.apply(&anna, set("server-due", "Password", "*ciao")).is_ok());
        assert_eq!(d.secrets(&anna, "server-due", true).unwrap().1["Password"], "*ciao");
    }

    #[test]
    fn gestione() {
        let mut d = data(vec![grant("tecnici", "cartella-interni", &[SEE])]);
        let area = |id: &str| ims_remote_book::branch::Offered { id: id.into(), text: "Sala".into(), area: id == "f1", ..Default::default() };
        let offers = [("Finto".to_owned(), Offer { rights: vec![(SEE.into(), String::new()), ("spegnere".into(), String::new())], edit: String::new(), nodes: vec![area("f1"), area("x")] })];
        let mut run = |j: &str| d.admin(serde_json::from_str(j).unwrap(), &offers, |p| format!("hash:{p}"));
        assert!(run(r#"{"op":"delete_user","id":"capo"}"#).unwrap_err().contains("amministratore"));
        assert!(run(r#"{"op":"save_user","id":"capo","name":"capo","admin":true,"disabled":true,"groups":[]}"#).is_err());
        assert!(run(r#"{"op":"save_user","id":"","name":"ANNA","admin":false,"disabled":false,"groups":[],"password":"0123456789"}"#).is_err());
        assert!(run(r#"{"op":"save_user","id":"","name":"Eva","admin":false,"disabled":false,"groups":[],"password":"corta"}"#).is_err());
        run(r#"{"op":"save_user","id":"","name":" Eva ","admin":false,"disabled":false,"groups":["tecnici"],"password":"0123456789"}"#).unwrap();
        run(r#"{"op":"grant","who":"stagisti","folder":"","can":["password"]}"#).unwrap();
        assert!(run(r#"{"op":"grant","who":"stagisti","folder":"server-uno","can":[]}"#).is_err());
        assert!(run(r#"{"op":"grant","who":"stagisti","folder":"","can":["tutto"]}"#).is_err());
        assert_eq!(run(r#"{"op":"save_user","id":"anna","name":"anna","admin":false,"disabled":true,"groups":[]}"#).unwrap().1.unwrap(), "anna");
        let said = run(r#"{"op":"grant","plugin":"Finto","who":"tecnici","folder":"f1","can":["spegnere"]}"#).unwrap().0;
        assert_eq!(said, "ha dato a \"Tecnici\" su \"Sala\" i permessi: spegnere, vedere");
        run(r#"{"op":"grant","plugin":"Finto","who":"stagisti","folder":"f1","can":["spegnere"]}"#).unwrap();
        for bad in [r#""plugin":"Finto","folder":"f1","can":["password"]"#, r#""plugin":"Finto","folder":"x","can":[]"#, r#""plugin":"Altro","folder":"f1","can":[]"#] {
            assert!(run(&format!("{{\"op\":\"grant\",\"who\":\"stagisti\",{bad}}}")).is_err());
        }
        run(r#"{"op":"delete_group","id":"tecnici"}"#).unwrap();
        let eva = d.user_named("eva").unwrap();
        assert!(eva.must_change && eva.hash == "hash:0123456789" && eva.groups.is_empty());
        assert_eq!(d.grants.len(), 1);
        assert_eq!(d.plugins["Finto"].grants.iter().map(|g| g.who.as_str()).collect::<Vec<_>>(), ["stagisti"]);
        // Un archivio della 0.9.0, senza plugin, si apre ancora.
        let mut old = serde_json::to_value(&d).unwrap();
        old.as_object_mut().unwrap().remove("plugins");
        assert!(serde_json::from_value::<Data>(old).unwrap().plugins.is_empty());
        assert!(d.grants[0].can.contains(SEE));
    }
}
