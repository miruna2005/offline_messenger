# Contracte client–server

Acest document definește comportamentul observabil al versiunii inițiale. Exemplele sunt JSON schematic; câmpurile obligatorii sunt marcate prin descriere, iar formatele exacte din exemple sunt normative unde sunt precizate. Contractele se aplică după stabilirea TLS 1.3. Identitatea utilizatorului este stabilită de sesiunea autentificată, nu de un câmp `user_id` trimis de client.

## 1. Transport și încadrare

- Clientul deschide o conexiune TCP și negociază TLS 1.3 cu verificarea certificatului serverului.
- După TLS, fiecare cadru al protocolului începe cu lungimea payload-ului JSON ca întreg unsigned pe 32 de biți, big-endian, urmat de exact acel număr de octeți UTF-8.
- Dimensiunea maximă a payload-ului JSON este **65.536 octeți**. Un cadru mai mare este respins și conexiunea este închisă.
- Un cadru trebuie să conțină exact un obiect JSON valid. Tipul rădăcină diferit de obiect, UTF-8 invalid, JSON invalid sau câmpuri obligatorii lipsă produc eroare de protocol; pentru un cadru imposibil de decodat, serverul închide conexiunea.
- TCP poate fragmenta sau combina cadre. Implementările trebuie să citească și să scrie cadre complete, fără să asocieze un apel de I/O cu o limită de mesaj.
- Fiecare mesaj aplicație include `type` și `request_id`. `request_id` este un UUID v4 generat de client pentru cereri și este copiat în răspunsul corespunzător. Evenimentele serverului au un `event_id` UUID v4.

Forma răspunsurilor:

```json
{"type":"response","request_id":"<uuid>","ok":true,"result":{}}
{"type":"response","request_id":"<uuid>","ok":false,"error":{"code":"<ERROR_CODE>","message":"<text>"}}
```

Mesajele serverului care nu sunt răspuns la o cerere sunt evenimente:

```json
{"type":"event","event_id":"<uuid>","event":"message_delivery","message":{}}
```

## 2. Identitate și autentificare

- Numele de utilizator are 3–32 de caractere ASCII, începe cu o literă și conține numai litere ASCII, cifre și `_`. Compararea și unicitatea sunt case-insensitive; serverul păstrează o formă normalizată lowercase ca identificator public.
- Parola are 12–128 Unicode scalar values și maximum 512 octeți UTF-8. Validarea verifică întâi lungimea UTF-8 în octeți: peste 512 se respinge fără calcularea hash-ului; apoi verifică lungimea în caractere Unicode între 12 și 128 inclusiv. Serverul nu o returnează și nu o loghează; stochează numai hash-ul securizat pentru parole conform D04.
- Înregistrarea contului este permisă pe o conexiune TLS neautentificată. Serverul respinge numele deja folosit după normalizare. `register` reușit autentifică imediat conexiunea; orice cerere ulterioară `register` sau `login` pe aceeași conexiune produce `INVALID_REQUEST` și nu schimbă sesiunea.
- O conexiune neautentificată poate cere doar înregistrare sau autentificare. După autentificare reușită, sesiunea este asociată unui singur utilizator și nu poate schimba identitatea fără reconectare.
- După autentificare, serverul trimite mesajele offline în așteptare ca evenimente `message_delivery`. Clientul poate primi mesaje înainte ca răspunsul de login să fi fost procesat, deci trebuie să poată gestiona ambele tipuri de cadre.

Cereri:

```json
{"type":"register","request_id":"<uuid>","username":"ana","password":"<secret>"}
{"type":"login","request_id":"<uuid>","username":"ana","password":"<secret>"}
```

Răspuns reușit pentru înregistrare sau autentificare:

```json
{"type":"response","request_id":"<uuid>","ok":true,"result":{"user_id":"<uuid>","username":"ana"}}
```

Răspunsurile de autentificare nu disting între nume de utilizator inexistent și parolă incorectă.

## 3. Modelul mesajului

