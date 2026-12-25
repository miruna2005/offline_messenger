# Decizii de proiectare

Acest document fixează deciziile arhitecturale pentru versiunea inițială a Offline Messenger. Ele sunt ținta SSD; implementarea trebuie verificată separat. O schimbare ulterioară se justifică aici și se reflectă în `CONTRACTS.md` și în task-urile afectate înainte de modificarea codului.

## D01 — Aplicație client–server, un singur workspace Rust

**Status:** acceptată pentru versiunea inițială.

Proiectul va fi un workspace Rust cu un crate comun pentru tipuri și logică de domeniu și binare separate pentru server și client. Serverul este punctul central pentru autentificare, rutare, păstrarea mesajelor offline și istoric. Clientul se conectează la un server configurat.

**Motiv:** separă responsabilitățile și permite construirea și testarea componentelor comune fără a împărți prematur proiectul în mai multe crate-uri. Structura exactă de module și dependențele se stabilesc în `ENGINEERING_RULES.md` înainte de implementare.

## D02 — TCP securizat cu TLS 1.3 și chei de sesiune distincte

**Status:** acceptată pentru versiunea inițială.

Conexiunile client–server folosesc TCP protejat cu TLS 1.3 printr-o bibliotecă Rust matură. TLS negociază chei efemere pentru fiecare conexiune; o conexiune nouă primește o sesiune criptografică nouă. Nu se reutilizează chei de sesiune între conexiuni și aplicația nu implementează algoritmi criptografici proprii.

Clientul verifică certificatul serverului conform unei configurații explicite de încredere. Versiunea inițială nu acceptă conectarea în mod nesecurizat ca fallback și nu dezactivează verificarea certificatului pentru a ascunde erori de configurare. Detaliile pentru certificate în dezvoltare și rulare vor fi definite în `ENGINEERING_RULES.md`.

**Motiv:** TLS oferă confidențialitate, integritate și negociere standardizată a cheilor distincte per sesiune. Criptarea TLS protejează traficul în tranzit; ea nu este criptare end-to-end.

## D03 — Serverul poate citi mesajele

**Status:** acceptată pentru versiunea inițială.

Mesajele sunt criptate în tranzit între client și server. Serverul procesează textul în clar pentru stocare, livrare offline, istoric și rutarea reply-urilor. Versiunea inițială nu oferă criptare end-to-end și nu pretinde că serverul nu poate citi conținutul.

**Motiv:** livrarea offline și istoricul centralizate sunt necesare cerinței, iar criptarea end-to-end ar necesita gestionarea cheilor utilizatorilor și un model suplimentar de backup și recuperare, care nu sunt cerute pentru prima versiune.

## D04 — Autentificare prin cont și parolă

**Status:** acceptată pentru versiunea inițială.

Fiecare utilizator are un nume de utilizator unic și o parolă. Serverul verifică identitatea după stabilirea TLS și asociază conexiunea autentificată cu un identificator intern de utilizator. Operațiile ulterioare folosesc această identitate de sesiune; clientul nu poate alege printr-un câmp arbitrar utilizatorul în numele căruia citește sau trimite.

Parolele nu se stochează în clar. Se stochează doar hash-uri obținute cu o funcție modernă de derivare pentru parole și parametri adecvați bibliotecii alese. Hash-ul și materialul secret nu se scriu în loguri. Politica exactă pentru creare cont, nume, limite și erori se definește în `CONTRACTS.md`.

**Motiv:** identitatea verificată este necesară pentru a izola istoricul, inboxul și operațiile utilizatorilor. Modelul este suficient pentru aplicația inițială fără a introduce un furnizor extern de identitate.

## D05 — Protocol binar încadrat cu JSON UTF-8

**Status:** acceptată pentru versiunea inițială.

Protocolul aplicației folosește mesaje JSON UTF-8 peste TLS. Fiecare mesaj este precedat de lungimea sa ca număr unsigned de 32 de biți, în ordine big-endian. Serverul și clientul impun o limită maximă de dimensiune a cadrului, stabilită în `CONTRACTS.md`, și resping cadrele invalide sau prea mari fără să aloce memorie necontrolat.

