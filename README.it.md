# imsRemoteBook

[English](README.md)

Gestore di connessioni remote per Windows, scritto in Rust: RDP, SSH, WSL e RustDesk. Legge e scrive i file `confCons.xml` di
mRemoteNG: albero e configurazione a sinistra, sessioni in schede a destra.

## Uso

Avvia `imsRemoteBook.exe` e apri il file dal menu File: la volta dopo si riapre da solo.

- **Doppio clic o Invio** su una connessione la apre in una scheda. Le sessioni restano attive tutte
  insieme: per passare dall'una all'altra clicca la scheda, o la connessione nell'albero.
- **Due monitor**: tasto destro su una connessione RDP, "Connetti su tutti i monitor". Apre il Desktop
  remoto di Windows a schermo intero, e il server vede ogni schermo separato.
- **Trasferire file**: tasto destro su una connessione SSH, "Trasferisci file". Apre
  [WinSCP](https://winscp.net) già collegato (va installato, o indicato dal menu Strumenti).
- **Pallini**: verde pieno se il server risponde, anello rosso se no, grigio se non si sa ancora. Dal
  menu Strumenti, "Controllo di raggiungibilità", si sceglie quando controllare: *Automatico*
  (all'avvio e, volendo, ogni tot minuti), *Manuale* (solo con F5 o tasto destro) o *Disattivato*.
  Con il tasto destro la scelta si cambia per una sola connessione o cartella; mRemoteNG non la
  conosce e, se salvi il file da lì, si perde.
- Tasto destro sulla scheda: riconnetti, schermo intero, chiudi. La × o la rotellina la chiudono.
- **Configurazione**: clicca un valore per modificarlo; tasto destro per ereditarlo dalla cartella.
- **Ordine**: trascina una voce fra altre due (una linea mostra dove finisce) o al centro di una
  cartella per metterla dentro; Ctrl+Su e Ctrl+Giù la spostano di un posto. Tasto destro > "Ordina per
  nome", A-Z o Z-A, vale per quella cartella; il pulsante "Ordina" per tutto l'albero, alternando i versi.
- Nell'albero: F2 rinomina, Canc elimina, Ctrl+N nuova, Ctrl+D duplica.
- **Barra laterale**: trascina i divisori per larghezza e altezza; la freccia in alto (o F9) la
  nasconde e la riapre; dal menu Vista si sposta a destra. La disposizione viene ricordata.
- **Ctrl+S salva.** Le modifiche valgono subito, ma il file cambia solo quando salvi.

Le scorciatoie valgono quando il focus è su imsRemoteBook: dentro una sessione i tasti vanno al server.

## Connessioni condivise

Per usare le stesse connessioni e password in più persone c'è `imsRemoteBook-server`, per Windows e Linux: utenti,
gruppi, permessi per cartella e un registro di chi ha usato che cosa. Ci si collega da Strumenti > "Server
condiviso": compare un ramo "Connessioni condivise" accanto alle tue, e ognuno vi trova solo ciò che può vedere.
Le modifiche a quel ramo si salvano subito sul server; il tuo file resta com'è. Le password restano sul server e
arrivano solo quando servono. Come si installa: [`server/LEGGIMI.md`](server/LEGGIMI.md). Senza server non cambia nulla.

## Salvataggio

Prima di ogni salvataggio la versione precedente viene copiata accanto al file
(`nome.xml.imsRemoteBook-*.bak`, le ultime 20). Le proprietà che imsRemoteBook non mostra restano come sono.
Se un altro programma ha cambiato il file nel frattempo, viene chiesto prima di sovrascrivere.

## Sessioni

- **SSH, Telnet, Rlogin, RAW**: PuTTY dentro la scheda. Non è incluso: viene usato PuTTYNG se
  mRemoteNG è installato, altrimenti PuTTY (0.77 o successivo). Va bene anche `PuTTYNG.exe` o
  `putty.exe` messo accanto a `imsRemoteBook.exe`, o scelto dal menu Strumenti.
- **RDP**: il controllo Desktop remoto di Windows (`mstscax`). "Connetti in una finestra separata"
  usa invece `mstsc`.
- **WSL**: il terminale Linux di questo computer. Si indica il nome della distribuzione, o
  niente per quella predefinita.
- **RustDesk**: usa il programma installato e ne ospita la sessione in una scheda. Va indicato l'ID; la
  password salvata gli viene passata con un messaggio diretto, non sulla riga di comando. Con il
  tasto destro ci sono "Trasferisci file" e "Connetti in una finestra separata". Nel file è
  un'applicazione esterna di nome `RustDesk`, che mRemoteNG conserva.
  Con un server proprio (self hosted) scrivilo in "Server RustDesk"; la "Chiave del server" si scrive
  una volta sola e vale per tutte le connessioni con quel server. Senza server si usa quello pubblico.
  Per avere più sessioni in schede separate, in RustDesk togli la spunta a Impostazioni > Generale >
  "Apri connessione in una nuova scheda". RustDesk non deve essere aperto come amministratore.
  Il suo pulsante di schermo intero funziona: uscendone la sessione torna nella scheda. Si può anche
  riportarla con tasto destro sulla scheda > "Riporta RustDesk nella scheda".
- **HTTP/HTTPS**: il browser predefinito.
- **Plugin**: ogni programma `.exe` nella cartella `plugin`, accanto a `imsRemoteBook.exe`, parte con il
  programma e aggiunge il suo ramo all'albero, sotto le connessioni, con menu, cartelle e un riepilogo in
  una scheda, anche con barre di utilizzo. Il dialogo fra i due è descritto in `src/tree.rs`; quello con i plugin del server condiviso, che
  hanno permessi per utente, in `src/branch.rs`. Mettici solo programmi di cui ti fidi.

## Chiavi SSH

1. Crea una chiave con PuTTYgen e salvala come `.ppk`.
2. Nella configurazione della connessione clicca "Chiave SSH" e scegli il file.
3. Tasto destro sulla connessione, "Copia comando per autorizzare la chiave": incollalo una volta nel
   terminale del server.

Per usarla su molti server impostala sulla cartella, poi tasto destro sulla proprietà, "Usa per tutto
il contenuto della cartella": vale per tutte le Opzioni SSH, dove la chiave è salvata come `-i`. La
password resta nel file e serve se il server non accetta la chiave.

## Password

Si decifrano solo al momento dell'uso e non passano mai sulla riga di comando. PuTTY e WinSCP le
ricevono da una pipe riservata al tuo utente; RustDesk da un messaggio alla sua finestra; il controllo RDP direttamente in memoria. Con la finestra separata
mstsc le legge da Gestione credenziali, da cui vengono poi tolte.

## Limiti

- Formati 2.6 - 2.9, cifratura AES/GCM (quella predefinita). Non i file protetti con DPAPI.
- Niente VNC, tunnel SSH fra connessioni, comandi di apertura o credenziali da servizi esterni.
- In scheda, "Dischi locali" è disattivato se sono collegate unità di rete: il controllo di Windows
  le condividerebbe tutte. Nella finestra separata, con le opzioni della connessione, funziona.

## Compilare

Su Windows, con gli strumenti C++ di Visual Studio: `cargo build --release`.

Da Linux o WSL (Ubuntu/Debian):

```bash
sudo apt install gcc-mingw-w64-x86-64
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

Il programma è `target/x86_64-pc-windows-gnu/release/imsRemoteBook.exe`. Prove: `cargo test --workspace`.
Il server si compila con `cargo build --release -p ims-remote-book-server`, anche su Linux.

## Sicurezza

- Nessuna telemetria e nessun aggiornamento automatico: il programma contatta solo i server del tuo
  file e, se lo imposti, il server condiviso, di cui controlla il certificato prima di inviare qualsiasi cosa. Per i pallini apre e chiude una connessione, senza inviare nulla: nei registri dei server può
  comparire come tentativo a vuoto.
- L'eseguibile non è ancora firmato, quindi Windows o l'antivirus possono segnalarlo. Le versioni
  pubblicate sono compilate da GitHub Actions a partire da questi sorgenti, con l'impronta SHA-256.
- Un `confCons.xml` senza password propria usa una chiave pubblica: chiunque abbia il file può
  leggerne le password. Non allegarlo mai a una segnalazione.

## Licenza

GPL-2.0-or-later, vedi `LICENSE`. Progetto indipendente: non è affiliato a mRemoteNG, a PuTTY, a
RustDesk o a Microsoft, né approvato da loro. Grazie a [mRemoteNG](https://github.com/mRemoteNG/mRemoteNG), da cui
vengono il formato del file, l'idea dell'interfaccia e lo stile dell'icona.
