# Rubrica

Client Windows per connessioni RDP e SSH, scritto in Rust. Legge e scrive i file `confCons.xml` di
mRemoteNG: albero e configurazione a sinistra, sessioni in schede a destra.

## Uso

Avvia `rubrica.exe` e apri il file dal menu File: la volta dopo si riapre da solo.

- **Doppio clic o Invio** su una connessione la apre in una scheda. Le sessioni restano attive tutte
  insieme: per passare dall'una all'altra clicca la scheda, o la connessione nell'albero.
- **Due monitor**: tasto destro su una connessione RDP, "Connetti su tutti i monitor". Apre il Desktop
  remoto di Windows a schermo intero, e il server vede ogni schermo separato.
- Tasto destro sulla scheda: riconnetti, schermo intero, chiudi. La × o la rotellina la chiudono.
- **Configurazione**: clicca un valore per modificarlo; tasto destro per ereditarlo dalla cartella.
- Nell'albero: trascina per spostare, F2 rinomina, Canc elimina, Ctrl+N nuova, Ctrl+D duplica.
- **Barra laterale**: trascina i divisori per larghezza e altezza; la freccia in alto (o F9) la
  nasconde e la riapre; dal menu Vista si sposta a destra. La disposizione viene ricordata.
- **Ctrl+S salva.** Le modifiche valgono subito, ma il file cambia solo quando salvi.

Le scorciatoie valgono quando il focus è sulla rubrica: dentro una sessione i tasti vanno al server.

## Salvataggio

Prima di ogni salvataggio la versione precedente viene copiata accanto al file
(`nome.xml.rubrica-*.bak`, le ultime 20). Le proprietà che la rubrica non mostra restano come sono.
Se un altro programma ha cambiato il file nel frattempo, viene chiesto prima di sovrascrivere.

## Sessioni

- **SSH, Telnet, Rlogin, RAW**: PuTTY dentro la scheda. Non è incluso: viene usato PuTTYNG se
  mRemoteNG è installato, altrimenti PuTTY (0.77 o successivo). Va bene anche `PuTTYNG.exe` o
  `putty.exe` messo accanto a `rubrica.exe`, o scelto dal menu Strumenti.
- **RDP**: il controllo Desktop remoto di Windows (`mstscax`). "Connetti in una finestra separata"
  usa invece `mstsc`.
- **HTTP/HTTPS**: il browser predefinito.

## Password

Si decifrano solo al momento dell'uso e non passano mai sulla riga di comando. PuTTY le riceve da
una pipe riservata al tuo utente; il controllo RDP direttamente in memoria. Con la finestra separata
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

Il programma è `target/x86_64-pc-windows-gnu/release/rubrica.exe`. Prove: `cargo test`.

## Sicurezza

- Nessuna telemetria e nessun aggiornamento automatico: il programma si collega solo ai server che
  apri tu.
- L'eseguibile non è ancora firmato, quindi Windows o l'antivirus possono segnalarlo. Le versioni
  pubblicate sono compilate da GitHub Actions a partire da questi sorgenti, con l'impronta SHA-256.
- Un `confCons.xml` senza password propria usa una chiave pubblica: chiunque abbia il file può
  leggerne le password. Non allegarlo mai a una segnalazione.

## Licenza

GPL-2.0-or-later, vedi `LICENSE`. Progetto indipendente: non è affiliato a mRemoteNG, a PuTTY o a
Microsoft, né approvato da loro. Grazie a [mRemoteNG](https://github.com/mRemoteNG/mRemoteNG), da cui
vengono il formato del file e l'idea dell'interfaccia.
