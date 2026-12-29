# imsRemoteBook-server

Connessioni e password condivise fra colleghi, con utenti e permessi. È facoltativo: senza, imsRemoteBook
continua a usare solo il tuo file.

## Avviarlo

- **Windows**: apri il Prompt nella cartella e scrivi `imsRemoteBook-server.exe`. Windows chiederà se accettare
  connessioni dalla rete: consenti solo le reti private.
- **Linux o WSL**:

  ```bash
  chmod +x imsRemoteBook-server
  ./imsRemoteBook-server
  ```

La prima volta mostra la password provvisoria dell'utente `admin` e l'impronta del certificato: tienile da parte.
Resta acceso finché la finestra è aperta. Con `--aiuto` elenca le opzioni (porta, cartelle).

**Dalla WSL** gli altri PC di solito non lo raggiungono. Su Windows 11 scrivi in `C:\Users\TUO_NOME\.wslconfig`

```ini
[wsl2]
networkingMode=mirrored
```

poi esegui `wsl --shutdown`, riapri la WSL e consenti la porta 8443 nel firewall di Windows. Per usarlo
davvero è meglio una piccola macchina Linux sempre accesa.

## Collegarsi

1. In imsRemoteBook: Strumenti > Server condiviso. Indirizzo del server, `admin` e la password provvisoria.
2. Confronta l'impronta con quella mostrata dal server e scegli una password tua.
3. Compare il ramo "Connessioni condivise". Tasto destro sul ramo > "Copia qui tutte le connessioni del mio file",
   oppure trascinaci le singole voci. Il tuo file non cambia.
4. Tasto destro sul ramo > "Gestione utenti e permessi": si apre nel browser, all'indirizzo `https://SERVER:8443`.

## Permessi

Si danno a un gruppo o a un utente, cartella per cartella: vedere, connettersi, leggere la password, creare e
modificare, eliminare e spostare. Una cartella segue quella che la contiene finché non cambi qualcosa. I gruppi si
sommano; i permessi dati a un utente valgono al posto di quelli dei suoi gruppi. Una cartella vietata non compare;
se ne contiene una permessa, se ne vedono il nome e i valori che servono là sotto.

- Per RDP e SSH la password arriva comunque sul PC di chi si collega. Togliere "Leggere la password" la nasconde nel
  programma, ma un esperto potrebbe recuperarla: quando un collega se ne va, cambia quelle che poteva usare. Il
  registro dice quali ha usato.
- Chi può modificare una connessione può cambiarne l'indirizzo, e quindi dove finisce la password: dai quel
  permesso solo a chi ti fidi.

## Plugin

I programmi nella cartella `plugin-server`, accanto al server, aggiungono un ramo all'albero di chi ne ha il permesso:
sul PC non serve installare nulla. Riavvia il server dopo averne messo uno (su Linux rendilo eseguibile con `chmod +x`).
All'inizio lo vedono solo gli amministratori: in "Permessi" compare una seconda scelta, con i permessi e le cartelle
del plugin. Ciò che conserva sta nell'archivio cifrato. Mettici solo programmi di cui ti fidi: funzionano con gli
stessi diritti del server.

## Dati, chiavi e copie

| | Linux | Windows |
|---|---|---|
| Archivio cifrato, ultime 20 versioni e registro | `~/.local/share/imsRemoteBook-server` | `%LOCALAPPDATA%\imsRemoteBook-server\dati` |
| Chiavi e certificato | `~/.config/imsRemoteBook-server` | `%APPDATA%\imsRemoteBook-server\chiavi` |

Copia tutte e due le cartelle, in posti diversi: una sola non basta a leggere le password, ma senza chiavi l'archivio
è perso. Chi amministra la macchina del server può arrivare a tutto. Il registro non è cifrato: contiene nomi di
utenti e connessioni, mai password.

Password di amministratore persa: ferma il server ed esegui `imsRemoteBook-server password admin`.

Usalo in rete locale o in VPN, non esporlo su Internet.
