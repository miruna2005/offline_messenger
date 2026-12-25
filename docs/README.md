# Documentația proiectului

Acest director conține specificația și proiectarea software (SSD) pentru Offline Messenger, împreună cu planul de implementare împărțit în task-uri. Documentele descriu comportamentul și arhitectura țintă. Ele nu dovedesc că o funcționalitate există: codul și testele din repository arată starea implementată și verificată.

## Ordinea de citire

Înainte de a lucra la un task, agentul citește în această ordine:

1. [`../AGENTS.md`](../AGENTS.md) — reguli obligatorii pentru lucru, branch-uri, verificări și handoff.
2. [`../README.md`](../README.md) — scopul proiectului și rezumatul cerințelor.
3. Acest fișier — harta documentației și relația dintre SSD și implementare.
4. [`HIGH_LEVEL.md`](HIGH_LEVEL.md) — scop, utilizatori, fluxuri principale, limite și criterii generale de reușită.
5. [`DECISIONS.md`](DECISIONS.md) — deciziile de arhitectură și motivele lor.
6. [`CONTRACTS.md`](CONTRACTS.md) — comportamentul observabil al protocolului și regulile de identitate, mesagerie, livrare, reply, istoric și erori.
7. [`ENGINEERING_RULES.md`](ENGINEERING_RULES.md) — convenții de implementare, dependențe, Git, verificări și handoff.
8. [`TASKS.md`](TASKS.md) — ordinea task-urilor, dependențele și statusul lor.
9. Fișierul task-ului atribuit din [`tasks/`](tasks/) — scopul, criteriile de acceptare, pașii și jurnalul acelui task.

Dacă un document necesar lipsește sau documentele se contrazic, agentul notează problema și nu inventează în tăcere decizia ori contractul lipsă. Poate continua doar cu lucrul care nu depinde de problema respectivă.

## Rolul documentelor

- `HIGH_LEVEL.md` definește ce construim și ce lăsăm în afara primei versiuni.
- `DECISIONS.md` înregistrează alegerile care afectează arhitectura, inclusiv transportul criptat, autentificarea, persistența și accesul serverului la conținutul mesajelor.
- `CONTRACTS.md` definește ce observă clientul și serverul: mesaje de protocol, reguli de acces, livrare offline, reply-uri, istoric, erori și garanții.
- `ENGINEERING_RULES.md` stabilește cum se implementează, verifică și livrează schimbările.
- `TASKS.md` este indexul planului de lucru. Fișierele individuale din `tasks/` conțin criteriile de acceptare și jurnalul de execuție.
- `tasks/_TEMPLATE.md` este modelul pentru task-uri noi; se copiază, apoi se completează cu cerințe specifice.

## Specificație și stare implementată

SSD-ul descrie ținta convenită. Implementarea poate fi incompletă, iar testele pot acoperi numai o parte din contract. Înainte de a schimba codul, verifică starea reală din repository și rezultatele testelor; nu deduce implementarea din documentație.

Un task se marchează `done` numai după ce schimbările lui sunt integrate în baza comună și criteriile de acceptare au fost verificate. Fiecare task se lucrează și se livrează pe branch-ul său dedicat, conform `AGENTS.md` și `ENGINEERING_RULES.md`.
