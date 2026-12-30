//! I rami che `imsRemoteBook-server` riceve dai suoi plugin e mostra a chi ne ha il permesso.
//!
//! Un plugin del server è un programma nella cartella `plugin-server`, accanto al server. Parte con il
//! server come `programma -server` e parla un oggetto JSON per riga; quando il suo ingresso si chiude deve
//! uscire. Non sa nulla di gruppi e permessi: dice quale permesso serve per ogni comando, e il server
//! controlla prima di passarglielo.
//!
//! Il server scrive:
//! - `{"load": "..."}`, una volta all'avvio: ciò che il plugin aveva dato da conservare, o `null`;
//! - `{"run": {"n": 1, "user": "id", "node": "id", "command": "...", "values": {}, "sure": false}}`.
//!   Oltre ai comandi dei menu ci sono `rename` (valore `text`) e `move` (valori `to` e `place`, cioè
//!   `before`, `inside` o `after`).
//!
//! Il plugin scrive:
//! - `{"tree": Offer}` ogni volta che il suo ramo cambia, e sempre prima della risposta al comando che l'ha cambiato;
//! - `{"reply": {"n": 1, ...}}`, una per ogni `run`: vedi `Answer`;
//! - `{"note": {"user": "id", "text": "..."}}`: l'esito, arrivato dopo, di un comando di quell'utente.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::tree::{Bar, Node};

/// Il permesso di un comando riservato agli amministratori: non si può dare a nessun altro.
pub const ADMIN: &str = "admin";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Offer {
    /// I permessi che si possono dare, con il loro nome per esteso. `vedere` deve esserci.
    pub rights: Vec<(String, String)>,
    /// Quello che serve per rinominare e spostare.
    pub edit: String,
    /// Il padre viene prima dei figli; la radice è una sola.
    pub nodes: Vec<Offered>,
}

/// Un nodo come in `tree::Node`, con ciò che serve al server per decidere.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Offered {
    pub id: String,
    pub parent: String,
    pub icon: String,
    pub dot: u32,
    pub flags: String,
    pub text: String,
    /// Vi si possono dare permessi: valgono per ciò che contiene. L'id non va mai riusato.
    pub area: bool,
    /// (comando, testo, permesso); permesso vuoto: basta vedere.
    pub menu: Vec<(String, String, String)>,
    pub data: Vec<(String, String)>,
    pub note: String,
    #[serde(default)]
    pub bars: Vec<Bar>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Command {
    pub plugin: String,
    pub node: String,
    pub command: String,
    /// Ciò che l'utente ha scritto nella finestra chiesta con `form`.
    pub values: BTreeMap<String, String>,
    /// Ha risposto di sì alla domanda chiesta con `ask`.
    pub sure: bool,
}

/// Che cosa deve fare il programma dopo un comando. `ask` e `form` vogliono dire che non è ancora stato
/// eseguito: il programma chiede e lo rimanda completo.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Outcome {
    pub status: String,
    pub ask: String,
    pub form: Option<Form>,
    /// Solo `https://`.
    pub url: String,
    pub copy: String,
    /// Nodo da mostrare, e nodo da cominciare a rinominare.
    pub expand: String,
    pub edit: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Form {
    pub title: String,
    pub note: String,
    /// Al massimo `FIELDS`.
    pub fields: Vec<Field>,
}

pub const FIELDS: usize = 5;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Field {
    pub key: String,
    pub label: String,
    pub value: String,
    /// Vuoto, `secret` o `file` (il valore è il testo contenuto nel file scelto).
    pub kind: String,
}

/// La risposta di un plugin.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Answer {
    pub n: u64,
    /// Se c'è, non è stato fatto nulla.
    pub error: String,
    /// Tutto ciò che il plugin vuole ritrovare al prossimo avvio: il server lo cifra con il suo archivio.
    pub save: Option<String>,
    /// La frase per il registro, per esempio `ha creato "X"`. Mai una password.
    pub said: String,
    #[serde(flatten)]
    pub outcome: Outcome,
}

/// Ciò che il programma riceve quando chiede i rami.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Branches {
    pub rev: String,
    /// `None` se non è cambiato nulla rispetto a `rev`.
    pub branches: Option<Vec<Branch>>,
    /// Gli esiti arrivati dall'ultima volta, e il numero dell'ultimo.
    pub news: Vec<String>,
    pub last: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Branch {
    pub plugin: String,
    pub nodes: Vec<Node>,
}
