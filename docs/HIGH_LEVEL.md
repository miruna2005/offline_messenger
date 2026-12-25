# Viziune de ansamblu

Acest document definește scopul, utilizatorii, fluxurile principale, limitele și criteriile generale de reușită pentru versiunea inițială a Offline Messenger. El descrie *ce* construim și *ce* lăsăm în afara primei versiuni. Deciziile de arhitectură sunt în `DECISIONS.md`; comportamentul observabil este în `CONTRACTS.md`. Existența unei cerințe aici nu dovedește că funcționalitatea este implementată.

## 1. Scop

Offline Messenger este o aplicație client–server de mesagerie text 1-la-1 între conturi. Serverul este punctul central care autentifică utilizatorii, rutează mesajele între cei conectați, păstrează mesajele destinate utilizatorilor offline și le livrează la următoarea conectare, păstrează istoricul fiecărei conversații și rutează reply-urile. Comunicația client–server este criptată în tranzit, cu chei distincte pentru fiecare conexiune.

Obiectivul versiunii inițiale este o implementare corectă și verificabilă a acestor funcții de bază, nu un produs complet de chat.

## 2. Utilizatori și roluri

- **Utilizator** — persoană cu un cont (nume de utilizator unic și parolă). Se autentifică, trimite și primește mesaje, răspunde la mesaje și își consultă istoricul propriilor conversații.
- **Server** — proces unic care deține sursa de adevăr pentru conturi, mesaje și stare de livrare. Nu există rol de administrator, moderator sau utilizator privilegiat în versiunea inițială.

Nu există utilizatori anonimi: orice operație de mesagerie necesită o sesiune autentificată. Identitatea este stabilită de sesiune, nu de un câmp trimis de client.

## 3. Cerințe funcționale

1. **Cont și autentificare** — un utilizator își creează un cont cu nume și parolă și se autentifică pe o conexiune criptată. Parolele sunt stocate doar ca hash.
2. **Mesaje între utilizatori conectați** — un mesaj către un destinatar conectat îi este livrat ca eveniment în timpul sesiunii lui.
3. **Livrare offline** — un mesaj către un destinatar deconectat este persistat și livrat la următoarea autentificare a destinatarului. Mesajul rămâne în așteptare până la confirmarea clientului.
4. **Reply la un mesaj** — un utilizator poate răspunde la un mesaj dintr-o conversație la care participă; reply-ul referă explicit mesajul-țintă prin ID.
5. **Istoric individual** — un utilizator își poate consulta istoricul conversațiilor la care are acces, paginat și izolat de conturile altora.
6. **Comunicație criptată** — tot traficul client–server circulă criptat, cu chei de sesiune distincte pe fiecare conexiune.

## 4. Fluxuri principale

### 4.1 Înregistrare și autentificare
Clientul deschide o conexiune criptată, creează un cont sau se autentifică. După succes, sesiunea este legată de un singur utilizator și serverul începe livrarea mesajelor în așteptare.

### 4.2 Trimitere mesaj (destinatar online)
Utilizatorul autentificat trimite un mesaj către un destinatar. Serverul validează, persistă mesajul, confirmă acceptarea expeditorului și trimite mesajul destinatarului conectat ca eveniment. Destinatarul confirmă recepția.

### 4.3 Trimitere mesaj (destinatar offline)
Dacă destinatarul nu este conectat, serverul păstrează mesajul în stare de așteptare. La următoarea autentificare a destinatarului, serverul retrimite mesajele neconfirmate, care sunt deduplicate de client după ID și confirmate.

### 4.4 Reply
Utilizatorul răspunde la un mesaj accesibil, trimițând un mesaj nou care referă ID-ul mesajului-țintă. Reply-ul urmează același ciclu de persistare, livrare și confirmare ca orice mesaj.

### 4.5 Istoric
Utilizatorul cere istoricul unei conversații sau al tuturor conversațiilor sale. Serverul returnează numai mesajele la care utilizatorul are acces, paginate stabil.

## 5. Limite ale versiunii inițiale (out of scope)

- Fără criptare end-to-end: mesajele sunt criptate în tranzit, dar serverul le poate citi (vezi `DECISIONS.md` D03).
- Fără grupuri, canale, atașamente, media, editare sau ștergere de mesaje.
- Fără confirmare de citire („read receipts”); confirmarea înseamnă recepție de către client, nu citire de către utilizator.
- Fără prezență/typing indicators, fără listă de contacte sau căutare de utilizatori.
- Fără federare între servere, fără sincronizare multi-server, fără cont de administrator.
- Fără backup, export sau ștergere de cont; fără expirarea automată a mesajelor.
- Fără furnizor extern de identitate (OAuth, SSO).

Aceste limite pot fi extinse ulterior numai printr-o decizie documentată în `DECISIONS.md`.

## 6. Garanții de nivel înalt

- **Confidențialitate în tranzit** — traficul este criptat; o conexiune nouă folosește chei de sesiune noi, distincte.
- **Livrare cel puțin o dată, până la confirmare** — un mesaj persistă și se poate retransmite până la confirmarea clientului; clientul deduplică după ID. Nu se garantează „exactly once” la nivel de rețea și nici citirea de către utilizator.
- **Izolarea datelor** — un utilizator accesează numai propriul istoric și mesajele la care are drept. Autorizarea este aplicată server-side la fiecare operație.
- **Durabilitate** — conturile, mesajele și starea de livrare supraviețuiesc unui restart al serverului; sesiunile și cheile de sesiune nu se restaurează.

## 7. Atribute de calitate și constrângeri

- **Fără erori sau avertismente** — proiectul trebuie să compileze și să treacă verificările fără erori și fără avertismente. Avertismentele nu se ascund și nu se suprimă; cauza se corectează la sursă.
- **Fără criptografie proprie** — se folosesc biblioteci consacrate pentru TLS, hashing de parole și UUID.
- **Determinism în teste** — testele automate nu depind de servicii externe, conturi reale sau chei private.
- **Fără secrete în repository sau loguri** — parole, hash-uri, chei, token-uri și baze de date locale nu se versionează și nu se loghează.

## 8. Criterii generale de reușită

Versiunea inițială este considerată reușită când, prin cod și teste automate:

1. Un utilizator se poate înregistra, autentifica și trimite un mesaj unui alt utilizator conectat, care îl primește.
2. Un mesaj către un utilizator offline este livrat corect la reconectarea lui și rămâne în așteptare până la confirmare.
3. Un reply referă corect mesajul-țintă și nu poate fi direcționat către un terț.
4. Istoricul este individual, paginat stabil și izolat între conturi.
5. Comunicația este criptată, iar două conexiuni succesive folosesc chei distincte.
6. Proiectul trece verificările de formatare, compilare, lint și teste fără erori sau avertismente.

Statusul fiecărui criteriu se urmărește în `TASKS.md` și în fișierele din `tasks/`; prezența criteriului aici nu înseamnă că este deja îndeplinit.