Un mesaj persistat are următoarele câmpuri:

```json
{
  "message_id":"<uuid>",
  "sender_id":"<uuid>",
  "recipient_id":"<uuid>",
  "body":"Salut!",
  "sent_at":"2026-01-02T03:04:05Z",
  "reply_to":null
}
```

- `message_id` este generat de server o singură dată și rămâne stabil la retransmitere.
- `sender_id` și `recipient_id` sunt ID-uri interne UUID. Cererile clientului nu pot impune `sender_id`; serverul îl setează din sesiunea autentificată.
- `body` este text UTF-8 de 1–8.192 octeți. Mesajele goale, numai whitespace sau mai mari decât limita sunt respinse.
- `sent_at` este timestamp UTC în format RFC 3339, atribuit de server la acceptarea mesajului.
- `reply_to` este `null` pentru mesaj normal sau ID-ul UUID al unui mesaj anterior pentru reply.
- Versiunea inițială nu definește grupuri, atașamente, editare sau ștergere de mesaje.

## 4. Trimitere și livrare

Cerere de trimitere:

```json
{"type":"send_message","request_id":"<uuid>","client_message_id":"<uuid>","recipient":"mihai","body":"Salut!","reply_to":null}
```

- `client_message_id` este UUID v4 și identifică logic cererea de trimitere. Repetarea unei cereri cu același utilizator autentificat și același `client_message_id` returnează același rezultat și nu creează al doilea mesaj.
- Serverul validează destinatarul, corpul și referința reply, apoi persistă mesajul înainte să confirme acceptarea.
- Răspuns de acceptare:

```json
{"type":"response","request_id":"<uuid>","ok":true,"result":{"message_id":"<uuid>","sent_at":"2026-01-02T03:04:05Z","delivery_state":"pending"}}
```

- Starea `pending` înseamnă că mesajul este salvat durabil și așteaptă confirmarea destinatarului. Nu înseamnă că acesta l-a citit.
- Dacă destinatarul este conectat, serverul îi trimite evenimentul `message_delivery`. Dacă nu este conectat, mesajul rămâne în așteptare și se trimite la următoarea autentificare.
- Serverul trimite din nou mesajele fără confirmare după reconectarea destinatarului. Un client trebuie să deduplice după `message_id` și să confirme fiecare mesaj primit, inclusiv duplicatele recunoscute.
- Serverul marchează mesajul livrat numai după confirmarea destinatarului și păstrează mesajul în istoric. Confirmarea nu șterge mesajul din istoric.
- Dacă procesarea este întreruptă între trimitere și confirmare, mesajul poate fi retransmis. Garanția este livrare cel puțin o dată până la confirmare, nu exact o dată la nivel de rețea și nici dovada că utilizatorul a citit mesajul.

Eveniment de livrare și confirmare:

```json
{"type":"event","event_id":"<uuid>","event":"message_delivery","message":{"message_id":"<uuid>","sender_id":"<uuid>","recipient_id":"<uuid>","body":"Salut!","sent_at":"2026-01-02T03:04:05Z","reply_to":null}}
{"type":"ack_message","request_id":"<uuid>","message_id":"<uuid>"}
```

Serverul acceptă confirmarea doar pentru un mesaj al cărui destinatar este utilizatorul autentificat. Confirmările duplicate sunt idempotente. Confirmarea unui ID necunoscut sau a unui mesaj al altui utilizator produce eroare fără să modifice date.

## 5. Reply-uri

- Reply-ul este trimis prin `send_message` cu `reply_to` setat la `message_id`-ul țintă.
- Mesajul referit trebuie să existe, iar utilizatorul autentificat trebuie să fie unul dintre cei doi participanți ai mesajului. Destinatarul reply-ului este celălalt participant; clientul nu poate folosi `reply_to` ca să trimită unui terț.
- Un utilizator poate răspunde la orice mesaj accesibil din conversația 1-la-1, inclusiv la un mesaj pe care l-a trimis el însuși. Destinatarul reply-ului este întotdeauna celălalt participant al mesajului referit. Reply la propriul mesaj este permis deoarece reply-ul indică contextul mesajului, nu afirmă că utilizatorul răspunde altui autor.
- Dacă mesajul țintă este invalid, inaccesibil sau nu există, cererea eșuează fără a crea mesajul.
- Mesajul reply este un mesaj nou, cu ID și timestamp proprii, și urmează aceleași reguli de persistență, livrare offline, confirmare și istoric ca orice mesaj.

