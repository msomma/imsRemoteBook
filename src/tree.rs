//! Il dialogo con i plugin che aggiungono un ramo all'albero.
//!
//! Un plugin è un programma nella cartella `plugin`. Parte con imsRemoteBook come
//! `programma.exe -tree <finestra>`, dove la finestra (in decimale) fa da proprietaria ai suoi
//! messaggi, e parla una riga UTF-8 alla volta, con i campi separati da tabulazioni. Quando il suo
//! ingresso si chiude deve uscire.
//!
//! Il plugin scrive tutto l'albero, ogni volta che cambia:
//!
//! ```text
//! tree
//! node <id> <id del padre, vuoto per la radice> <icona> <pallino> <opzioni> <testo>
//! menu <comando> <testo>      una voce del menu del nodo appena scritto; comando vuoto = riga
//! data <nome> <valore>        un dettaglio, mostrato in Configurazione e nel riepilogo
//! note <testo>                la riga in cima al suo riepilogo
//! bar <nome> <percentuale> <testo>   una barra di utilizzo, in cima al suo riepilogo
//! end
//! ```
//!
//! Icona: `root`, `folder`, `server`, `pc`, `info`. Pallino: 0 nessuno, 1 grigio, 2 verde, 3 rosso.
//! Opzioni, una lettera ciascuna: `m` si trascina, `f` accoglie ciò che si trascina, `r` si rinomina,
//! `o` nasce aperto, `t` ha un riepilogo: il doppio clic apre una scheda con le foglie che contiene e i
//! loro dettagli, e i primi comandi del loro menu come pulsanti. Una foglia con `t` e dei dettagli ha una
//! scheda sua: le barre, i dettagli e i suoi comandi (tranne `open`, che è il doppio clic). Un comando che inizia con `-` è mostrato spento.
//!
//! Inoltre: `status <testo>` (riga di stato), `expand <id>` (apri il nodo e mostralo), `edit <id>`
//! (comincia a rinominarlo), `open <id>` (apri il suo riepilogo).
//!
//! imsRemoteBook scrive: `run <comando> <id>`, `open <id>` (doppio clic o Invio su una foglia, o
//! riepilogo aperto o da aggiornare),
//! `expand <id>`, `collapse <id>`, `rename <id> <testo>`, `delete <id>` (Canc), `refresh` (F5) e
//! `move <id> <id di arrivo> before|inside|after`.

/// Quanto è pieno qualcosa.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Bar {
    pub name: String,
    pub percent: u32,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Node {
    pub id: String,
    pub parent: String,
    pub icon: String,
    pub dot: u32,
    pub flags: String,
    pub text: String,
    /// (comando, testo); comando vuoto per una riga di separazione.
    pub menu: Vec<(String, String)>,
    pub data: Vec<(String, String)>,
    pub note: String,
    /// Un server condiviso più vecchio non le manda.
    #[serde(default)]
    pub bars: Vec<Bar>,
}

impl Node {
    pub fn is(&self, flag: char) -> bool {
        self.flags.contains(flag)
    }
}

#[derive(Debug, PartialEq)]
pub enum Message {
    Tree(Vec<Node>),
    Status(String),
    Expand(String),
    Edit(String),
    Open(String),
}

/// Raccoglie le righe del plugin; ciò che non capisce lo ignora.
#[derive(Default)]
pub struct Reader {
    nodes: Option<Vec<Node>>,
}

