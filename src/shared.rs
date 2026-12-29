//! Le connessioni condivise: ciò che si scambiano il programma e `imsRemoteBook-server`, e come
//! entrano nel `Book` accanto a quelle del file.
//!
//! Il server manda solo ciò che l'utente può vedere, senza le password: al loro posto c'è `*id`, il
//! nodo che le possiede. Si chiedono al momento dell'uso, così il server controlla e registra.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::confcons::Book;

pub const PORT: u16 = 8443;
/// Gli attributi che il server non manda mai insieme all'albero.
pub const SECRETS: [&str; 3] = ["Password", "RDGatewayPassword", "VNCProxyPassword"];

pub const SEE: &str = "vedere";
pub const USE: &str = "connettersi";
pub const READ: &str = "password";
pub const EDIT: &str = "modificare";
pub const DELETE: &str = "eliminare";

pub type Attrs = BTreeMap<String, String>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    /// Vuoto per ciò che sta alla radice.
    pub parent: String,
    pub folder: bool,
    /// Cambia a ogni modifica: serve ad accorgersi di averne incrociata una di un altro.
    pub rev: u64,
    pub attrs: Attrs,
    pub can: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tree {
    pub rev: u64,
    pub user: String,
    pub admin: bool,
    /// Permessi alla radice.
    pub can: Vec<String>,
    /// Ogni cartella precede il suo contenuto; i fratelli sono in ordine.
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Op {
    /// `after` è il fratello che precede, vuoto se è il primo.
    Create { id: String, parent: String, after: String, folder: bool, attrs: Attrs },
    /// Solo ciò che cambia; `None` toglie l'attributo.
    Update { id: String, rev: u64, attrs: BTreeMap<String, Option<String>> },
    Move { id: String, parent: String, after: String },
    Delete { id: String },
}

/// `*id`: la password c'è, e la tiene il server.
pub fn marker(id: &str) -> String {
    format!("*{id}")
}

/// Un attributo di ereditarietà (`InheritX`) e quello a cui si riferisce.
pub fn inherited(key: &str) -> Option<&str> {
    match key.strip_prefix("Inherit")? {
        "Description" => Some("Descr"),
        "UseConsoleSession" => Some("ConnectToConsole"),
        k => Some(k),
    }
}

/// Ciò che va mandato al server perché il suo albero diventi `now`.
pub fn diff(base: &[Item], now: &[Item]) -> Vec<Op> {
    let old: HashMap<&str, &Item> = base.iter().map(|i| (i.id.as_str(), i)).collect();
    let kept: HashMap<&str, &Item> = now.iter().map(|i| (i.id.as_str(), i)).collect();
    let mut ops = Vec::new();
    // I fratelli come li avrà il server dopo le operazioni già scritte.
    let mut lists: HashMap<&str, Vec<&str>> = HashMap::new();
    for i in base {
        lists.entry(&i.parent).or_default().push(&i.id);
    }
    let mut last: HashMap<&str, &str> = HashMap::new();
    for i in now {
        let after = last.insert(&i.parent, &i.id).unwrap_or("");
        let before = old.get(i.id.as_str());
        let list = lists.entry(&i.parent).or_default();
        let at = list.iter().position(|x| *x == i.id);
        // Chi è stato eliminato non conta: il server lo toglierà.
        let previous = at.map(|a| list[..a].iter().rev().find(|x| kept.contains_key(*x)).copied().unwrap_or(""));
        if previous != Some(after) {
            for l in lists.values_mut() {
                l.retain(|x| *x != i.id);
            }
            let list = lists.entry(&i.parent).or_default();
            let at = if after.is_empty() { 0 } else { list.iter().position(|x| *x == after).map_or(list.len(), |p| p + 1) };
            list.insert(at, &i.id);
            let (id, parent, after) = (i.id.clone(), i.parent.clone(), after.to_owned());
            ops.push(match before {
                Some(_) => Op::Move { id, parent, after },
                None => Op::Create { id, parent, after, folder: i.folder, attrs: i.attrs.clone() },
            });
        }
        if let Some(b) = before {
            let mut attrs: BTreeMap<String, Option<String>> =
                i.attrs.iter().filter(|(k, v)| b.attrs.get(*k) != Some(v)).map(|(k, v)| (k.clone(), Some(v.clone()))).collect();
            attrs.extend(b.attrs.keys().filter(|k| !i.attrs.contains_key(*k)).map(|k| (k.clone(), None)));
            if !attrs.is_empty() {
                ops.push(Op::Update { id: i.id.clone(), rev: b.rev, attrs });
            }
        }
    }
    // Con una cartella se ne va il suo contenuto: basta nominare lei.
    for i in base.iter().filter(|i| !kept.contains_key(i.id.as_str())) {
        if i.parent.is_empty() || kept.contains_key(i.parent.as_str()) {
            ops.push(Op::Delete { id: i.id.clone() });
        }
    }
    ops
}

impl Book {
    /// I nodi condivisi come sono adesso, con in chiaro le password scritte da poco.
    pub fn shared_items(&self) -> Vec<Item> {
        let Some(root) = self.shared else { return Vec::new() };
        self.order()
            .into_iter()
            .filter(|i| *i != root && self.is_inside(*i, root))
            .map(|i| {
                let mut attrs: Attrs = self.attrs(i).filter(|(k, _)| !matches!(*k, "Id" | "Type" | "Expanded")).map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
                for k in SECRETS {
                    if let Some(v) = attrs.get_mut(k).filter(|v| !v.is_empty() && !v.starts_with('*')) {
                        *v = self.decrypt(v).unwrap_or_default();
                    }
                }
                attrs.retain(|k, v| !SECRETS.contains(&k.as_str()) || !v.is_empty());
                let parent = self.nodes[i].parent.filter(|p| *p != root).map_or("", |p| self.id(p));
                Item { id: self.id(i).to_owned(), parent: parent.to_owned(), folder: self.nodes[i].is_folder, rev: 0, attrs, can: Vec::new() }
            })
            .collect()
    }

    /// Porta i nodi condivisi allo stato del server. Chi c'era già tiene il suo indice, perché le
    /// schede aperte lo usano; `None` li toglie tutti.
    pub fn set_shared(&mut self, name: &str, items: Option<&[Item]>) {
        let Some(items) = items else {
            self.shared = None;
            return;
        };
        let root = self.shared_root(name);
        let known: HashMap<String, usize> = (0..self.nodes.len()).filter(|i| self.is_inside(*i, root)).map(|i| (self.id(i).to_owned(), i)).collect();
        for i in known.values().chain([&root]) {
            self.nodes[*i].children.clear();
        }
        let mut here: HashMap<&str, usize> = HashMap::new();
        for item in items {
            let parent = here.get(item.parent.as_str()).copied().unwrap_or(root);
            let i = known.get(&item.id).copied();
            let i = self.put_shared(i, parent, item);
            here.insert(&item.id, i);
        }
        // Chi è sparito resta staccato: la sua scheda, se aperta, può finire il lavoro.
        for (id, i) in &known {
            if *i != root && !here.contains_key(id.as_str()) {
                self.nodes[*i].parent = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, parent: &str, attrs: &[(&str, &str)]) -> Item {
        let attrs = attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Item { id: id.into(), parent: parent.into(), folder: id.starts_with('F'), rev: 7, attrs, can: vec![] }
    }

    /// Esegue le operazioni come farebbe il server.
    fn play(base: &[Item], ops: &[Op]) -> Vec<Item> {
        let mut all = base.to_vec();
        let place = |all: &mut Vec<Item>, item: Item, after: &str| {
            let at = if after.is_empty() { 0 } else { all.iter().position(|x| x.id == after).unwrap() + 1 };
            all.insert(at, item);
        };
        for op in ops {
            match op.clone() {
                Op::Create { id, parent, after, folder, attrs } => place(&mut all, Item { id, parent, folder, attrs, rev: 7, can: vec![] }, &after),
                Op::Move { id, parent, after } => {
                    let at = all.iter().position(|x| x.id == id).unwrap();
                    let item = Item { parent, ..all.remove(at) };
                    place(&mut all, item, &after);
                }
                Op::Update { id, attrs, .. } => {
                    let i = all.iter_mut().find(|x| x.id == id).unwrap();
                    for (k, v) in attrs {
                        match v {
                            Some(v) => i.attrs.insert(k, v),
                            None => i.attrs.remove(&k),
                        };
                    }
                }
                Op::Delete { id } => {
                    let mut gone = vec![id];
                    while let Some(g) = gone.pop() {
                        gone.extend(all.iter().filter(|x| x.parent == g).map(|x| x.id.clone()));
                        all.retain(|x| x.id != g);
                    }
                }
            }
        }
        all
    }

    fn walk(all: &[Item], parent: &str) -> Vec<Item> {
        all.iter().filter(|i| i.parent == parent).flat_map(|i| [vec![i.clone()], walk(all, &i.id)].concat()).collect()
    }

    #[test]
    fn differenze() {
        let base = [item("F1", "", &[]), item("a", "F1", &[("Name", "a")]), item("b", "F1", &[]), item("F2", "", &[]), item("F3", "F2", &[]), item("c", "F3", &[]), item("d", "", &[])];
        assert!(diff(&base, &base).is_empty());
        let cases: [Vec<Item>; 6] = [
            // Ordine invertito, un nuovo in mezzo e un valore cambiato.
            vec![item("d", "", &[]), item("F2", "", &[]), item("F3", "F2", &[]), item("c", "F3", &[]), item("F1", "", &[]), item("b", "F1", &[]), item("n", "F1", &[("Name", "n")]), item("a", "F1", &[("Name", "z")])],
            // Una cartella sparisce ma il suo contenuto si salva altrove.
            vec![item("F1", "", &[]), item("c", "F1", &[]), item("a", "F1", &[("X", "1")]), item("b", "F1", &[]), item("d", "", &[])],
            // Una cartella nuova che accoglie nodi vecchi.
            vec![item("F9", "", &[]), item("F1", "F9", &[]), item("a", "F1", &[]), item("d", "F9", &[]), item("b", "", &[])],
            vec![],
            // Padre e figlio si scambiano.
            vec![item("F3", "", &[]), item("F2", "F3", &[]), item("c", "F2", &[])],
            vec![item("d", "", &[]), item("b", "", &[]), item("a", "", &[]), item("c", "", &[])],
        ];
        for now in cases {
            assert_eq!(walk(&play(&base, &diff(&base, &now)), ""), now);
        }
        // Eliminare una cartella è una sola operazione.
        assert_eq!(diff(&base, &base[..3]), [Op::Delete { id: "F2".into() }, Op::Delete { id: "d".into() }]);
    }

    #[test]
    fn nel_libro() {
        let mut b = Book::empty();
        let tree = [item("F1", "", &[("Name", "Clienti"), ("Username", "admin")]), item("a", "F1", &[("Name", "Uno"), ("Hostname", "h"), ("Password", "*F1"), ("InheritUsername", "true")])];
        b.set_shared("Condivise", Some(&tree));
        let find = |b: &Book, id: &str| b.order().into_iter().find(|i| b.id(*i) == id);
        let (f, a) = (find(&b, "F1").unwrap(), find(&b, "a").unwrap());
        assert_eq!((b.get(a, "Username"), b.is_shared(a), b.order().len()), ("admin", true, 3));
        assert!(diff(&tree, &b.shared_items()).is_empty());
        assert!(!b.to_xml().contains("Clienti"));

        // La password scritta qui parte in chiaro, quella del server resta il suo segno.
        b.set_password(a, "nuova");
        let n = b.add(Some(f), false);
        let ops = diff(&tree, &b.shared_items());
        assert!(matches!(&ops[0], Op::Update { id, attrs, .. } if id == "a" && attrs["Password"].as_deref() == Some("nuova") && attrs.len() == 1), "{ops:?}");
        assert!(matches!(&ops[1], Op::Create { parent, after, attrs, .. } if parent == "F1" && after == "a" && !attrs.contains_key("Password")));

        // Gli indici restano, chi sparisce si stacca.
        b.set_shared("Condivise", Some(&tree[..1]));
        assert_eq!((find(&b, "F1"), find(&b, "a"), b.is_shared(n)), (Some(f), None, false));
        b.set_secret(a, HashMap::from([("Password".into(), "s".into())]));
        assert_eq!(b.password(a).unwrap(), "s");
        b.set_shared("", None);
        assert!(b.order().is_empty());

        // Un libro nato vuoto si salva e si riapre.
        let local = b.add(None, false);
        b.set_password(local, "mia");
        let again = Book::parse(&b.to_xml(), None).unwrap();
        assert_eq!((again.password(again.roots[0]).unwrap(), again.name.as_str()), ("mia".into(), "Connessioni"));
    }
}