## 6. Istoric individual

Cerere:

```json
{"type":"get_history","request_id":"<uuid>","with_user":"mihai","before":"<message-uuid-or-null>","limit":50}
```

- `with_user` este opțional; dacă lipsește, serverul returnează istoricul tuturor conversațiilor accesibile utilizatorului autentificat.
- `before` este opțional. Când este furnizat, pagina conține mesaje mai vechi decât mesajul identificat, ordonate descrescător după `(sent_at, message_id)` pentru paginare stabilă.
- `limit` este între 1 și 100; valoarea omisă folosește 50. Serverul nu returnează mai mult de 100 de mesaje într-un răspuns.
- Un utilizator vede mesajele unde este expeditor sau destinatar. Serverul nu acceptă un `user_id` de proprietar furnizat de client și nu dezvăluie existența istoricului altui cont.
- Răspunsul conține `messages` și `next_before` (UUID sau `null`). Mesajele sunt ordonate descrescător; clientul le poate inversa pentru afișare cronologică.

```json
{"type":"response","request_id":"<uuid>","ok":true,"result":{"messages":[],"next_before":null}}
```

## 7. Deconectare

- Clientul poate trimite `{"type":"logout","request_id":"<uuid>"}`. Serverul răspunde și apoi închide conexiunea.
- O închidere TCP/TLS neașteptată eliberează sesiunea online. Mesajele deja persistate rămân disponibile; mesajele neconfirmate se livrează la reconectare.
- O conexiune poate avea o singură sesiune autentificată. Comportamentul unei a doua conexiuni a aceluiași cont este permis; ambele primesc evenimente pentru cont, iar confirmarea rămâne idempotentă.

## 8. Erori

Răspunsurile de eroare folosesc forma comună din secțiunea 1. Codurile stabile sunt:

| Cod | Situație |
| --- | --- |
| `INVALID_REQUEST` | Câmp lipsă, format sau valoare invalidă |
| `AUTH_REQUIRED` | Cerere protejată înainte de autentificare |
| `AUTH_FAILED` | Nume/parolă invalide; răspuns nediferențiat |
| `USERNAME_TAKEN` | Numele normalizat există deja la înregistrare |
| `RECIPIENT_NOT_FOUND` | Destinatarul nu există |
| `MESSAGE_NOT_FOUND` | Mesajul țintă sau ID-ul de confirmare nu există |
| `NOT_ALLOWED` | Utilizatorul nu poate accesa mesajul sau conversația indicată |
| `MESSAGE_TOO_LARGE` | Corpul mesajului depășește limita |
| `REQUEST_ID_CONFLICT` | `client_message_id` reutilizat cu date diferite |
| `TOO_MANY_REQUESTS` | Conexiunea are deja 128 cereri nefinalizate |
| `RATE_LIMITED` | Cererea depășește una dintre limitele explicite din secțiunea 17 |
| `INTERNAL_ERROR` | Eroare internă fără detalii sensibile |

Erorile aplicației nu includ stack trace, parolă, hash de parolă, chei TLS, token-uri, căi locale sau SQL. Eroarea `AUTH_FAILED` nu indică dacă numele de utilizator există. Erorile de protocol pentru date imposibil de decodat pot închide conexiunea fără răspuns JSON.

## 9. Garanții și limite

