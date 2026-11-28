// Tests du garde-fou de fusion : node --test .claude/hooks/
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { check, REQUIRED_CHECKS } from './garde-fusion.mjs';

const green = REQUIRED_CHECKS.map((name) => ({ name, bucket: 'pass', state: 'SUCCESS' }));

/** Faux gh et git : `checks` est la réponse de `gh pr checks`, `branch` la branche courante. */
function deps({ checks = green, branch = 'feat/x', stdout, status = 0 } = {}) {
  const calls = [];
  return {
    calls,
    run: (cmd, args) => {
      calls.push([cmd, ...args]);
      return { status, stdout: stdout ?? JSON.stringify(checks), stderr: '' };
    },
    currentBranch: () => branch,
  };
}

test('laisse passer les commandes sans fusion ni push, sans appeler gh', () => {
  const d = deps();
  assert.equal(check('git status && npm test', '.', d), null);
  assert.equal(check('git merge-base --is-ancestor a b', '.', d), null);
  assert.equal(d.calls.length, 0);
});

test('fusion autorisée quand tous les contrôles requis sont verts', () => {
  const d = deps();
  assert.equal(check('gh pr merge 42 --squash', '.', d), null);
  assert.deepEqual(d.calls[0], ['gh', 'pr', 'checks', '42', '--json', 'name,bucket,state']);
});

test('transmet -R et accepte --auto quand la CI est verte', () => {
  const d = deps();
  assert.equal(check('gh pr merge 42 -R kosni68/smart-home-dashboard --auto --squash', '.', d), null);
  assert.deepEqual(d.calls[0].slice(0, 6), ['gh', 'pr', 'checks', '42', '-R', 'kosni68/smart-home-dashboard']);
});

test('fusion refusée tant qu\'un contrôle est en cours ou en échec', () => {
  const pending = green.map((c) => (c.name === 'Backend Rust' ? { ...c, bucket: 'pending' } : c));
  assert.match(check('gh pr merge 42 --squash', '.', deps({ checks: pending })), /Backend Rust \(pending\)/);
  const failing = green.map((c) => (c.name === 'Pont Matter' ? { ...c, bucket: 'fail' } : c));
  assert.match(check('gh pr merge 42 --squash', '.', deps({ checks: failing })), /Pont Matter \(fail\)/);
});

test('fusion refusée si un contrôle requis n\'est pas encore apparu', () => {
  const sansDocker = green.filter((c) => c.name !== 'Images Docker');
  assert.match(check('gh pr merge 42 --squash', '.', deps({ checks: sansDocker })), /absents : Images Docker/);
});

test('un contrôle supplémentaire non vert bloque aussi', () => {
  const extra = [...green, { name: 'Analyse', bucket: 'fail', state: 'FAILURE' }];
  assert.match(check('gh pr merge 42', '.', deps({ checks: extra })), /Analyse \(fail\)/);
});

test('fusion refusée sans contrôle ou avec une réponse illisible', () => {
  assert.match(check('gh pr merge 42', '.', deps({ checks: [] })), /aucun contrôle CI/);
  assert.match(check('gh pr merge 42', '.', deps({ stdout: 'no checks reported', status: 1 })), /illisible/);
});

test('--admin et gh api …/merge toujours refusés', () => {
  const d = deps();
  assert.match(check('gh pr merge 42 --admin --squash', '.', d), /--admin/);
  assert.match(check('gh api -X PUT repos/o/r/pulls/42/merge', '.', d), /gh api/);
  assert.equal(d.calls.length, 0);
});

test('--disable-auto passe sans vérifier la CI', () => {
  const d = deps({ checks: [] });
  assert.equal(check('gh pr merge 42 --disable-auto', '.', d), null);
});

test('fusion dans une commande composée ou sous PowerShell', () => {
  const pending = green.map((c) => ({ ...c, bucket: 'pending' }));
  assert.match(check('gh pr checks 42; if ($?) { gh pr merge 42 --squash }', '.', deps({ checks: pending })), /pas encore verte/);
  assert.match(check('cd x && gh.exe pr merge 42', '.', deps({ checks: pending })), /pas encore verte/);
});

test('push vers main refusé sous toutes ses formes', () => {
  const d = deps();
  for (const cmd of [
    'git push origin main',
    'git push origin +main',
    'git push origin HEAD:main',
    'git push origin feat/x:refs/heads/main',
    'git push origin --delete main',
    'git -C ../autre push origin main',
    'git push --all origin',
    'git push --mirror',
  ]) {
    assert.ok(check(cmd, '.', d), cmd);
  }
});

test('push de sa branche autorisé, push implicite refusé depuis main', () => {
  assert.equal(check('git push -u origin feat/main-menu', '.', deps()), null);
  assert.equal(check('git push origin --delete chore/x fix/y', '.', deps()), null);
  assert.equal(check('git push', '.', deps({ branch: 'feat/x' })), null);
  assert.match(check('git push', '.', deps({ branch: 'main' })), /depuis main/);
  assert.match(check('git push origin HEAD', '.', deps({ branch: 'main' })), /vers main/);
  assert.equal(check('git push origin HEAD', '.', deps({ branch: 'feat/x' })), null);
});

test('le texte d\'un message de commit n\'est pas pris pour une commande', () => {
  assert.equal(check('git commit -m "ne jamais faire git push origin main"', '.', deps({ branch: 'main' })), null);
  assert.equal(check('echo "gh pr merge 42 --admin"', '.', deps()), null);
});
