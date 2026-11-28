#!/usr/bin/env node
// Garde-fou des sessions Claude Code sur ce dépôt (hook PreToolUse, Bash et PowerShell).
//
// Le dépôt est privé sur l'offre GitHub gratuite : aucune protection de branche
// n'est disponible (l'API répond 403), et `gh pr merge --auto` fusionne sur-le-champ,
// avant que la CI ait tourné. Ce script refuse donc, avant exécution :
//   - `gh pr merge` tant que tous les contrôles CI du dernier commit de la PR ne sont
//     pas verts (ceux de REQUIRED_CHECKS doivent tous être présents) ;
//   - `gh pr merge --admin` et la fusion par `gh api …/pulls/<n>/merge` ;
//   - `git push` qui viserait main (refspec, HEAD sur main, push sans refspec depuis
//     main, --all, --mirror).
// En cas de doute sur une commande de fusion (gh absent, réponse illisible), il refuse.
// Il ne concerne que les sessions Claude Code : il ne remplace pas une vraie protection.

import { spawnSync } from 'node:child_process';

// Noms des jobs de .github/workflows/ci.yml. À tenir à jour si un job est ajouté ou
// renommé : « Images Docker » et « Bout en bout » n'apparaissent qu'après les autres
// (needs), d'où la liste.
export const REQUIRED_CHECKS = ['Backend Rust', 'Frontend React', 'Pont Matter', 'Images Docker', 'Bout en bout'];

const PASSING_BUCKETS = new Set(['pass', 'skipping']);

/** Découpe une commande shell en segments (&&, ||, ;, |, retours à la ligne). */
export function segments(command) {
  return command.split(/&&|\|\||[;|\n]/).map((s) => s.trim()).filter(Boolean);
}

/** Découpe un segment en mots, en tenant compte des guillemets simples et doubles. */
export function words(segment) {
  const out = [];
  const re = /"((?:[^"\\]|\\.)*)"|'([^']*)'|(\S+)/g;
  let m;
  while ((m = re.exec(segment)) !== null) out.push(m[1] ?? m[2] ?? m[3]);
  return out;
}

const MERGE_FLAGS_WITH_VALUE = new Set([
  '-R', '--repo', '-b', '--body', '-F', '--body-file', '-t', '--subject',
  '-A', '--author-email', '--match-head-commit',
]);

/** Analyse un segment `gh pr merge …` ; null si le segment n'en est pas un. */
export function parseMerge(segment) {
  const w = words(segment);
  const i = w.findIndex((x, k) => /(^|[\\/])gh(\.exe)?$/.test(x) && w[k + 1] === 'pr' && w[k + 2] === 'merge');
  if (i < 0) return null;
  const args = w.slice(i + 3);
  const result = { target: null, repo: null, admin: false, disableAuto: false };
  for (let k = 0; k < args.length; k++) {
    const a = args[k];
    if (a === '--admin') result.admin = true;
    else if (a === '--disable-auto') result.disableAuto = true;
    else if (a === '-R' || a === '--repo') result.repo = args[++k] ?? null;
    else if (a.startsWith('--repo=')) result.repo = a.slice('--repo='.length);
    else if (MERGE_FLAGS_WITH_VALUE.has(a)) k++;
    else if (a.startsWith('-')) continue;
    else if (result.target === null) result.target = a;
  }
  return result;
}

/** Analyse un segment `git push …` ; null si le segment n'en est pas un. */
export function parsePush(segment) {
  const w = words(segment);
  let i = w.findIndex((x) => /(^|[\\/])git(\.exe)?$/.test(x));
  if (i < 0) return null;
  let dir = null;
  let k = i + 1;
  while (k < w.length && w[k] !== 'push') {
    if (w[k] === '-C') dir = w[++k] ?? null;
    else if (w[k] === '-c') k++;
    else if (!w[k].startsWith('-')) return null; // autre sous-commande git
    k++;
  }
  if (w[k] !== 'push') return null;
  const result = { dir, positionals: [], all: false };
  for (const a of w.slice(k + 1)) {
    if (a === '--all' || a === '--mirror' || a === '--branches') result.all = true;
    else if (a.startsWith('-')) continue;
    else result.positionals.push(a);
  }
  return result;
}