- TLS protejează traficul în tranzit și negociază chei de sesiune distincte pe conexiune; mesajele nu sunt criptate end-to-end și serverul le poate citi.
- Serverul persistă mesajul înainte de răspunsul de acceptare. O eroare de persistență nu poate produce răspuns de succes.
- Mesajele confirmate și neconfirmate rămân în istoricul participanților. Confirmarea schimbă starea de livrare, nu șterge istoricul.
- Nicio cerere nu poate citi sau confirma mesaje în numele unui alt utilizator.
- Retenția, backup-ul și ștergerea sunt specificate în secțiunea 15: fără expirare sau operație client de ștergere; backup-ul rămâne în afara scope-ului.

## 10. Câmpuri și reguli comune normative

În această secțiune, „obligatoriu” înseamnă că proprietatea trebuie prezentă în JSON. `null` este permis numai unde este menționat explicit; absența și `null` nu sunt echivalente.

| Câmp | Tip | Regula |
| --- | --- | --- |
| `type` | string | Obligatoriu; una dintre operațiile definite mai jos. |
| `request_id` | string UUID v4 | Obligatoriu pentru fiecare cerere client; unic între cererile nefinalizate pe conexiune. Poate fi refolosit după răspunsul final. |
| `ok` | boolean | Obligatoriu în fiecare `response`. |
| `result` | object | Obligatoriu numai când `ok=true`. |
| `error` | object | Obligatoriu numai când `ok=false`; conține `code` și `message`. |
| `event_id` | string UUID v4 | Obligatoriu pentru fiecare eveniment server. |

Serverul respinge proprietăți necunoscute în obiectele de cerere. Comparația UUID-urilor se face după valoare, nu după litere mari/mici în șir. Timestamp-urile sunt UTC RFC 3339 cu sufix `Z`; serverul nu acceptă timestamp-uri furnizate de client pentru ordonarea mesajelor.

Pe o conexiune sunt permise cereri cu ID-uri diferite în zbor simultan, maximum **128** cereri nefinalizate. Serverul păstrează ID-urile active până când emite răspunsul final, apoi le scoate din setul activ. Dacă ajunge o cerere cu ID deja activ, serverul răspunde `INVALID_REQUEST` pentru cererea duplicată; cererea originală își păstrează rezultatul. Cererea care ar depăși limita de 128 primește `TOO_MANY_REQUESTS` și nu este procesată. ID-urile finalizate pot fi refolosite pe aceeași conexiune; operațiile cu efect rămân protejate de chei de idempotency proprii. Răspunsurile pot sosi în altă ordine decât cererile.

Un răspuns de eroare are `message` sigur pentru utilizator și nu conține `details` în versiunea inițială. Serverul nu expune SQL, căi de fișiere, stack trace, versiuni de biblioteci sau detalii de autentificare.

## 11. Contracte complete pentru operații

### 11.1 `register`

```json
{"type":"register","request_id":"<uuid-v4>","username":"ana","password":"<secret>"}
```

`username` și `password` sunt obligatorii și respectă secțiunea 2. Operația este permisă numai înainte de autentificare. Succesul este `result={"user_id":"<uuid-v4>","username":"ana"}` și autentifică imediat conexiunea pentru noul cont; după răspuns, se aplică și livrarea offline. Numele existent produce `USERNAME_TAKEN` și nu creează rânduri.

### 11.2 `login`

```json
{"type":"login","request_id":"<uuid-v4>","username":"ana","password":"<secret>"}
```

Permis numai înainte de autentificare. Succesul are același `result` ca `register`, apoi serverul începe livrarea mesajelor neconfirmate. Credentialele greșite produc `AUTH_FAILED`, fără să dezvăluie dacă utilizatorul există. Cererile de login după autentificare produc `INVALID_REQUEST`; schimbarea identității necesită închiderea conexiunii și o nouă negociere TLS.

### 11.3 `send_message`

```json
{"type":"send_message","request_id":"<uuid-v4>","client_message_id":"<uuid-v4>","recipient":"mihai","body":"Salut!","reply_to":null}
```

