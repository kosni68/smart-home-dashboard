# Consignes pour Claude

## Workflow Git : une branche et une PR par conversation

Chaque conversation qui modifie des fichiers travaille sur sa propre branche et se termine par une pull request vers `main`. Cette consigne vaut autorisation permanente de créer des branches, committer, pousser et ouvrir des PR dans ce dépôt, sans redemander.

### 1. Créer la branche avant la première modification

```sh
git fetch origin
git switch -c <type>/<sujet-court> origin/main --no-track
```

- Nom : `<type>/<sujet-en-kebab-case>`, avec `type` parmi `feat`, `fix`, `chore`, `docs`, `refactor`, `test` (ex. `feat/historique-humidite`).
- Toujours partir de `origin/main` à jour, même si une autre branche est actuellement extraite, sauf si l'utilisateur demande explicitement de continuer le travail d'une branche existante.
- Ne jamais committer directement sur `main`.
- Si l'arbre de travail contient déjà des modifications non commitées qui ne viennent pas de la conversation, demander à l'utilisateur quoi en faire avant de changer de branche.
- Pas de branche pour une conversation qui ne modifie aucun fichier (question, lecture de code).

### 2. Committer

- Format Conventional Commits, comme l'historique : `feat(scope): description en français`.
- Un commit par étape logique ; ne jamais versionner `.env`, clés, certificats ou sauvegardes (voir `.gitignore`).
- Avant de committer, lancer les vérifications de la CI concernées par le changement (voir `.github/workflows/ci.yml`).

### 3. Ouvrir la pull request à la fin du travail

```sh
git push -u origin HEAD
gh pr create --base main --title "<titre Conventional Commits>" --body "<corps>"
```

- Corps de la PR : résumé, liste des changements, comment tester.
- Donner le lien de la PR à l'utilisateur.
- Si la PR existe déjà (nouvelles demandes dans la même conversation), pousser simplement de nouveaux commits sur la branche.
- Ne pas fusionner la PR : la fusion reste à l'utilisateur.