impl Reader {
    pub fn line(&mut self, line: &str) -> Option<Message> {
        let line = line.trim_end_matches(['\r', '\n']);
        let (word, rest) = line.split_once('\t').unwrap_or((line, ""));
        match word {
            "tree" => self.nodes = Some(Vec::new()),
            "end" => return self.nodes.take().map(Message::Tree),
            "status" => return Some(Message::Status(rest.into())),
            "expand" => return Some(Message::Expand(rest.into())),
            "open" => return Some(Message::Open(rest.into())),
            "edit" => return Some(Message::Edit(rest.into())),
            "node" => {
                let all = self.nodes.as_mut()?;
                let f: Vec<&str> = rest.splitn(6, '\t').collect();
                let [id, parent, icon, dot, flags, text] = f[..] else { return None };
                // Il padre deve venire prima, così non esistono cerchi né nodi appesi al nulla.
                let known = |id: &str| all.iter().any(|n| n.id == id);
                if !id.is_empty() && !known(id) && (parent.is_empty() || known(parent)) {
                    let dot = dot.parse().ok().filter(|d| *d <= 3).unwrap_or(0);
                    all.push(Node { id: id.into(), parent: parent.into(), icon: icon.into(), dot, flags: flags.into(), text: text.into(), ..Default::default() });
                }
            }
            "note" => self.nodes.as_mut()?.last_mut()?.note = rest.into(),
            "bar" => {
                let node = self.nodes.as_mut()?.last_mut()?;
                let f: Vec<&str> = rest.splitn(3, '\t').collect();
                let [name, percent, text] = f[..] else { return None };
                let percent = percent.parse::<u32>().ok()?.min(100);
                node.bars.push(Bar { name: name.into(), percent, text: text.into() });
            }
            "menu" | "data" => {
                let node = self.nodes.as_mut()?.last_mut()?;
                let (k, v) = rest.split_once('\t').unwrap_or((rest, ""));
                if word == "menu" { &mut node.menu } else { &mut node.data }.push((k.into(), v.into()));
            }
            _ => {}
        }
        None
    }
}

/// Un comando per il plugin, su una riga sola qualunque cosa contenga.
pub fn command(fields: &[&str]) -> String {
    let clean: Vec<String> = fields.iter().map(|f| f.replace(['\t', '\r', '\n'], " ")).collect();
    clean.join("\t") + "\n"
}

/// Quali nodi mostrare per una ricerca: chi ha tutte le parole nel nome, nei dettagli o in un
/// antenato, e la strada per arrivarci.
pub fn search(nodes: &[Node], query: &str) -> Vec<bool> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let parent = |n: &Node| nodes.iter().position(|p| p.id == n.parent);
    let mut paths: Vec<String> = Vec::new();
    let mut shown = vec![words.is_empty(); nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        let up = parent(n);
        // Il nome della radice è quello del plugin: cercarlo mostrerebbe tutto.
        let path = up.map_or(String::new(), |p| format!("{}\n{}", paths[p], n.text.to_lowercase()));
        let text = format!("{path}\n{}", n.data.iter().map(|d| d.1.to_lowercase()).collect::<Vec<_>>().join("\n"));
        paths.push(path);
        if up.is_some() && words.iter().all(|w| text.contains(w)) {
            shown[i] = true;
            let mut at = up;
            while let Some(p) = at.filter(|p| !shown[*p]) {
                shown[p] = true;
                at = parent(&nodes[p]);
            }
        }
    }
    shown
}

/// Il risultato da scegliere: il primo nodo che da solo ha tutte le parole, o la prima foglia.
pub fn best(nodes: &[Node], query: &str) -> Option<usize> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let shown = search(nodes, query);
    let found = |test: &dyn Fn(&Node) -> bool| nodes.iter().zip(&shown).position(|(n, on)| *on && !n.data.is_empty() && test(n));
    let own = |n: &Node| {
        let text = n.data.iter().fold(n.text.to_lowercase(), |t, d| t + "\n" + &d.1.to_lowercase());
        words.iter().all(|w| text.contains(w))
    };
    found(&own).or_else(|| found(&|n| !nodes.iter().any(|c| c.parent == n.id)))
}

/// Il nodo ha una scheda tutta sua, invece dell'elenco di ciò che contiene.
pub fn is_card(nodes: &[Node], node: &Node) -> bool {
    node.is('t') && !node.data.is_empty() && !nodes.iter().any(|c| c.parent == node.id)
}

/// Gli stessi nodi senza ciò che cambia di continuo e nell'albero non si vede.
pub fn still(nodes: &[Node]) -> Vec<Node> {
    nodes.iter().map(|n| Node { bars: Vec::new(), ..n.clone() }).collect()
}

