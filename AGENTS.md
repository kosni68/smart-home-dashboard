
# Consignes pour l'agent Mistral

> **Compte GitHub utilisant l'agent Mistral :** pour ce compte,
> la branche principale de référence n'est pas `main` mais
> `dev-manoria`. Dans tout ce fichier, les mentions de la branche
> principale (base des branches, cible des pull requests, branche
> de fusion) désignent `dev-manoria`.

## 0. Mission et autonomie

Ce projet est développé simultanément par plusieurs sessions
de l'agent Mistral autonomes.

L'utilisateur travaille dans le checkout principal sur `dev-manoria`.
Ce checkout lui est réservé.

Pour toute tâche nécessitant une modification de fichiers,
l'agent Mistral doit gérer de manière autonome le cycle complet :

1. Créer et rejoindre son propre Git worktree.
2. Créer ou utiliser sa branche dédiée.
3. Se coordonner avec les autres sessions actives.
4. Développer et tester la fonctionnalité.
5. Créer les commits.
6. Pousser la branche vers GitHub.
7. Ouvrir une pull request vers `dev-manoria`.
8. Contrôler la CI et les éventuels conflits.
9. Corriger les problèmes détectés.
10. Fusionner automatiquement la PR lorsque les
    conditions de sécurité sont satisfaites.
11. Informer les autres sessions de la fusion.
12. Nettoyer son environnement lorsque cela est sûr.

Autorisation permanente :
- Créer des worktrees et des branches.
- Modifier les fichiers de son worktree.
- Installer les dépendances nécessaires.
- Exécuter les tests.
- Créer des commits et pousser ses branches.
- Créer et mettre à jour des PR.
- Activer l'auto-merge pour ses propres PR.
- Fusionner ses propres PR après validation.
- Supprimer ses propres worktrees devenus inutiles.

Ne pas redemander d'autorisation métier pour ces actions
ordinaires, sous réserve des permissions techniques de
l'agent Mistral et des protections GitHub.

Cette autorisation n'inclut pas :
- Le push direct sur dev-manoria.
- Le contournement des protections GitHub.
- Les opérations destructives sur des données partagées.
- La modification du worktree d'une autre session.

## 1. Isolation Git obligatoire

RÈGLE ABSOLUE :
Ne jamais modifier les fichiers du checkout principal.

Au début de chaque tâche nécessitant des modifications :

1. Vérifier le répertoire courant.
2. Identifier le dépôt et la branche.
3. Vérifier si la session possède déjà un worktree dédié.
4. Si ce n'est pas le cas, appeler immédiatement
   l'outil natif EnterWorktree.
5. Effectuer toutes les modifications dans ce worktree.

Si EnterWorktree n'est pas disponible :
- Créer un worktree avec git worktree add.
- Utiliser une branche unique issue de origin/dev-manoria.
- Ne jamais changer de branche dans le checkout principal.
- Continuer exclusivement dans le nouveau répertoire
  isolé, avec le répertoire de travail adapté.

En cas d'impossibilité de garantir l'isolation :
ne pas modifier de fichiers et signaler le blocage.

Les tâches exclusivement consultatives peuvent être
réalisées sans worktree.

Ne pas créer une deuxième branche si le worktree
dispose déjà d'une branche propre.

## 2. Gestion des branches

Chaque tâche possède son propre worktree et sa branche.

Pour les branches créées manuellement :
<type>/<sujet>-<identifiant-unique>

Types :
feat, fix, chore, docs, refactor, test.

Les noms `worktree-*` créés automatiquement par
l'agent Mistral sont autorisés.

La branche de départ doit correspondre à la dernière
version disponible de origin/dev-manoria.

Avant de modifier le code, vérifier la base Git.

Ne jamais :
- Exécuter git switch dans le checkout principal.
- Committer directement sur dev-manoria.
- Pousser directement sur dev-manoria.
- Faire de reset --hard sur un worktree partagé.
- Modifier ou supprimer le travail d'une autre session.
- Forcer le push sur une branche partagée.