/** Branche visée par une refspec (`main`, `+main`, `HEAD:refs/heads/main`, `:main`…). */
export function refspecTarget(refspec) {
  const spec = refspec.replace(/^\+/, '');
  const target = spec.includes(':') ? spec.slice(spec.indexOf(':') + 1) : spec;
  return target.replace(/^refs\/heads\//, '');
}

function run(cmd, args, cwd) {
  const r = spawnSync(cmd, args, { cwd, encoding: 'utf8', windowsHide: true, timeout: 60_000 });
  return { status: r.status, stdout: r.stdout ?? '', stderr: r.stderr ?? '', error: r.error };
}

function currentBranch(cwd) {
  const r = run('git', ['branch', '--show-current'], cwd);
  return r.status === 0 ? r.stdout.trim() : null;
}

/** Raison de refuser la commande, ou null pour la laisser passer. */
export function check(command, cwd, deps = { run, currentBranch }) {
  if (!/merge|push/.test(command)) return null;

  for (const seg of segments(command)) {
    if (/\bgh(\.exe)?\s+api\b/.test(seg) && /pulls\/\d+\/merge\b/.test(seg)) {
      return 'Fusion par « gh api …/merge » refusée : utiliser « gh pr merge <n> --squash » une fois la CI verte.';
    }

    const merge = parseMerge(seg);
    if (merge) {
      if (merge.admin) {
        return '« gh pr merge --admin » est interdit (CLAUDE.md, section 9) : attendre que la CI soit verte.';
      }
      if (merge.disableAuto) continue;
      const reason = ciNotGreen(merge, cwd, deps.run);
      if (reason) return reason;
      continue;
    }

    const push = parsePush(seg);
    if (push) {
      if (push.all) return '« git push --all / --mirror » refusé : pousser uniquement sa branche, par son nom.';
      const refspecs = push.positionals.slice(1);
      const where = push.dir ?? cwd;
      if (refspecs.length === 0) {
        if (deps.currentBranch(where) === 'main') {
          return 'Push depuis main refusé : on ne pousse jamais sur main, seulement sa branche dédiée (git push -u origin <branche>).';
        }
        continue;
      }
      for (const spec of refspecs) {
        let target = refspecTarget(spec);
        if (target === 'HEAD') target = deps.currentBranch(where);
        if (target === 'main') {
          return `Push vers main refusé (« ${spec} ») : passer par une PR depuis sa branche dédiée.`;
        }
      }
    }
  }
  return null;
}

function ciNotGreen(merge, cwd, runner) {
  const args = ['pr', 'checks'];
  if (merge.target) args.push(merge.target);
  if (merge.repo) args.push('-R', merge.repo);
  args.push('--json', 'name,bucket,state');
  const label = merge.target ? `PR ${merge.target}` : 'PR de la branche courante';

  const r = runner('gh', args, cwd);
  if (r.error) return `Fusion refusée : impossible de lancer gh pour vérifier la CI de la ${label} (${r.error.message}).`;
  let checks;
  try {
    checks = JSON.parse(r.stdout);
  } catch {
    const detail = (r.stderr || r.stdout).trim().split('\n')[0] || `code ${r.status}`;
    return `Fusion refusée : CI de la ${label} illisible (${detail}). Attendre que la CI soit enregistrée puis réessayer.`;
  }
  if (!Array.isArray(checks) || checks.length === 0) {
    return `Fusion refusée : aucun contrôle CI rapporté pour la ${label}. Attendre la CI (gh run list --branch <branche>, puis gh run watch <id> --exit-status).`;
  }

  const missing = REQUIRED_CHECKS.filter((name) => !checks.some((c) => c.name === name));
  const notGreen = checks.filter((c) => !PASSING_BUCKETS.has(c.bucket));
  if (missing.length === 0 && notGreen.length === 0) return null;

  const parts = [];
  if (notGreen.length) parts.push(`non verts : ${notGreen.map((c) => `${c.name} (${c.bucket})`).join(', ')}`);
  if (missing.length) parts.push(`absents : ${missing.join(', ')}`);
  return `Fusion refusée, CI de la ${label} pas encore verte — ${parts.join(' ; ')}. Attendre la fin de la CI (gh pr checks <n> --watch) puis réessayer.`;
}

async function main() {
  const chunks = [];
  for await (const c of process.stdin) chunks.push(c);
  let input;
  try {
    input = JSON.parse(Buffer.concat(chunks).toString('utf8'));
  } catch {
    return; // entrée inattendue : ne rien bloquer
  }
  const command = input?.tool_input?.command;
  if (typeof command !== 'string') return;

  let reason;
  try {
    reason = check(command, input.cwd || process.cwd());
  } catch (e) {
    reason = /merge/.test(command) ? `Fusion refusée : vérification de la CI en échec (${e.message}).` : null;
  }
  if (!reason) return;
  process.stdout.write(JSON.stringify({
    hookSpecificOutput: {
      hookEventName: 'PreToolUse',
      permissionDecision: 'deny',
      permissionDecisionReason: reason,
    },
  }));
}

// Lancé comme hook (et non importé par les tests).
if (/garde-fusion\.mjs$/.test(process.argv[1] ?? '')) await main();
