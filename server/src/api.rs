//! Le richieste: chi è entrato, che cosa chiede, che cosa finisce nel registro.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use ims_remote_book::shared::Op;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{
    model::{new_id, Admin, Data, User, MIN_PASSWORD},
    vault::Vault,
};

/// Una sessione inutilizzata scade; il programma la rinnova finché è aperto.
const IDLE: Duration = Duration::from_secs(12 * 3600);
const TRIES: u32 = 5;

pub struct Request {
    pub method: String,
    pub path: String,
    pub token: String,
    pub body: Vec<u8>,
    pub from: IpAddr,
}

pub struct Reply {
    pub status: u16,
    pub kind: &'static str,
    pub body: Vec<u8>,
}

struct Session {
    user: String,
    seen: Instant,
}

struct State {
    vault: Vault,
    data: Data,
    /// Per impronta del gettone: in memoria il gettone non resta.
    sessions: HashMap<[u8; 32], Session>,
}

pub struct Server {
    state: Mutex<State>,
    /// Un solo calcolo per volta: costa memoria, e chi tenta a raffica non deve esaurirla.
    hashing: Mutex<()>,
    failures: Mutex<HashMap<String, (u32, Instant)>>,
    dummy: String,
}

type Answer = Result<Value, (u16, String)>;

fn bad(s: impl Into<String>) -> (u16, String) {
    (400, s.into())
}

pub fn hash(password: &str) -> String {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).expect("generatore casuale di sistema");
    let salt = SaltString::encode_b64(&salt).unwrap();
    Argon2::default().hash_password(password.as_bytes(), &salt).unwrap().to_string()
}