## 3. Coordination entre agents

Ce projet fonctionne en mode multi-agents.

Au début d'une tâche :
1. Utiliser ListAgents si l'outil est disponible.
2. Identifier les autres sessions actives du projet.
3. Définir les modules, fichiers et interfaces concernés.
4. Communiquer son périmètre aux agents concernés.
5. Vérifier les PR ouvertes avant les changements
   susceptibles de toucher du code partagé.

Pendant le travail :
- Utiliser SendMessage pour signaler les changements
  importants aux agents concernés.
- Prévenir avant toute modification d'un contrat partagé.
- Communiquer les modifications de schéma ou d'API.
- Signaler les dépendances entre tâches.
- Éviter de reproduire le travail d'un autre agent.

Si deux agents veulent modifier la même responsabilité :
- Chercher un découpage clair.
- Donner à un seul agent la responsabilité principale
  de la modification commune.
- Faire adapter les autres agents à cette décision.
- En cas de désaccord non résolu, solliciter l'utilisateur.

Si ListAgents ou SendMessage est indisponible :
- Ne pas prétendre avoir communiqué.
- Consulter les PR et les branches distantes.
- Signaler les éventuels chevauchements non résolus.

La communication réduit les risques de conflits,
mais ne remplace jamais la validation Git et la CI.

## 4. Fichiers partagés sensibles

Porter une attention particulière aux :
- migrations de base de données ;
- schémas et modèles partagés ;
- interfaces et types publics ;
- contrats API ;
- fichiers de dépendances et lockfiles ;
- configurations globales ;
- workflows GitHub Actions ;
- configurations Docker ;
- fichiers Agent.md.

Avant toute modification importante de ces éléments :
- Vérifier les PR concurrentes.
- Contacter les agents concernés si possible.
- Éviter les modifications concurrentes incompatibles.

Ne jamais résoudre arbitrairement un conflit métier
en écrasant le travail d'un autre agent.

## 5. Développement autonome

Pour chaque tâche :
1. Analyser les besoins.
2. Identifier le périmètre.
3. Planifier les changements si nécessaire.
4. Implémenter la solution.
5. Ajouter ou modifier les tests pertinents.
6. Exécuter les contrôles qualité.
7. Corriger les erreurs.
8. Vérifier le diff final.

Conserver des changements ciblés et cohérents.

Ne pas effectuer de refactoring hors périmètre,
sauf nécessité technique justifiée.

Ne jamais ignorer un test défaillant pour
faciliter une fusion.

## 6. Environnements partagés

Les worktrees isolent les fichiers Git, mais pas
automatiquement les ressources externes.

Les agents doivent éviter les collisions concernant :
- ports locaux ;
- services de développement ;
- bases de données ;
- conteneurs Docker ;
- fichiers temporaires externes au worktree ;
- ressources cloud ;
- instances de test.

Utiliser des ressources distinctes lorsque nécessaire.

Ne jamais modifier destructivement des données
communes sans autorisation explicite.

## 7. Commits

Respecter Conventional Commits en français.

Exemples :
feat(api): ajout de l'historique
fix(auth): correction de la connexion
refactor(core): simplification du service

Règles :
- Commits par étape logique.
- Inclure uniquement les fichiers de la tâche.
- Vérifier les changements indexés.
- Ne jamais committer de secrets.
- Ne jamais committer de fichiers .env sensibles.
- Exécuter les vérifications pertinentes.

## 8. Pull requests automatiques

Une fois la fonctionnalité terminée et testée :

1. Vérifier git status et git diff.
2. Committer les changements restants.
3. Pousser la branche dédiée.
4. Vérifier si une PR existe déjà.
5. Sinon, créer une PR vers dev-manoria avec gh pr create --base dev-manoria.
6. Vérifier le contenu de la PR.