Toate câmpurile sunt obligatorii; `reply_to` poate fi `null`. `recipient` urmează sintaxa username și este rezolvat case-insensitive. `client_message_id` este cheie de idempotency scoped la utilizatorul expeditor. Refolosirea aceleiași chei cu același destinatar, corp și `reply_to` returnează exact același `message_id`, `sent_at` și stare inițială; reutilizarea cu orice diferență produce `REQUEST_ID_CONFLICT`.

La succes `result` conține exact `message_id`, `sent_at` și `delivery_state`. Inițial, `delivery_state` este `pending` (nu `queued`); folosește un singur nume în cod și stocare. După persistare atomică a mesajului și a cheii idempotency, serverul răspunde succes. Dacă persistarea eșuează, răspunsul este `INTERNAL_ERROR` și mesajul nu poate apărea ulterior ca livrat.

`RECIPIENT_NOT_FOUND` apare dacă numele nu există. `MESSAGE_TOO_LARGE` apare dacă `body` depășește 8.192 octeți. Reply invalid/inaccesibil produce `MESSAGE_NOT_FOUND` sau `NOT_ALLOWED`, conform existenței și autorizării; serverul nu dezvăluie existența unui mesaj la care expeditorul nu are acces.

### 11.4 Eveniment `message_delivery`

Serverul trimite evenimentul numai către o conexiune autentificată a destinatarului. `message` are schema exactă din secțiunea 3. Un mesaj poate fi trimis de mai multe ori cu același `message_id`, inclusiv pe conexiuni diferite, până la confirmare. Evenimentele nu sunt confirmări de citire și nu schimbă starea înainte de ACK.

### 11.5 `ack_message`

```json
{"type":"ack_message","request_id":"<uuid-v4>","message_id":"<uuid-v4>"}
```

Ambele câmpuri sunt obligatorii. ACK-ul reușit răspunde cu `result={"message_id":"<uuid-v4>","delivery_state":"delivered"}`. Tranziția `pending → delivered` este atomică și monotonică; repetarea ACK-ului întoarce succes și `delivered`. Un mesaj inexistent produce `MESSAGE_NOT_FOUND`; un mesaj al altui destinatar produce `NOT_ALLOWED`. ACK-ul nu șterge corpul și nu modifică istoricul.

### 11.6 `get_history`

```json
{"type":"get_history","request_id":"<uuid-v4>","with_user":"mihai","before":null,"limit":50}
```

`with_user` este obligatoriu ca proprietate și poate fi username valid sau `null`; `before` este obligatoriu și poate fi UUID v4 sau `null`; `limit` este obligatoriu, integer între 1 și 100. Pentru toate conversațiile `with_user=null`. `before=null` începe de la mesajul cel mai nou; altfel returnează numai mesaje strict mai vechi decât mesajul-cursor în ordinea `(sent_at, message_id)`.

Răspunsul este `result={"messages":[...],"next_before":"<uuid-or-null>"}`. `messages` sunt descrescătoare după `(sent_at,message_id)`, conțin maximum `limit` elemente și folosesc schema completă din secțiunea 3. `next_before` este ID-ul ultimului mesaj returnat dacă există posibilitatea unei pagini mai vechi; altfel este `null`. Cursorul necunoscut sau care nu aparține conversației solicitate produce `INVALID_REQUEST`. Numele de utilizator necunoscut produce `RECIPIENT_NOT_FOUND` doar pentru un utilizator autentificat care cere un interlocutor; nu se returnează date despre conversații terțe.

### 11.7 `logout`

```json
{"type":"logout","request_id":"<uuid-v4>"}
```

`request_id` este singurul câmp suplimentar permis. Serverul răspunde cu `result={}` și închide conexiunea TLS după trimiterea răspunsului. Logout pe conexiune neautentificată produce `AUTH_REQUIRED`.

## 12. Stările persistente și tranzițiile mesajelor

Starea minimă persistentă a unui mesaj este:

| Stare | Sens | Tranziție permisă |
| --- | --- | --- |
| `pending` | Mesaj acceptat durabil; nu există ACK valid al destinatarului. | `pending → delivered` la primul ACK valid. |
| `delivered` | Serverul a persistat ACK-ul de la destinatar. | Nicio tranziție ulterioară în versiunea inițială. |