/// Le foglie con dettagli che stanno sotto `id`, a qualunque profondità.
pub fn leaves<'a>(nodes: &'a [Node], id: &'a str) -> Vec<&'a Node> {
    let mut inside = vec![id];
    let mut found: Vec<&Node> = Vec::new();
    for n in nodes {
        if inside.contains(&n.parent.as_str()) {
            inside.push(&n.id);
            found.push(n);
        }
    }
    found.retain(|n| !n.data.is_empty() && !nodes.iter().any(|c| c.parent == n.id));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<Message> {
        let mut r = Reader::default();
        text.lines().filter_map(|l| r.line(l)).collect()
    }

    #[test]
    fn albero_e_messaggi() {
        let all = read(
            "node\tx\t\tpc\t0\t\tfuori\ntree\nnode\tr\t\troot\t0\tfo\tCose\nmenu\tadd\tAggiungi...\nmenu\t\t\nnode\ts1\tr\tserver\t2\tmr\tCasa\n\
             data\tStato\tAttivo\nnode\ts1\tr\tserver\t2\t\tdoppio\nnode\tz\tnessuno\tpc\t0\t\torfano\nnode\tcorto\nboh\nend\nstatus\tciao\tmondo\r\nexpand\ts1\nend",
        );
        let [Message::Tree(n), Message::Status(s), Message::Expand(e)] = &all[..] else { panic!("{all:?}") };
        assert_eq!((n.len(), s.as_str(), e.as_str()), (2, "ciao\tmondo", "s1"));
        assert_eq!(n[0].menu, [("add".to_owned(), "Aggiungi...".to_owned()), (String::new(), String::new())]);
        assert_eq!((n[1].dot, n[1].is('m'), n[1].is('f'), n[1].data[0].1.as_str()), (2, true, false, "Attivo"));
        assert_eq!(command(&["rename", "s1", "a\tb\nrun"]), "rename\ts1\ta b run\n");
    }

    #[test]
    fn barre_e_scheda() {
        let Some(Message::Tree(n)) = read(
            "tree\nnode\ts\t\tserver\t2\tt\tCasa\ndata\tStato\tSu\nnode\tv\ts\tpc\t2\tt\tWeb\ndata\tStato\tAccesa\nbar\tCPU\t37\t1 GHz di 3\n\
             bar\tDisco\t250\tpieno\nbar\trotta\tx\ty\nbar\tcorta\nnode\tz\ts\tpc\t0\tt\tVuota\nend",
        ).pop() else { panic!() };
        let bars: Vec<(&str, u32, &str)> = n[1].bars.iter().map(|b| (b.name.as_str(), b.percent, b.text.as_str())).collect();
        assert_eq!(bars, [("CPU", 37, "1 GHz di 3"), ("Disco", 100, "pieno")]);
        assert_eq!(n.iter().map(|x| is_card(&n, x)).collect::<Vec<_>>(), [false, true, false]);
        let mut other = n.clone();
        other[1].bars[0].percent = 38;
        assert!(other != n && still(&other) == still(&n));
        // Ciò che manda un server condiviso di prima delle barre si legge lo stesso.
        let mut old = serde_json::to_value(&n[1]).unwrap();
        old.as_object_mut().unwrap().remove("bars");
        assert!(serde_json::from_value::<Node>(old).unwrap().bars.is_empty());
    }

    #[test]
    fn ricerca() {
        let Some(Message::Tree(n)) = read(
            "tree\nnode\tr\t\t\t0\t\tCose\nnode\tf\tr\t\t0\t\tClienti\nnode\ta\tf\t\t0\t\tRossi\ndata\tIP\t10.0.0.5\nnode\tb\tr\t\t0\t\tVerdi\nend",
        ).pop() else { panic!() };
        assert_eq!(search(&n, "0.0.5"), [true, true, true, false]);
        assert_eq!(search(&n, "clienti ROSSI"), [true, true, true, false]);
        assert_eq!(search(&n, "cose"), [false; 4]);
        assert_eq!(search(&n, " "), [true; 4]);
        assert_eq!((best(&n, "rossi"), best(&n, "clienti"), best(&n, "boh")), (Some(2), Some(2), None));
        assert_eq!(leaves(&n, "r").iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["a"]);
        assert!(leaves(&n, "b").is_empty());
    }
}
