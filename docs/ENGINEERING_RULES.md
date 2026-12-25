# Reguli de inginerie

Acest document stabilește *cum* se implementează, se verifică și se livrează schimbările. El completează `AGENTS.md`; în caz de conflict, cerința de securitate și contractul explicit din `CONTRACTS.md` au prioritate. Deciziile de arhitectură sunt în `DECISIONS.md` și nu se schimbă fără actualizarea deciziei afectate.

## 1. Structura workspace-ului

Proiectul este un singur workspace Cargo (D01) cu un crate comun și două binare.

```text
offline-messenger/
├── Cargo.toml              # [workspace] members
├── crates/
│   ├── common/             # tipuri de protocol, erori, logică de domeniu partajată
│   │   ├── Cargo.toml
│   │   └── src/lib.rs
│   ├── server/             # binar: om-server
│   │   ├── Cargo.toml
│   │   └── src/main.rs
│   └── client/             # binar: om-client
│       ├── Cargo.toml
│       └── src/main.rs
└── docs/
```

- `common` conține: tipurile mesajelor de protocol (cerere, răspuns, eveniment), codurile de eroare din `CONTRACTS.md` §8, encodarea/decodarea cadrelor length-framed, validările comune (username, parolă, limite) și modelul mesajului. Nu depinde de `server` sau `client`.
- `server` conține: ascultătorul TLS, autentificarea, persistența SQLite, rutarea, livrarea offline și limitarea de rată.
- `client` conține: conectarea TLS, interfața de linie de comandă, gestionarea evenimentelor și a confirmărilor.
- Logica de domeniu testabilă stă în `common` sau în module de bibliotecă ale crate-urilor binare, nu în `main.rs`, ca să poată fi acoperită de teste.

## 2. Limbaj și convenții de cod

- Cod, identificatori, nume de module și fișiere, comentarii, docstring-uri, descrieri de teste și mesaje tehnice de log: **engleză**. Documentația SSD și textele pentru utilizator pot fi în română.
- Numele de fișiere și module Rust folosesc `snake_case`; tipurile și trait-urile `UpperCamelCase`; constantele `SCREAMING_SNAKE_CASE`.
- Erorile de bibliotecă folosesc tipuri de eroare explicite (de ex. prin `thiserror`); se evită `unwrap`/`expect`/`panic!` pe căile care tratează intrări de rețea sau I/O. Un `expect` este permis doar pentru invariante imposibile, cu mesaj care explică invariantul.
- Codurile de eroare expuse clientului sunt exact cele din `CONTRACTS.md` §8; nu se adaugă coduri noi fără actualizarea contractului.

## 3. Dependențe

- Nu se inventează criptografie (D02, `AGENTS.md`). Se folosesc biblioteci consacrate:
  - TLS 1.3: `rustls` (cu `tokio-rustls` dacă se folosește async) sau echivalent matur. Fără configurări care dezactivează verificarea certificatului.
  - Hash de parole: `argon2` (sau `bcrypt`), cu parametri impliciți recomandați de bibliotecă; nu se implementează derivarea manual.
  - UUID v4 cu sursă criptografică: `uuid` cu feature-ul `v4`.
  - JSON: `serde` + `serde_json`.
  - SQLite: `rusqlite` (sau `sqlx` cu SQLite), cu tranzacții pentru scrierile mesajelor.
- Orice dependență nouă sau schimbare de versiune majoră are motiv documentat în task și criteriu de acceptare aferent (`AGENTS.md`). Nu se modifică `Cargo.lock` în afara scope-ului task-ului.
- Nu se activează feature-uri care relaxează verificările de securitate sau de lint.

## 4. Fără erori și fără avertismente

Aceasta este o cerință de calitate care, dacă nu e respectată, invalidează proiectul (`README.md`, `HIGH_LEVEL.md` §7).

- Se corectează cauza avertismentului, nu se maschează.
- **Interzis**: `#![allow(warnings)]`, `#[allow(...)]` pe scop larg pentru a ascunde lint-uri, `RUSTFLAGS` care dezactivează warning-uri, setări globale în `Cargo.toml`/`.cargo/config.toml` care suprimă lint-uri, sau `#[allow(dead_code)]` pentru cod nefolosit care ar trebui eliminat.
- Un `#[allow(...)]` îngust este acceptat **doar** cu justificare scrisă în comentariu și în jurnalul task-ului, când lint-ul este un fals pozitiv dovedit; altfel se rezolvă.
- Codul mort se elimină, nu se tolerează.

## 5. Verificări obligatorii

Înainte de handoff, pe schimbări Rust, se rulează în ordine și toate trebuie să treacă:

```bash
cargo fmt --all --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```

