# imsRemoteBook

Client Windows (RDP e SSH in schede) in Rust, compatibile con i `confCons.xml` di mRemoteNG.
Fino alla 0.4.4 si chiamava Rubrica. `README.md` è in inglese e `README.it.md` in italiano: vanno
aggiornati insieme. Interfaccia, commenti e messaggi sono in italiano; i nomi nel codice sono in inglese.

## Comandi

```bash
cargo test --workspace                                  # nucleo e server, gira anche su Linux/WSL
cargo run -p ims-remote-book-server                     # server delle connessioni condivise
cargo clippy --target x86_64-pc-windows-gnu             # senza avvisi
cargo build --release --target x86_64-pc-windows-gnu    # serve gcc-mingw-w64-x86-64
CONFCONS_FILE=/percorso/confCons.xml cargo test -- --include-ignored   # riscrittura di un file vero, in memoria
```

Da WSL, copia l'exe su un disco Windows (`/mnt/c/...`) prima di avviarlo.

## Struttura

- `src/lib.rs`: nucleo senza Windows. `confcons` (lettura, scrittura, cifratura), `props` (tabella
  delle proprietà mostrate), `plan` (argomenti per PuTTY, mstsc,
  WinSCP e WSL, chiavi SSH, file .rdp), `check` (quali server rispondono), `storage` (salvataggio
  atomico e copie `.bak`).
- `src/main.rs`: programma Windows. `app` (finestra, albero, configurazione, schede), `session` (una
  scheda), `rdp` e `com` (controllo ActiveX mstscax), `launch` (PuTTY, mstsc, WinSCP, WSL),
  `rustdesk` (comando e scheda), `settings`, `win`
  (credenziali, pipe, appunti).

- `src/shared.rs`: ciò che programma e server si scambiano, e i nodi condivisi dentro il `Book` (non vanno nel file).
  `src/app/shared.rs` è il ramo "Connessioni condivise", `src/remote.rs` le richieste HTTPS.
- `src/branch.rs`: il dialogo fra server e suoi plugin (cartella `plugin-server`) e ciò che ne arriva al programma, che
  lo mostra con `src/app/branches.rs`. Per ogni comando il plugin dice il permesso; a controllarlo è `server/src/plugins.rs`.
- `server/`: `imsRemoteBook-server`. `model` (utenti, permessi e operazioni, puro e con test), `api` (sessioni e
  richieste), `net` (HTTPS), `vault` (file cifrati), `web/` (pagina di gestione).

## Regole

- **Connessioni condivise**: decide sempre il server; il programma spegne solo le voci. Le password non viaggiano con
  l'albero: al loro posto c'è `*id`, e si chiedono con `wait_secret`, che poi ripete l'azione. Ogni nuova operazione
  deve reggere `nessun_giro_per_leggere_le_password`. Dopo una modifica chiama `changed()`, non `set_dirty`.
- WinHTTP manda le intestazioni prima che si possa controllare il certificato: niente segreti lì, solo nel contenuto.

- **Segreti**: mai un `confCons.xml` vero nel repository, nei log, nelle prove o in una segnalazione.
  Le fixture sono finte e nascono da `tests/genera_fixture.py`.
- Password mai sulla riga di comando: pipe riservata per PuTTY e WinSCP, memoria per l'RDP, Gestione
  credenziali (poi ripulita) per mstsc.
- Il file dell'utente non deve perdere nulla: attributi e nodi sconosciuti si conservano nell'ordine
  originale. Se tocchi `confcons`, prova anche `riscrittura_senza_perdite` e `file_reale`.
- In `app.rs` non tenere mai un prestito `RefCell` durante `SendMessage` o altre chiamate che fanno
  girare messaggi: la procedura della finestra rientra e va in panico. Attenzione alle condizioni di
  `while`, `if let` e `match`, che allungano la vita del prestito.
- Il controllo RDP si distrugge solo a disconnessione avvenuta (elenco `closing`).
- "Chiave SSH" (`props::SSH_KEY`) non è un attributo del file: è `-i` dentro `SSHOptions`, così il file
  resta compatibile con mRemoteNG. Per l'ereditarietà usa `Prop::attr()`, non `key`.
- RustDesk nel file è `Protocol="IntApp"` con `ExtApp="RustDesk"`: mRemoteNG trasforma in RDP i protocolli
  che non conosce. Usa `plan::protocol`/`kind_of`, mai l'attributo `Protocol` da solo. È AGPL-3.0: si
  avvia e se ne ospita la finestra (`rustdesk.rs`), non si incorpora codice. Server e chiave propri stanno in `UserField` (`server?key=...`).
- Schermo intero di RustDesk: cambia prima la cornice e poi le misure, sulla finestra interna. Non la si
  riadatta finché non è ferma fra due controlli (`seen`), altrimenti si annulla l'ingrandimento; quando è
  grande come lo schermo la si fa uscire (`go_full`) e quando cambia misura rientra (`attach`). Per
  provarlo in Wine serve un gestore finestre (openbox): senza, ogni `SetParent` si ferma 2 secondi.
- RustDesk si comanda con `WM_COPYDATA` e un link `rustdesk://` (vi sta la password: mai sulla riga di
  comando). La finestra della sessione (`RustdeskMultiWindow`) RustDesk la nasconde e la riusa: va
  sempre restituita con `release` prima di distruggere il riquadro. Da finestra interna non sa se ha
  il focus: glielo dice `set_focused`, altrimenti cattura la tastiera anche fuori.
- `RubricaControllo` (`plan::CHECK`) è un attributo nostro: mRemoteNG lo ignora e lo perde se salva.
- Un plugin è un programma separato che aggiunge un ramo all'albero parlando per righe (`src/tree.rs`, puro e
  con test; processi in `plugin.rs`, riepiloghi in `table.rs`). Nell'albero i suoi nodi hanno lParam sotto
  `ROOT` (`extra_param`): prima di usare un lParam come indice controlla che sia >= 0. Non riceve mai
  password. Qui sta solo il meccanismo: i plugin hanno i loro progetti, e quelli privati non vanno nominati
  in questo repository.
- GUI in Win32 puro: i toolkit che disegnano da sé finiscono sotto le finestre incorporate.
- Non copiare codice da mRemoteNG; non aggiungere eseguibili di terzi al repository.
- Non aggirare gli antivirus (packer, offuscamento, esclusioni): i falsi positivi si segnalano.

## Versioni

La versione sta in `Cargo.toml`, `server/Cargo.toml`, `res/app.rc` e `res/app.manifest`; una prova controlla che coincidano.
Un tag `vX.Y.Z` fa compilare e pubblicare la release da `.github/workflows/build.yml`.

## Stato

- Provato sotto Wine con un controllo RDP finto. L'RDP in scheda con il vero `mstscax` è da
  confermare su Windows. Lo stesso per la scheda WSL, provata con un `wsl.exe` finto. WinSCP e PuTTY
  sono stati provati veri, contro un server SSH locale. Lo stesso per RustDesk 1.4.6 (Wine,
  renderer vulkan), in scheda verso un peer Linux locale: immagine, password, mouse e tastiera. Sotto
  Wine RustDesk ogni tanto cade da solo (`mio named_pipe`), anche senza scheda. Non provato: RustDesk
  aperto come amministratore.
- L'exe 0.2.0 non firmato è stato segnalato da un antivirus: nome del rilevamento da accertare.
- Obiettivo: firma gratuita con SignPath Foundation (https://signpath.org/terms.html).