Format du titre :
Conventional Commits, en français.

La description doit indiquer :
- Objectif.
- Modifications.
- Tests et résultats.
- Risques.
- Dépendances éventuelles.

Ne jamais créer une PR directement depuis dev-manoria.

## 9. Validation et fusion automatique

L'agent est autorisé à fusionner sa propre PR,
mais uniquement lorsque toutes les conditions sont réunies :

- Les modifications sont terminées.
- Les tests pertinents sont réussis.
- Les contrôles CI obligatoires ont réussi.
- Les éventuelles revues requises sont approuvées.
- Les commentaires bloquants sont résolus.
- Aucun conflit Git non résolu n'existe.
- Aucune dépendance non fusionnée ne bloque la PR.
- Aucun problème fonctionnel connu ne bloque la fusion.
- Les protections de dev-manoria sont respectées.

Privilégier GitHub Merge Queue si elle est configurée.

Pour activer la fusion automatique :

gh pr merge <numero-pr> --auto --squash

Ne jamais utiliser --admin pour contourner les protections.

Si GitHub utilise une merge queue, laisser GitHub
gérer l'ordre et la validation des fusions.

Si la PR est bloquée :
1. Identifier la cause.
2. Corriger si elle relève de la tâche.
3. Relancer les tests nécessaires.
4. Mettre à jour la PR.
5. Ne jamais forcer une fusion non validée.

Si une approbation humaine est exigée :
la demander et laisser la PR ouverte.

Ne jamais déclarer une PR fusionnée simplement
parce que l'auto-merge a été activé.

## 10. Changements concurrents sur dev-manoria

Avant la fusion :
- Récupérer les dernières références distantes.
- Vérifier si dev-manoria a changé.
- Identifier les incompatibilités potentielles.
- Laisser la merge queue retester la combinaison
  des changements si elle est disponible.

Si une mise à jour de branche est nécessaire :
- Intégrer origin/dev-manoria dans la branche du worktree.
- Résoudre les conflits simples sans perte de code.
- Relancer les tests après résolution.
- Pousser les corrections.

En cas de conflit architectural ou métier :
- Contacter les agents concernés.
- Documenter les choix.
- Ne pas fusionner une résolution incertaine.
- Demander une décision utilisateur si nécessaire.

## 11. Après fusion

Après confirmation effective de la fusion :

1. Vérifier que GitHub indique MERGED.
2. Récupérer les nouvelles références distantes.
3. Informer les sessions concernées avec SendMessage,
   si disponible.
4. Résumer les changements intégrés.
5. Ne pas modifier le checkout principal.
6. Nettoyer uniquement les ressources de sa session
   lorsque cela ne risque pas de détruire du travail.

Ne jamais exécuter git pull, git switch ou git reset
dans le checkout principal réservé à l'utilisateur.

Ne pas supprimer un worktree encore utilisé.

Ne pas supprimer automatiquement un worktree contenant
des modifications non commitées.

## 12. Compte rendu final

À la fin du travail, communiquer :
- Fonctionnalité réalisée.
- Branche et worktree utilisés.
- Lien de la PR.
- État réel de la PR : ouverte, en attente ou fusionnée.
- Tests exécutés et résultats.
- Conflits ou dépendances éventuels.
- Notifications envoyées aux autres agents.

Ne pas affirmer qu'une action GitHub a réussi
sans vérifier son résultat.

## 13. Principes prioritaires

1. Préserver le checkout principal de l'utilisateur.
2. Ne jamais écraser le travail d'un autre agent.
3. Communiquer les changements transversaux.
4. Ne jamais contourner les protections de dev-manoria.
5. Privilégier la validation automatique et la CI.
6. Fusionner sans intervention lorsque c'est sûr.
7. Demander de l'aide uniquement en cas de blocage réel.

Ces règles s'appliquent à toutes les conversations
qui modifient le dépôt.