fn parse<T: DeserializeOwned>(r: &Request) -> Result<T, (u16, String)> {
    serde_json::from_slice(&r.body).map_err(|e| bad(format!("Richiesta non valida: {e}")))
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn key(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

impl State {
    /// Prepara la modifica su una copia: se il salvataggio non riesce non è successo nulla.
    fn change<T>(&mut self, f: impl FnOnce(&mut Data) -> Result<T, String>) -> Result<T, (u16, String)> {
        let mut new = self.data.clone();
        let done = f(&mut new).map_err(|e| (409, e))?;
        self.vault.save(&new).map_err(|e| (500, e))?;
        self.data = new;
        Ok(done)
    }

    fn log(&self, who: &str, r: &Request, what: &str) -> Result<(), (u16, String)> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        self.vault.log(now, who, &r.from.to_string(), what).map_err(|e| (500, e))
    }

    fn user(&mut self, token: &str) -> Result<User, (u16, String)> {
        self.sessions.retain(|_, s| s.seen.elapsed() < IDLE);
        let session = self.sessions.get_mut(&key(token));
        let user = session.and_then(|s| {
            s.seen = Instant::now();
            self.data.users.iter().find(|u| u.id == s.user && !u.disabled).cloned()
        });
        user.ok_or((401, "Devi entrare di nuovo".into()))
    }
}

impl Server {
    pub fn new(vault: Vault, data: Data) -> Self {
        let state = Mutex::new(State { vault, data, sessions: HashMap::new() });
        Self { state, hashing: Mutex::new(()), failures: Mutex::default(), dummy: hash("nessuno") }
    }

    fn verify(&self, hash: &str, password: &str) -> bool {
        let _one = lock(&self.hashing);
        PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
    }

    /// Dopo qualche errore si aspetta sempre di più, per quell'utente da quell'indirizzo.
    fn waiting(&self, key: &str) -> Option<u64> {
        let mut all = lock(&self.failures);
        all.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(3600));
        let (n, at) = all.get(key)?;
        let wait = Duration::from_secs(15 << n.checked_sub(TRIES)?.min(6));
        wait.checked_sub(at.elapsed()).map(|d| d.as_secs() + 1)
    }

    fn check_password(&self, r: &Request, name: &str, hash: Option<&str>, password: &str) -> Result<(), (u16, String)> {
        let who = format!("{} {}", r.from, name.trim().to_lowercase().chars().take(64).collect::<String>());
        if let Some(s) = self.waiting(&who) {
            return Err((429, format!("Troppi tentativi: riprova fra {s} secondi")));
        }
        // Il conto sale prima della verifica: più tentativi insieme non lo aggirano.
        lock(&self.failures).entry(who.clone()).and_modify(|f| *f = (f.0 + 1, Instant::now())).or_insert((1, Instant::now()));
        // Un utente che non c'è costa lo stesso tempo di uno che c'è.
        if !(self.verify(hash.unwrap_or(&self.dummy), password) && hash.is_some()) {
            return Err((403, "Nome utente o password errati".into()));
        }
        lock(&self.failures).remove(&who);
        Ok(())
    }

    fn login(&self, r: &Request) -> Answer {
        #[derive(Deserialize)]
        struct Login {
            user: String,
            password: String,
        }
        let l: Login = parse(r)?;
        let found = lock(&self.state).data.user_named(&l.user).filter(|u| !u.disabled).cloned();
        if let Err(e) = self.check_password(r, &l.user, found.as_ref().map(|u| u.hash.as_str()), &l.password) {
            if e.0 == 403 {
                let name: String = l.user.chars().filter(|c| !c.is_control()).take(64).collect();
                lock(&self.state).log(&name, r, "accesso rifiutato")?;
            }
            return Err(e);
        }
        let (user, token) = (found.unwrap(), new_id() + &new_id());
        let mut s = lock(&self.state);
        s.log(&user.name, r, "è entrato")?;
        s.sessions.insert(key(&token), Session { user: user.id, seen: Instant::now() });
        Ok(json!({ "token": token, "user": user.name, "admin": user.admin, "must_change": user.must_change }))
    }

    fn change_password(&self, r: &Request, user: &User) -> Answer {
        #[derive(Deserialize)]
        struct Change {
            old: String,
            new: String,
        }
        let c: Change = parse(r)?;
        self.check_password(r, &user.name, Some(&user.hash), &c.old)?;
        if c.new.chars().count() < MIN_PASSWORD || c.new == c.old {
            return Err(bad(format!("La nuova password deve essere diversa e avere almeno {MIN_PASSWORD} caratteri")));
        }
        let new = {
            let _one = lock(&self.hashing);
            hash(&c.new)
        };
        let mut s = lock(&self.state);
        s.change(|d| {
            let u = d.users.iter_mut().find(|u| u.id == user.id).ok_or("L'utente non c'è più")?;
            (u.hash, u.must_change) = (new, false);
            Ok(())
        })?;
        let mine = key(&r.token);
        s.sessions.retain(|k, x| x.user != user.id || *k == mine);
        s.log(&user.name, r, "ha cambiato la sua password")?;
        Ok(json!({}))
    }

    fn api(&self, r: &Request) -> Answer {
        let post = r.method == "POST";
        if !post && r.method != "GET" {
            return Err((405, "Metodo non previsto".into()));
        }
        if post && r.path == "/api/login" {
            return self.login(r);
        }
        let user = lock(&self.state).user(&r.token)?;
        match (post, r.path.as_str()) {
            (true, "/api/password") => return self.change_password(r, &user),
            (true, "/api/logout") => {
                lock(&self.state).sessions.remove(&key(&r.token));
                return Ok(json!({}));
            }
            _ if user.must_change => return Err((428, "Prima devi cambiare la password".into())),
            _ => {}
        }
        let mut s = lock(&self.state);
        // Nel frattempo potrebbe essere cambiato.
        let user = s.user(&r.token)?;
        match (post, r.path.as_str()) {
            (true, "/api/tree") => {
                #[derive(Deserialize)]
                struct Seen {
                    rev: u64,
                }
                let q: Seen = parse(r)?;
                Ok(if q.rev == s.data.rev { Value::Null } else { json!(s.data.tree(&user)) })
            }
            (true, "/api/ops") => {
                #[derive(Deserialize)]
                struct Ops {
                    ops: Vec<Op>,
                }
                let o: Ops = parse(r)?;
                for line in s.change(|d| d.apply(&user, o.ops))? {
                    s.log(&user.name, r, &line)?;
                }
                Ok(json!(s.data.tree(&user)))
            }
            (true, "/api/secret") => {
                #[derive(Deserialize)]
                struct Secret {
                    id: String,
                    read: bool,
                }
                let q: Secret = parse(r)?;
                let (name, all) = s.data.secrets(&user, &q.id, q.read).map_err(|e| (409, e))?;
                // Prima il registro: se non si può scrivere, la password non esce.
                s.log(&user.name, r, &format!("{} \"{name}\"", if q.read { "ha letto la password di" } else { "si è collegato a" }))?;
                Ok(json!(all))
            }
            (_, p) if p.starts_with("/api/admin/") && !user.admin => Err((403, "Solo gli amministratori possono farlo".into())),
            (false, "/api/admin/state") => {
                let users: Vec<Value> = s.data.users.iter().map(|u| json!({ "id": u.id, "name": u.name, "admin": u.admin, "disabled": u.disabled, "groups": u.groups })).collect();
                let folders: Vec<Value> = s.data.tree(&user).items.iter().filter(|i| i.folder).map(|i| json!({ "id": i.id, "parent": i.parent, "name": i.attrs.get("Name") })).collect();
                Ok(json!({ "users": users, "groups": s.data.groups, "grants": s.data.grants, "folders": folders }))
            }
            (false, "/api/admin/log") => Ok(json!(s.vault.read_log(500))),
            (true, "/api/admin/do") => {
                let op: Admin = parse(r)?;
                let _one = lock(&self.hashing);
                let (said, close) = s.change(|d| d.admin(op, hash))?;
                if let Some(id) = close {
                    s.sessions.retain(|_, x| x.user != id);
                }
                s.log(&user.name, r, &said)?;
                Ok(json!({}))
            }
            _ => Err((404, "Non trovato".into())),
        }
    }

    pub fn answer(&self, r: &Request) -> Reply {
        let page = |kind, body: &str| Reply { status: 200, kind, body: body.as_bytes().to_vec() };
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/") => return page("text/html; charset=utf-8", include_str!("../web/index.html")),
            ("GET", "/app.js") => return page("text/javascript; charset=utf-8", include_str!("../web/app.js")),
            ("GET", "/style.css") => return page("text/css; charset=utf-8", include_str!("../web/style.css")),
            _ => {}
        }
        let (status, body) = match self.api(r) {
            Ok(v) => (200, v),
            Err((status, e)) => (status, json!({ "error": e })),
        };
        Reply { status, kind: "application/json", body: body.to_string().into_bytes() }
    }
}
