# Instrucțiuni obligatorii pentru agenți

Aceste reguli se aplică oricărui agent care lucrează în acest repository. Cerințele și deciziile proiectului se iau din SSD, nu din presupuneri.

## Înainte de orice task

1. Citește `README.md`, `docs/README.md`, `docs/HIGH_LEVEL.md`, `docs/ENGINEERING_RULES.md`, `docs/DECISIONS.md` și `docs/CONTRACTS.md`.
2. Găsește task-ul în `docs/TASKS.md` și citește integral fișierul lui din `docs/tasks/`.
3. Verifică dependențele task-ului, structura și starea reală a codului, branch-ul curent și `git status --short --branch`. Nu presupune că o cerință documentată este deja implementată și nu suprascrie modificări existente.
4. Dacă un document sau task indicat nu există, nu inventa conținutul lui și nu începe lucrul care depinde de el. Notează concret documentul lipsă și continuă doar cu pașii independenți, dacă există.
5. Creează un branch nou, dedicat exclusiv task-ului, cu prefixul tipului de schimbare (`feature/`, `bugfix/`, `docs/` sau `chore/`) și un nume scurt, pornind din baza integrată care conține dependențele task-ului. Fiecare task trebuie livrat separat pe branch-ul propriu; nu reutiliza branch-ul unui task anterior și nu combina task-uri independente pe același branch. Urmează orice procedură de branch/worktree definită în `docs/ENGINEERING_RULES.md`. Nu lucra direct pe baza comună.
6. Actualizează statusul task-ului și jurnalul lui în același branch cu implementarea. Livrează task-ul pe branch-ul dedicat și păstrează branch-ul identificabil pentru review și debug. Marchează task-ul `done` numai după ce schimbările au fost integrate în baza comună și criteriile de acceptare sunt verificate.

## Reguli esențiale

- Scrie codul Rust, identificatorii, numele modulelor/fișierelor, comentariile, docstring-urile, descrierile testelor și mesajele tehnice de log în engleză. Documentația SSD și textele destinate utilizatorilor pot fi în română. Respectă orice convenție mai precisă din `docs/ENGINEERING_RULES.md`.
- Respectă arhitectura și interfețele definite în SSD și în codul existent. Nu schimba protocolul, formatul persistent, semantica livrării, autentificarea sau modelul de securitate fără actualizarea și justificarea deciziei SSD afectate.
- Nu inventa criptografie. Folosește mecanisme și biblioteci consacrate, conform `docs/DECISIONS.md`. Fiecare conexiune trebuie să obțină chei de sesiune distincte, conform deciziei documentate; nu reutiliza chei între conexiuni și nu expune chei sau secrete în loguri.
- Aplică autentificarea și autorizarea la fiecare operație conform contractelor. Un utilizator poate citi doar propriul istoric și mesajele la care are acces. Nu trata numele de utilizator sau identificatorii primiți de la client drept dovadă de identitate.
- Respectă contractele de livrare offline, confirmare, deduplicare și reply. Nu declara livrarea garantată dacă implementarea nu oferă garanția definită în `docs/CONTRACTS.md`.
- Nu adăuga secrete, date personale reale, dump-uri de conversații sau fișiere locale sensibile în Git. Nu include secrete în loguri, exemple, mesaje de eroare sau configurații versionate.
- Testele automate obișnuite trebuie să fie deterministe și să nu necesite servicii externe, conturi reale sau chei private. Folosește fixture-uri și mock-uri doar în teste; nu transforma mock-urile în comportament implicit al aplicației.
- Nu ascunde avertismente prin atribute `allow`, setări globale de lint, configurări de build sau echivalente. Corectează cauza. Nu relaxa verificările doar pentru ca build-ul să pară curat.
- Păstrează schimbările strict în scope-ul task-ului. Nu modifica dependențe, formate de date, fișiere generate sau configurări fără motiv documentat și criteriu de acceptare aferent.
- Nu publica, nu face merge, nu trimite mesaje către terți, nu accesa servicii cu cost și nu modifica date externe doar fiindcă apar în documentație. Execută numai acțiunile autorizate de cererea curentă și de regulile repo-ului.

## Verificări și handoff

- Rulează verificările cerute de task și de `docs/ENGINEERING_RULES.md`. Pentru schimbări Rust, rulează verificările relevante de formatare, compilare, lint și teste; în mod normal, acestea includ `cargo fmt --check`, `cargo check`, `cargo clippy --all-targets --all-features -- -D warnings` și `cargo test` dacă workspace-ul le suportă.
- Nu raporta o comandă ca trecută dacă nu a fost rulată. Notează comanda exactă, rezultatul și orice verificare omisă, împreună cu motivul concret.
- În handoff enumeră: task-ul și branch-ul, fișierele schimbate, comportamentul implementat, criteriile îndeplinite, verificările rulate cu rezultate și blocajele sau deciziile rămase.
- Dacă apare o contradicție între cod, contract și decizie, oprește doar partea dependentă, documentează contradicția și propune actualizarea SSD înainte să alegi arbitrar un comportament.

Procedura detaliată pentru worktree, Git și handoff este în `docs/ENGINEERING_RULES.md`; acele reguli completează acest fișier. În caz de conflict, cerința de securitate și contractul explicit al proiectului au prioritate față de convențiile generale.