Trimiterea evenimentului nu schimbă starea. Deconectarea expeditorului nu schimbă starea. Deconectarea destinatarului nu șterge mesajul. ACK-ul este singura operație care marchează `delivered`. Nu există stare `read`, iar produsul nu trebuie să afișeze „citit”. Mesajele din ambele stări rămân interogabile în istoricul participanților.

Pentru două conexiuni simultane ale aceluiași destinatar, serverul poate trimite același mesaj ambelor. Primul ACK valid schimbă starea; ACK-urile următoare sunt idempotente. Pentru o reconectare după căderea serverului, toate mesajele încă `pending` rămân eligibile la retransmitere.

Evenimentele deja trimise nu pot fi retrase dintr-o conexiune când altă conexiune confirmă mesajul. Prin urmare, un eveniment primit pe conexiunea a doua rămâne valid chiar dacă starea serverului a devenit `delivered` între timp. Clientul verifică `message_id` în istoricul local partajat de conexiunile aceleiași instalări: dacă ID-ul există deja, nu adaugă al doilea rând și nu repetă notificarea, dar trimite ACK idempotent; dacă ID-ul este nou pe acea instalare (de exemplu, alt dispozitiv), îl salvează și îl afișează o dată, apoi trimite ACK. `delivered` înseamnă confirmat de cel puțin o conexiune a contului, nu confirmat de fiecare dispozitiv și nici citit de utilizator.

## 13. Identificatori, ordine și concurrență

- ID-urile conturilor, mesajelor, cererilor idempotente și evenimentelor sunt UUID v4 generate cu sursă criptografică a bibliotecii standardizate folosite de proiect.
- `sent_at` este atribuit o singură dată de server și nu se schimbă la retry/retransmitere.
- Ordinea stabilă a istoricului folosește `(sent_at, message_id)`; ceasul nu este folosit ca unic identificator sau ca dovadă de ordine globală între servere.
- Cereri concurente de trimitere sunt serializate prin tranzacțiile bazei de date suficient pentru a păstra unicitatea `client_message_id` și consistența ACK-ului. Nu se returnează succes înainte de commit.
- Retry-ul unei operații `send_message` după timeout este sigur numai dacă se refolosește același `client_message_id` și același conținut. Un client nu generează o cheie nouă pentru retry-ul aceleiași acțiuni.

## 14. Limite de resurse și tratarea intrărilor

| Element | Limită normativă | Comportament la depășire |
| --- | --- | --- |
| Cadru JSON | 65.536 octeți payload | Închide conexiunea; nu alocă buffer de dimensiunea declarată înainte de validarea limitei. |
| Corp mesaj | 8.192 octeți UTF-8 | `MESSAGE_TOO_LARGE`; fără persistare. |
| Username | 3–32 caractere ASCII conform secțiunii 2 | `INVALID_REQUEST`, cu mesaj generic de validare. |
| Parolă | maximum 512 octeți UTF-8 verificați primii, apoi 12–128 caractere Unicode | `INVALID_REQUEST`; nicio parte din parolă nu se loghează. |
| Pagină istoric | maximum 100 mesaje | `INVALID_REQUEST` pentru limită în afara 1–100. |
| JSON nesting | maximum 16 niveluri | `INVALID_REQUEST` sau închidere pentru cadru imposibil de decodat. |
| Cereri în zbor per conexiune | maximum 128 | `TOO_MANY_REQUESTS`; cererea nouă nu se procesează. |

Serverul validează dimensiunile și forma înainte de procesarea de domeniu. Nu trunchiază username, corp, ID sau cursor. Textul este păstrat ca UTF-8 valid și nu este interpretat ca HTML/markup de protocol. Pentru afișare, clientul tratează corpul ca text simplu.

## 15. Comportament după restart și retenție

