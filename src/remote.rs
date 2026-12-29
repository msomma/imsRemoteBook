//! Il collegamento a `imsRemoteBook-server`: un thread fa una richiesta per volta, nell'ordine in cui
//! arrivano, così una password chiesta subito dopo una modifica vede già la modifica.

use std::{
    collections::HashMap,
    ptr::{null, null_mut},
    sync::mpsc::{channel, Receiver, Sender},
};

use ims_remote_book::{
    branch::{Branches, Command, Outcome},
    shared::{Op, Tree},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use windows_sys::Win32::{
    Foundation::GetLastError,
    Networking::WinHttp::*,
    Security::Cryptography::{CertFreeCertificateContext, CERT_CONTEXT},
};

use crate::win::wide;

const MAX_REPLY: usize = 64 << 20;

#[derive(Clone, Default)]
pub struct Login {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    /// Impronta del certificato accettata.
    pub cert: String,
}

pub enum Job {
    Tree { rev: u64 },
    Ops(Vec<Op>),
    Secret { node: usize, id: String, read: bool },
    Password { new: String },
    Branches { rev: String, last: u64 },
    Command(Command),
}

pub enum Reply {
    /// Il certificato non è quello accettato (o non se n'è ancora accettato uno).
    Cert(String),
    /// Nome utente o password rifiutati.
    Denied(String),
    MustChange,
    PasswordChanged(Result<String, String>),
    Tree(Tree),
    /// Le modifiche sono passate: l'albero che ne risulta.
    Done(Tree),
    Same,
    /// Le modifiche non sono passate.
    Refused(String),
    Secret(usize, Result<HashMap<String, String>, String>),
    Branches(Result<Branches, String>),
    Command(Command, Box<Result<Outcome, String>>),
    Offline(String),
}

enum Failure {
    Net(String),
    Cert(String),
    /// La risposta è un errore del server.
    Status(u16, String),
}

pub struct Remote {
    jobs: Sender<Job>,
    pub inbox: Receiver<Reply>,
}

impl Remote {
    /// Parte subito: entra e chiede le connessioni. Il thread finisce quando `Remote` si perde.
    pub fn start(login: Login) -> Self {
        let ((jobs, todo), (out, inbox)) = (channel(), channel());
        std::thread::spawn(move || {
            let mut w = Worker { login, token: String::new() };
            while let Ok(job) = todo.recv() {
                if out.send(w.run(job)).is_err() {
                    break;
                }
            }
            if !w.token.is_empty() {
                let _ = w.post("logout", json!({}));
            }
        });
        let me = Self { jobs, inbox };
        me.send(Job::Tree { rev: 0 });
        me
    }

    pub fn send(&self, job: Job) {
        let _ = self.jobs.send(job);
    }
}

struct Worker {
    login: Login,
    token: String,
}

impl Worker {
    fn run(&mut self, job: Job) -> Reply {
        let r = match &job {
            Job::Tree { rev } => self.ask("tree", json!({ "rev": rev })),
            Job::Ops(ops) => self.ask("ops", json!({ "ops": ops })),
            Job::Secret { id, read, .. } => self.ask("secret", json!({ "id": id, "read": read })),
            Job::Password { new } => self.ask("password", json!({ "old": self.login.password, "new": new })),
            Job::Branches { rev, last } => self.ask("branches", json!({ "rev": rev, "last": last })),
            Job::Command(c) => self.ask("command", json!(c)),
        };
        let v = match r {
            Ok(v) => v,
            Err(Failure::Cert(c)) => return Reply::Cert(c),
            Err(Failure::Status(428, _)) => return Reply::MustChange,
            Err(Failure::Status(403 | 429, e)) if self.token.is_empty() => return Reply::Denied(e),
            Err(Failure::Net(e) | Failure::Status(_, e)) => {
                return match job {
                    Job::Tree { .. } => Reply::Offline(e),
                    Job::Ops(_) => Reply::Refused(e),
                    Job::Secret { node, .. } => Reply::Secret(node, Err(e)),
                    Job::Password { .. } => Reply::PasswordChanged(Err(e)),
                    Job::Branches { .. } => Reply::Branches(Err(e)),
                    Job::Command(c) => Reply::Command(c, Box::new(Err(e))),
                }
            }
        };
        let bad = |_| "Risposta del server non riconosciuta: programma e server hanno versioni diverse?".to_owned();
        match job {
            Job::Secret { node, .. } => Reply::Secret(node, serde_json::from_value(v).map_err(bad)),
            Job::Password { new } => {
                self.login.password = new.clone();
                Reply::PasswordChanged(Ok(new))
            }
            Job::Branches { .. } => Reply::Branches(serde_json::from_value(v).map_err(bad)),
            Job::Command(c) => Reply::Command(c, Box::new(serde_json::from_value(v).map_err(bad))),
            Job::Ops(_) => serde_json::from_value(v).map_or_else(|e| Reply::Refused(bad(e)), Reply::Done),
            _ if v.is_null() => Reply::Same,
            _ => serde_json::from_value(v).map_or_else(|e| Reply::Offline(bad(e)), Reply::Tree),
        }
    }

    /// Entra se serve; se la sessione è scaduta (o il server è ripartito) rientra una volta.
    fn ask(&mut self, what: &str, body: Value) -> Result<Value, Failure> {
        if !self.token.is_empty() {
            match self.post(what, body.clone()) {
                Err(Failure::Status(401, _)) => self.token.clear(),
                r => return r,
            }
        }
        let v = self.post("login", json!({ "user": self.login.user, "password": self.login.password }))?;
        self.token = v["token"].as_str().unwrap_or("").to_owned();
        self.post(what, body)
    }

    /// Il gettone sta nel contenuto e non nelle intestazioni, che partono prima del controllo del certificato.
    fn post(&self, what: &str, mut body: Value) -> Result<Value, Failure> {
        body["token"] = json!(self.token);
        let (status, text) = send(&self.login, &format!("/api/{what}"), &body.to_string())?;
        let v: Value = serde_json::from_slice(&text).map_err(|_| Failure::Net("A questo indirizzo non risponde un server di imsRemoteBook".into()))?;
        if status == 200 {
            return Ok(v);
        }
        Err(Failure::Status(status as u16, v["error"].as_str().unwrap_or("Errore del server").to_owned()))
    }
}

// ---- HTTPS ----------------------------------------------------------------------------------

/// Un handle di WinHTTP, chiuso da solo.
struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: handle nostro, chiuso una volta sola.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn wrap(h: *mut core::ffi::c_void) -> Result<Handle, Failure> {
    if h.is_null() { Err(last()) } else { Ok(Handle(h)) }
}

fn last() -> Failure {
    // SAFETY: semplice lettura.
    Failure::Net(match unsafe { GetLastError() } {
        ERROR_WINHTTP_TIMEOUT => "Il server condiviso non risponde".into(),
        ERROR_WINHTTP_NAME_NOT_RESOLVED => "Il nome del server condiviso non esiste".into(),
        ERROR_WINHTTP_CANNOT_CONNECT => "Il server condiviso non è raggiungibile".into(),
        ERROR_WINHTTP_CONNECTION_ERROR => "La connessione con il server condiviso si è interrotta".into(),
        ERROR_WINHTTP_SECURE_FAILURE | ERROR_WINHTTP_SECURE_CHANNEL_ERROR => "Connessione protetta con il server condiviso non riuscita".into(),
        e => format!("Errore di rete {e}"),
    })
}

fn fingerprint(r: &Handle) -> Result<String, Failure> {
    // SAFETY: WinHTTP riempie il puntatore; il contesto si libera qui.
    unsafe {
        let mut c: *const CERT_CONTEXT = null();
        let mut n = size_of::<*const CERT_CONTEXT>() as u32;
        if WinHttpQueryOption(r.0, WINHTTP_OPTION_SERVER_CERT_CONTEXT, &mut c as *mut _ as _, &mut n) == 0 || c.is_null() {
            return Err(last());
        }
        let hash = Sha256::digest(std::slice::from_raw_parts((*c).pbCertEncoded, (*c).cbCertEncoded as usize));
        CertFreeCertificateContext(c);
        Ok(hash.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":"))
    }
}