- `cargo fmt --all --check` nu trebuie să raporteze diferențe; formatarea se aplică cu `cargo fmt --all`.
- `cargo clippy ... -- -D warnings` tratează orice avertisment ca eroare; build-ul trebuie să fie curat fără suprimări.
- Dacă o verificare nu se rulează (de ex. workspace-ul nu o suportă încă), se notează explicit comanda omisă și motivul; nu se raportează ca trecută.
- Nu se raportează o comandă drept „passed” dacă nu a fost rulată efectiv (`AGENTS.md`).

## 6. Teste

- Testele sunt deterministe, nu depind de rețea externă, conturi reale, ceas de perete real sau chei private.
- Baza de date de test folosește SQLite în memorie sau un fișier temporar izolat per test; nu se scrie în baza de date reală a serverului.
- Certificatele TLS de test sunt generate local pentru teste, nu sunt certificate reale și nu se versionează chei private reale.
- Fixture-urile și mock-urile există doar în teste; nu devin comportament implicit al aplicației (`AGENTS.md`).
- Testele acoperă criteriile contractuale din `CONTRACTS.md` §16: sesiuni TLS distincte, livrare offline și pending→delivered, deduplicare la retransmitere, idempotența `client_message_id` și a ACK-ului, reguli de reply, izolarea istoricului, respingerea intrărilor invalide fără panică, și absența secretelor în erori și loguri.

## 7. Securitate și secrete

- Parolele, hash-urile, cheile TLS, token-urile și conținutul mesajelor nu apar în loguri (D04, D10, `CONTRACTS.md` §8).
- Fișierul bazei de date SQLite, backup-urile, cheile private și certificatele de dezvoltare nu se adaugă în Git. Se adaugă în `.gitignore`.
- Mesajele de eroare către client respectă `CONTRACTS.md`: fără stack trace, SQL, căi locale, versiuni de biblioteci sau detalii de autentificare.
- Identitatea se ia din sesiunea autentificată, niciodată dintr-un câmp trimis de client.

## 8. Logging

- Logurile tehnice sunt în engleză și pe niveluri (de ex. `tracing` sau `log`): `error`/`warn` pentru probleme, `info` pentru evenimente de ciclu de viață, `debug` pentru detalii de dezvoltare.
- Nu se loghează conținutul complet al mesajelor, parole sau secrete. Se pot loga ID-uri și metadate neconfidențiale.
- Nivelul implicit de log în producție nu expune date de domeniu sensibile.

## 9. Git, branch-uri și worktree

Conform `AGENTS.md`, fiecare task se livrează pe branch-ul lui dedicat, pornit din baza integrată care conține dependențele task-ului.

- Numele branch-ului: prefix de tip (`feature/`, `bugfix/`, `docs/`, `chore/`) + nume scurt, de preferință cu ID-ul task-ului, de ex. `feature/t03-encrypted-connections`.
- Nu se lucrează direct pe baza comună (de ex. `main`) și nu se reutilizează branch-ul unui task anterior.
- Un task combină strict schimbările lui; nu se amestecă task-uri independente pe același branch.
- Commit-uri mici, cu mesaj în engleză la imperativ (de ex. `Add TLS listener for server`). Mesajul descrie ce și de ce, nu doar fișierul.
- Pentru lucru izolat în paralel se poate folosi `git worktree add` dintr-un clone existent, pe un branch dedicat; se elimină worktree-ul propriu la final. Nu se rulează `git worktree prune` într-un clone partajat.
- Statusul task-ului și jurnalul lui se actualizează în același branch cu implementarea.

## 10. Marcarea unui task `done`

Un task devine `done` numai după ce:

1. Schimbările au fost integrate în baza comună.
2. Criteriile de acceptare din fișierul task-ului au fost verificate prin cod și teste.
3. Verificările din secțiunea 5 trec fără erori și fără avertismente.

Până atunci, task-ul rămâne `todo` sau `in-progress` în `TASKS.md`.

## 11. Handoff

La predarea unui task se enumeră (`AGENTS.md`):

- Task-ul și branch-ul.
- Fișierele schimbate.
- Comportamentul implementat.
- Criteriile de acceptare îndeplinite.
- Verificările rulate, cu comanda exactă și rezultatul; verificările omise, cu motivul.
- Blocaje sau decizii rămase deschise.

## 12. Contradicții

Dacă apare o contradicție între cod, `CONTRACTS.md` și `DECISIONS.md`, se oprește doar partea dependentă, se documentează contradicția și se propune actualizarea SSD înainte de a alege arbitrar un comportament. Nu se schimbă în tăcere protocolul, formatul persistent, semantica livrării, autentificarea sau modelul de securitate.