Conturile, mesajele și starea `pending/delivered` sunt persistente în SQLite. După restart, sesiunile de autentificare și conexiunile TLS nu se restaurează; clienții se reconectează și se autentifică din nou. Serverul reia livrarea mesajelor `pending` după login. Cheile TLS de sesiune nu se persistă și nu se restaurează.

Mesajele nu au expirare automată în versiunea inițială. Nicio comandă client nu șterge conturi sau mesaje. Backup-ul, exportul și ștergerea contului sunt în afara contractului inițial și nu se simulează prin ștergere parțială.

## 16. Criterii contractuale de acceptare

Implementarea nu satisface contractul până când verificările automatizate demonstrează cel puțin următoarele:

1. Clientul refuză certificatul serverului invalid și niciun fallback TCP în clar nu este disponibil.
2. Două conexiuni TLS succesive negociază sesiuni/chei distincte; traficul aplicației nu circulă în clar pe socketul TCP.
3. Înregistrarea numelui normalizat duplicat eșuează; o parolă greșită nu dezvăluie existența contului.
4. Mesajele online și offline persistă; offline-ul se livrează la autentificarea destinatarului și rămâne pending până la ACK.
5. Deconectarea după transmiterea evenimentului, dar înainte de ACK, duce la retransmitere cu același `message_id`; ACK duplicat nu produce efect secundar.
6. Retry-ul `send_message` cu același `client_message_id` nu dublează mesajul; reuse cu payload diferit e respins.
7. Reply-ul valid referă mesajul corect; ID invalid/inaccesibil nu creează mesaj nou; destinatarul reply-ului nu poate fi un terț.
8. Istoricul este izolat per cont, paginat stabil și include ambele direcții ale conversației.
9. Cadre, corpuri, UUID-uri, cursori și limite invalide sunt respinse fără panică, overflow sau trunchiere silențioasă.
10. Erorile și logurile nu conțin parole, chei, stack trace expuse sau corpuri de mesaje complete.

Aceste criterii descriu ținta și nu afirmă că testele sau implementarea există deja. Statusul fiecărui criteriu se urmărește în task-urile SSD și se verifică prin cod și teste.

## 17. Limite de rată

Serverul aplică token bucket-uri pe proces. O cerere refuzată din cauza limitei primește `RATE_LIMITED`, nu este executată și nu scrie date de domeniu. Câmpul `message` indică doar că limita temporară a fost depășită; nu include prag intern, IP sau date despre alte conturi.

| Domeniu | Capacitate inițială | Reumplere | Cheie |
| --- | ---: | ---: | --- |
| Cereri totale pe conexiune | 30 token-uri | 120/minut | conexiune TLS |
| `register` + `login` | 5 token-uri | 10/minut | IP peer normalizat |
| `send_message` | 10 token-uri | 30/minut | ID-ul contului expeditor |

Fiecare operație se aplică mai multor bucket-uri: toate cererile folosesc bucket-ul conexiunii, autentificarea/înregistrarea folosește și bucket-ul IP, iar trimiterea mesajului folosește și bucket-ul contului. Consumul este atomic în două faze: serverul verifică întâi că fiecare bucket aplicabil are cel puțin un token; dacă toate au, consumă exact un token din fiecare; dacă oricare este gol, refuză cererea cu `RATE_LIMITED` fără să consume niciun token din celelalte bucket-uri. La bucket gol, serverul refuză imediat; nu ține cererea într-o coadă de așteptare și nu face retry automat. Evenimentele serverului nu consumă token-uri; ACK-urile sunt cereri client și consumă limita totală a conexiunii.

Starea limiterelor este în memorie și se resetează la restart; limitele sunt per proces, nu un plafon distribuit între mai multe instanțe. Implementarea limitează tabela de bucket-uri la 10.000 chei: elimină întâi bucket-urile neatinse și complet reumplute; dacă nu există loc, refuză cheia nouă cu `RATE_LIMITED` fără să evicteze un bucket activ. Intrarea IP provine din peer-ul TCP observat; versiunea inițială nu are proxy de încredere și nu folosește headere furnizate de client.