fn send(l: &Login, path: &str, body: &str) -> Result<(u32, Vec<u8>), Failure> {
    // SAFETY: stringhe terminate da zero, buffer con la lunghezza dichiarata; gli handle passano a `Handle`
    // e si chiudono in ordine inverso.
    unsafe {
        let session = wrap(WinHttpOpen(wide("imsRemoteBook").as_ptr(), WINHTTP_ACCESS_TYPE_NO_PROXY, null(), null(), 0))?;
        WinHttpSetTimeouts(session.0, 5000, 5000, 15000, 30000);
        let connection = wrap(WinHttpConnect(session.0, wide(&l.host).as_ptr(), l.port, 0))?;
        let r = wrap(WinHttpOpenRequest(connection.0, wide("POST").as_ptr(), wide(path).as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE))?;
        let option = |id: u32, value: u32| WinHttpSetOption(r.0, id, &value as *const u32 as _, 4);
        option(WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER);
        // A dire se il certificato è buono è l'impronta, qui sotto.
        option(
            WINHTTP_OPTION_SECURITY_FLAGS,
            SECURITY_FLAG_IGNORE_UNKNOWN_CA | SECURITY_FLAG_IGNORE_CERT_DATE_INVALID | SECURITY_FLAG_IGNORE_CERT_CN_INVALID | SECURITY_FLAG_IGNORE_CERT_WRONG_USAGE,
        );
        let headers = wide("Content-Type: application/json");
        if WinHttpSendRequest(r.0, headers.as_ptr(), u32::MAX, null(), 0, body.len() as u32, 0) == 0 {
            return Err(last());
        }
        let seen = fingerprint(&r)?;
        // Prima di inviare il contenuto, dove sta la password.
        if seen != l.cert {
            return Err(Failure::Cert(seen));
        }
        let mut n = 0;
        if WinHttpWriteData(r.0, body.as_ptr() as _, body.len() as u32, &mut n) == 0 || WinHttpReceiveResponse(r.0, null_mut()) == 0 {
            return Err(last());
        }
        let (mut status, mut size) = (0u32, 4u32);
        if WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(), &mut status as *mut u32 as _, &mut size, null_mut()) == 0 {
            return Err(last());
        }
        let (mut out, mut buf) = (Vec::new(), vec![0u8; 32 << 10]);
        loop {
            if WinHttpReadData(r.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n) == 0 {
                return Err(last());
            }
            if n == 0 {
                return Ok((status, out));
            }
            out.extend_from_slice(&buf[..n as usize]);
            if out.len() > MAX_REPLY {
                return Err(Failure::Net("Risposta troppo grande".into()));
            }
        }
    }
}
