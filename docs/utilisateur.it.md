# Guida all'uso

AlbertOS è uno schermo tattile a cui si parla. Risponde con il modello linguistico che scegli e comanda la casa tramite moduli.

- [Applicazione o sistema completo](#applicazione-o-sistema-completo)
- [Che cosa serve](#che-cosa-serve)
- [Installare](#installare)
- [Primo avvio](#primo-avvio)
- [Configurare l'assistente, la voce e i moduli](#configurare-lassistente-la-voce-e-i-moduli)
- [Ogni giorno](#ogni-giorno)
- [Aggiornare](#aggiornare)
- [I tuoi dati](#i-tuoi-dati)
- [Risoluzione dei problemi](#risoluzione-dei-problemi)

## Applicazione o sistema completo

AlbertOS si usa in due modi e riconosce da solo quale:

| | Applicazione | Sistema completo |
| --- | --- | --- |
| Per | Il tuo computer, in una finestra | Un dispositivo a parete, che fa solo questo |
| Installazione | Avviare il programma | Scrivere l'immagine sul disco, che viene cancellato |
| Assistente, voce, moduli, widget, cronologia | Sì | Sì |
| Wi-Fi, ora, SSH, ripristino di fabbrica | Nel sistema del computer | Sullo schermo o nell'amministrazione |
| Aggiornamenti | Sostituendo il programma | Firmati, tramite la rete o una chiavetta USB |
| Tastiera sullo schermo | No, il computer ha la sua | Sì |
| Dati cifrati | Dipende dal computer | Sì, con un chip TPM 2 |

**Impostazioni > Informazioni** dice in quale modalità sei. Quanto segue descrive il sistema completo; nell'applicazione, le impostazioni assenti sono quelle già gestite dal computer.

## Che cosa serve

| Elemento | Dettagli |
| --- | --- |
| Mini PC | x86\_64 di una decina d'anni al massimo, avvio UEFI, Secure Boot disattivato, 2 GB di memoria, disco da 4 GB o più |
| Schermo | Tattile, almeno 800 × 480, orizzontale. L'immagine cresce con lo schermo, e le schede passano da una colonna a quattro in 4K |
| Rete | Cavo Ethernet, o Wi-Fi con un chip Intel recente |
| Audio | Microfono e altoparlante USB o integrati, per parlare. Senza, si scrive |
| Chip TPM 2 | Facoltativo. Se presente, cifra i dati del dispositivo |
| Un modello linguistico | [Ollama](https://ollama.com) su un computer di casa, o un servizio online |
| Servizi vocali | Facoltativi: trascrizione, sintesi, parola di attivazione |

Il dispositivo non calcola né il modello né la voce: se ne occupa un altro computer della rete o un servizio online.

### Preparare i servizi di casa

Sul computer che farà i calcoli, con Docker. Questi servizi non hanno né password né cifratura: tienili sulla tua rete.

```sh
# Trascrizione: la tua voce in testo
docker run -d --restart unless-stopped -p 10300:10300 -v whisper:/data rhasspy/wyoming-whisper --model small-int8 --language it
```

```sh
# Sintesi: la voce di Albert
docker run -d --restart unless-stopped -p 10200:10200 -v piper:/data rhasspy/wyoming-piper --voice it_IT-paola-medium
```

```sh
# Parola di attivazione, facoltativa: aprire il microfono senza toccare lo schermo
docker run -d --restart unless-stopped -p 10400:10400 rhasspy/wyoming-openwakeword
```

Per Ollama, scarica un modello che sappia chiamare strumenti (`ollama pull qwen3:8b`) e fallo ascoltare sulla rete con la variabile `OLLAMA_HOST=0.0.0.0`.

## Installare

Scarica l'[immagine di installazione](./#version) e decomprimila: ottieni `albertos-x86_64.img`.

> **Questa operazione cancella tutto il disco del mini PC.** Controlla due volte il nome del disco.

1. Copia `albertos-x86_64.img` su una chiavetta USB.
2. Avvia il mini PC da un'altra chiavetta con un Linux di prova, per esempio Ubuntu, senza installarlo.
3. Nelle impostazioni del BIOS, disattiva Secure Boot.
4. Apri un terminale e individua il disco interno:

   ```sh
   lsblk -o NAME,SIZE,MODEL
   ```

5. Scrivi l'immagine, sostituendo `DISCO` con quel nome, per esempio `nvme0n1` o `sda`:

   ```sh
   sudo dd if=albertos-x86_64.img of=/dev/DISCO bs=4M status=progress conv=fsync
   ```

6. Spegni, togli le chiavette e riaccendi. Appare la schermata di benvenuto.

Al primo avvio, AlbertOS crea lo spazio dei dati sul resto del disco e lo cifra se la macchina ha un chip TPM 2.

### Come applicazione, senza cancellare nulla

Servono Rust ([rustup.rs](https://rustup.rs)) e il codice sorgente.

```sh
rustup target add wasm32-wasip2
```

```sh
scripts/demo.sh
```

È una casa immaginaria, con un modello e una voce finti. Per usarla con i tuoi servizi reali:

```sh
scripts/build-modules.sh ~/.local/share/albertos/modules
```

```sh
cargo run --release -p albertos
```

## Primo avvio

1. **Lingua.** Scegli la tua nell'elenco: il seguito appare subito in quella lingua.
2. **Codice di amministrazione.** Scegline uno di almeno 6 lettere o cifre. Protegge la pagina in cui si configura tutto.
3. **Rete.** Con un cavo già collegato, questo passaggio viene saltato. Altrimenti, scegli il tuo Wi-Fi. Se non ci sono né Wi-Fi né cavo, lo schermo lo dice e prosegue da solo appena un cavo risponde.
4. **Audio.** Scegli l'altoparlante e il microfono nei rispettivi elenchi, poi provali: viene riprodotto un suono, e ciò che dici al microfono viene riascoltato. Regola il volume e la sensibilità del microfono con i cursori. Tutto si cambia poi in **Impostazioni > Audio**.
5. **Codice QR.** Scansionalo con un telefono della stessa rete: apre la pagina di amministrazione.

Il browser avverte che la connessione non è sicura: il dispositivo ha creato da sé il proprio certificato. Scegli «Avanzate», poi «Continua». Per verificare che stai davvero parlando con il tuo dispositivo, confronta l'impronta del certificato con quella di **Impostazioni > Informazioni**.

## Configurare l'assistente, la voce e i moduli

Apri l'indirizzo mostrato in **Impostazioni > Informazioni**, o `https://albertos.local:8080` se la tua rete conosce questo nome. Nulla viene applicato prima di **Salva**.

### Assistente

| Fornitore | Da compilare |
| --- | --- |
| Ollama | Indirizzo `http://computer:11434/v1` e nome del modello |
| Claude, OpenAI, OpenRouter, Gemini | Chiave API e modello. Le tue richieste vanno allora a quel servizio, e lo schermo lo indica |
| Altro servizio compatibile con OpenAI | Indirizzo, modello e chiave |

Un **modello di riserva** subentra se il primo è guasto. Le **istruzioni aggiuntive** descrivono la tua casa o il tono desiderato.

### Voce

Indica l'indirizzo di ogni servizio: `computer:10300` per la trascrizione, `:10200` per la sintesi, `:10400` per la parola di attivazione. Senza trascrizione, si scrive; senza sintesi, le risposte restano sullo schermo.

### Moduli

Un modulo aggiunge capacità. Un dispositivo nuovo non ne ha nessuno: **Installa un modulo** aggiunge un file `.wasm`.

1. Leggi che cosa chiede il modulo: gli indirizzi che vuole raggiungere e i suoi strumenti.
2. **Autorizza questo modulo.** Può raggiungere solo gli indirizzi che permetti.
3. Compila le sue impostazioni, poi scegli per ogni strumento: **Libero**, **Chiedi sullo schermo** o **Disattivato**.

Se il file di un modulo cambia, il modulo si ferma e chiede di nuovo la tua autorizzazione.

**Home Assistant:** nel tuo profilo Home Assistant, pagina Sicurezza, crea un token di accesso di lunga durata. Incollalo nel modulo insieme all'indirizzo, poi scegli le entità visibili e comandabili, per esempio `light.*, climate.salotto`. **Entità sempre mostrate** sceglie quelle della pagina di riposo; se vuoto, mostra le prime 40, una scheda per ogni area di Home Assistant. Un'entità nascosta in Home Assistant non viene mostrata né trovata dall'assistente, e ogni sensore mantiene la precisione di visualizzazione scelta lì. Serrature, allarmi, garage e scene richiedono sempre un tocco sullo schermo: l'assistente da solo non può azionarli. Le scene possono essere liberate nelle impostazioni.

Per regolare un apparecchio dalla sua scheda, aggiungilo alle **entità comandabili**, sotto lo strumento **Comanda un dispositivo**: `light.*, fan.*, climate.*, media_player.*, cover.*`. Una luce regolabile, un ventilatore a più velocità, un termostato o un lettore avranno allora il loro cursore e i loro pulsanti. Accesa, una luce colorata ha anche dei pulsanti sotto il cursore, per passare dall'intensità al colore o al bianco, caldo o freddo. Anche l'assistente sa farlo: «Metti il salotto in blu.» Anche altri apparecchi hanno i loro comandi: posizione e inclinazione di una tapparella, umidità, numero o elenco (`humidifier.*, number.*, select.*, input_number.*, input_select.*`), aspirapolvere (`vacuum.*`), aggiornamento (`update.*`) e allarme (`alarm_control_panel.*`). Aggiornamenti e allarmi chiedono sempre conferma. Un allarme che richiede un codice si comanda in Home Assistant.

Installa solo moduli di cui conosci l'autore: un modulo autorizzato legge le sue impostazioni e può inviarle agli indirizzi che gli hai permesso.

## Ogni giorno

- **Parlare:** tocca **Parla** o di' la parola di attivazione. Riprendi a parlare per interrompere una risposta.
- **Scrivere:** il tasto della tastiera apre una tastiera sullo schermo. Il testo appare sopra i tasti e viene inviato solo con ✓.
- **Seguito della conversazione:** se Albert fa una domanda, si rimette in ascolto da solo. Cambialo in **Impostazioni > Conversazione**: sempre, o mai.
- **Ritorno al riposo:** dopo un minuto di inattività la conversazione si chiude.
- **Suoni:** due note che salgono dicono che tocca a te parlare, un battito discreto che Albert sta pensando, tre note vivaci che un'azione è fatta, due note che scendono che hai annullato. **Impostazioni > Notifiche > Suoni** li disattiva tutti.
- **Cronologia:** rileggi una conversazione, cerca una parola o una data («23 dicembre»), eliminane una o tutte. Spariscono anche dall'amministrazione, e Albert le dimentica.
- **Pulsanti di conferma:** un'azione delicata attende al massimo due minuti, poi si annulla.

### Timer, promemoria e controlli

Chiedili parlando o scrivendo:

| Tu dici | Albert |
| --- | --- |
| «Metti dieci minuti per la pasta» | Mostra un conto alla rovescia sotto l'ora, poi suona, con due secondi di pausa tra uno squillo e l'altro, finché non lo fermi, un minuto al massimo |
| «Ricordami di portare fuori la spazzatura ogni martedì alle 20» | Mostra e legge il promemoria all'ora stabilita. **Tra 10 min** lo rimanda |
| «Controlla la casa ogni ora e dimmi se c'è qualcosa da fare» | Lavora in silenzio. Una notifica arriva solo se c'è qualcosa da segnalare, e sparisce quando il problema è risolto |
| «Aggiungi cinque minuti», «annulla il promemoria del dentista», «che cosa è previsto?» | Modifica o elenca |

Le notifiche si aprono toccando l'indicatore sotto l'ora, scorrendo il dito dall'alto dello schermo o facendo clic sulla barretta bianca in alto. Vi trovi anche ciò che è in arrivo. **Parlarne** apre una conversazione su ciò che un controllo ha trovato.

- **Dopo uno spegnimento o un'interruzione di corrente**, timer e promemoria riprendono. Ciò che è scaduto nel frattempo viene annunciato come perso.
- **Un controllo usa il tuo modello ogni volta.** Con un servizio online, viene fatturato: scegli l'intervallo di conseguenza, almeno 5 minuti.
- **Un controllo può agire** con gli strumenti lasciati liberi, come spegnere una luce. Una serratura attenderà sempre il tuo tocco: la notifica lo dice.
- **Per non essere disturbato**, scegli i tuoi orari: vedi [Non disturbare](#non-disturbare).

### Non disturbare

In questo periodo, le notifiche attendono nel pannello: nessun avviso, nessun suono, nessuna lettura ad alta voce. Una luna appare vicino all'ora. Puoi sempre parlare con Albert. In **Impostazioni > Notifiche**, o nell'amministrazione:

- **Quando:** mai, ogni giorno tra due orari (dalle 22 alle 7 all'inizio), o da adesso finché non lo fermi.
- **Lascia suonare timer e promemoria:** attivo all'inizio, dato che ne hai scelto l'ora.
- **Spegni lo schermo:** diventa nero dopo 5 minuti senza tocchi. Un tocco lo risveglia senza azionare ciò che c'è sotto; anche la tua voce o un timer. Si riaddormenta 5 minuti dopo.

Con il sistema completo, si spegne anche la retroilluminazione di uno schermo integrato. Un monitor HDMI resta acceso e mostra solo nero.

### Notifiche dei moduli

Un modulo può avvisarti da solo, per esempio di un appuntamento o di un'e-mail. Per ogni tipo di notifica, scegli in **Impostazioni > Notifiche** o sulla scheda del modulo nell'amministrazione:

- **Mostra e suona.**
- **Conserva in silenzio:** ti aspetta nel pannello.
- **Analizza con l'assistente:** la legge secondo la tua istruzione, come «Dimmi se devo rispondere, ignora la pubblicità», e mostra solo ciò che conta. Usa il tuo modello, al massimo 12 volte all'ora.
- **Non mostrare nulla.**

Un'e-mail può contenere una trappola destinata all'assistente. L'analisi la tratta come semplice testo e non ha accesso agli strumenti. Permettiglieli, nell'amministrazione, solo per una fonte che alimenti soltanto tu.

### Disporre la pagina di riposo

**Impostazioni > Widget > Sposta i widget**, poi trascina ogni widget. L'occhio barrato lo nasconde. **Fine** conserva la disposizione.

In **Impostazioni > Widget**, l'interruttore di un modulo segue i suoi widget: si spegne con l'ultimo e si riaccende con il primo.

### Impostazioni dello schermo

| Pagina | Per |
| --- | --- |
| Widget | Mostrare, nascondere, spostare |
| Conversazione | Nuovo ascolto e cronologia |
| Notifiche | Suoni, lettura ad alta voce, non disturbare e schermo spento, scelta per ogni tipo di notifica |
| Audio | Microfono e altoparlante, volume e sensibilità, con prova |
| Temi | Dieci temi, cinque scuri e cinque chiari; animazioni ridotte |
| Lingua | Francese, inglese, spagnolo, italiano o portoghese, per lo schermo, la voce, le risposte e il registro. Anche nella schermata di benvenuto, e nella pagina di amministrazione, sotto Schermo |
| Rete (sistema completo) | Indirizzi e Wi-Fi |
| Data e ora | Fuso orario; nel sistema completo, ora automatica o manuale |
| Aggiornamento (sistema completo) | Cercare, installare, installare di notte |
| Informazioni | Indirizzo e codice di amministrazione, versione, ripristino di fabbrica |

## Aggiornare

Nell'applicazione, ricompila o sostituisci il programma. Per il sistema completo:

- **Tramite la rete:** un pulsante in **Impostazioni > Aggiornamento**. **Installa di notte** lo fa da solo verso le 3:30.
- **Indirizzo delle versioni:** di solito l'immagine lo ha già. Cambialo nell'amministrazione, pagina **Dispositivo**; se vuoto, il dispositivo non cerca più.
- **Con una chiavetta USB, senza Internet:** scarica l'[aggiornamento](./#version) e copia `albertos-x86_64-VERSION.raucb` nella cartella principale di una chiavetta FAT32, exFAT o ext4, senza rinominarlo. Collegala: l'aggiornamento viene proposto in **Impostazioni > Aggiornamento**.

Il dispositivo rifiuta una versione non firmata dal produttore della tua immagine e qualsiasi versione più vecchia. Se la nuova non si avvia bene, torna da solo alla precedente. Le tue impostazioni sono conservate.

## I tuoi dati

- Tutto resta sul dispositivo, tranne ciò che invii a un servizio online che hai scelto.
- L'audio del microfono non viene mai conservato.
- La cronologia conserva il testo e i widget, senza foto né pulsanti. Disattivare **Conserva la cronologia** elimina le conversazioni e non ne conserva più.
- Il registro conserva gli ultimi 20 000 scambi dei moduli, per risolvere i problemi. Può comparirvi lo stato della tua casa. **Elimina conversazioni e registro**, nell'amministrazione, svuota entrambi dopo conferma. Un'eliminazione fatta sullo schermo non lo tocca.
- Con un chip TPM, il disco rimosso o copiato è illeggibile. Il dispositivo intero, invece, si avvia senza chiedere nulla: chi lo porta via mantiene l'accesso a ciò che mostra.

**Regalare o vendere il dispositivo:** **Impostazioni > Informazioni > Ripristina il dispositivo** cancella impostazioni, conversazioni, token, moduli aggiunti, Wi-Fi e chiavi SSH. La versione del sistema resta la stessa.

## Risoluzione dei problemi

| Problema | Che cosa fare |
| --- | --- |
| Codice di amministrazione dimenticato | È mostrato in **Impostazioni > Informazioni** |
| «Troppi tentativi» all'accesso | Attendi il tempo indicato, da 30 secondi a 15 minuti |
| La pagina di amministrazione non si apre | AlbertOS è avviato? Stessa rete? Indirizzo che inizia con `https://`? Confronta con **Informazioni** |
| Il pulsante Parla è disattivato | Nessuna trascrizione è configurata in **Voce** |
| Un microfono, uno schermo o un disco non viene riconosciuto | Nella pagina di amministrazione, apri **Hardware**, poi **Copia il rapporto** per chiedere aiuto |
| Albert non sente nulla | In **Impostazioni > Audio**, prova il microfono, aumenta la sensibilità, poi un altro dispositivo dell'elenco |
| «Il servizio ha rifiutato la richiesta» | Controlla l'indirizzo, il nome del modello e la chiave in **Assistente** |
| Una risposta è lenta o sbagliata | Amministrazione, **Conversazioni**: ogni passaggio è lì, con la sua durata |
| Un modulo è «Guasto» | Il suo messaggio è sulla sua scheda; i dettagli sono in **Registro** |
| Un controllo programmato non dice nulla | È normale se non c'è nulla da segnalare. Amministrazione, **Promemoria e attività** > **Avvia ora**, poi leggi il risultato in **Conversazioni** |
| Un aggiornamento viene rifiutato | File di un'altra fonte, più vecchio o rinominato |

Per andare oltre, apri SSH in **Dispositivo** con la tua chiave pubblica, poi `ssh root@indirizzo`. SSH dà tutti i permessi: richiudilo dopo.