Mesajele cerere/răspuns și evenimentele serverului includ identificatori expliciți, conform contractelor. Protocolul nu se bazează pe delimitări de linii sau pe presupunerea că un apel de citire TCP corespunde unui mesaj complet.

**Motiv:** încadrarea explicită funcționează cu fluxurile TCP, permite payload-uri text și JSON ușor de inspectat în teste și evită ambiguitatea delimitării prin newline.

## D06 — SQLite pentru conturi, mesaje și istoric

**Status:** acceptată pentru versiunea inițială.

Serverul persistă conturile și mesajele într-o bază SQLite locală. Stocarea mesajelor este sursa de adevăr atât pentru inboxul offline, cât și pentru istoricul utilizatorului. Scrierea mesajului și orice actualizare legată de livrarea lui trebuie să respecte tranzacțiile și contractul de livrare definit în `CONTRACTS.md`.

Fișierul bazei de date și eventualele copii de siguranță nu se adaugă în Git. SQLite nu oferă prin această decizie criptare at-rest; protecția discului și accesul la fișier țin de mediul de rulare și trebuie menționate în documentația de operare.

**Motiv:** oferă persistență locală cu tranzacții fără a cere un serviciu de bază de date separat, potrivită pentru dimensiunea inițială a proiectului.

## D07 — Livrare durabilă și confirmată de client

**Status:** acceptată pentru versiunea inițială.

Un mesaj destinat unui utilizator offline rămâne persistent până când clientul destinatar îl primește și confirmă explicit recepția. Serverul poate retransmite un mesaj după deconectare sau reconectare; protocolul folosește identificatori stabili ai mesajelor pentru ca clientul să recunoască duplicatele. Livrarea nu se consideră „exactly once” la nivel de rețea.

**Motiv:** o conexiune se poate întrerupe după ce serverul trimite datele, dar înainte să afle dacă clientul le-a procesat. Persistența și confirmarea permit livrare cel puțin o dată, iar deduplicarea după ID previne afișarea repetată.

## D08 — Reply-ul referă un mesaj persistent

**Status:** acceptată pentru versiunea inițială.

Un reply este un mesaj obișnuit care conține ID-ul mesajului la care răspunde. Serverul validează că mesajul referit există și că autorul reply-ului are dreptul să îl refere conform regulilor din `CONTRACTS.md`. Reply-ul păstrează propriul ID și propriul ciclu de livrare.

**Motiv:** un ID stabil leagă reply-ul de mesajul corect chiar dacă mesajele ajung asincron sau sunt reordonate la reconectare.

## D09 — Istoricul este autorizat și filtrat de server

**Status:** acceptată pentru versiunea inițială.

Serverul verifică identitatea autentificată și returnează numai mesajele la care utilizatorul are drept de acces. Istoricul este paginat sau limitat; dimensiunea și ordinea rezultatelor vor fi precizate în `CONTRACTS.md`. Clientul nu poate obține istoricul altui utilizator schimbând un ID în cerere.

**Motiv:** istoricul individual este o cerință, iar autorizarea server-side previne accesul accidental sau intenționat la conversațiile altor conturi.

## D10 — Erori explicite, fără informații secrete

**Status:** acceptată pentru versiunea inițială.

Protocolul distinge erorile de validare, autentificare/autorizare, stare/conexiune și erorile interne prin coduri stabile definite în `CONTRACTS.md`. Răspunsurile către client nu includ stack trace, parole, token-uri, chei sau detalii interne sensibile. Logurile serverului nu includ conținutul complet al mesajelor sau secrete de autentificare.

**Motiv:** permite tratarea deterministă a erorilor de către client și reduce expunerea datelor utilizatorilor.

## Schimbarea deciziilor

Orice propunere de schimbare include: identificatorul deciziei, problema rezolvată, alternativele considerate, impactul asupra securității și contractelor, migrarea datelor dacă este cazul și task-urile afectate. Până la acceptarea și documentarea schimbării, agenții implementează decizia curentă.
