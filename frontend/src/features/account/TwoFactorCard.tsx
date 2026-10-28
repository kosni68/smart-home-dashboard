import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Download, ShieldCheck, ShieldOff } from 'lucide-react';
import { useState } from 'react';
import { ApiError } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { ErrorState, LoadingState } from '@/components/states';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { Field, FormError, Input } from '@/components/ui/form';
import { useToast } from '@/hooks/useToast';
import type { TotpSetup } from '@/types/api';

/** Image affichable d'un document SVG (QR code). */
export function svgDataUri(svg: string): string {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

/** Secret base32 par groupes de 4, plus lisible à recopier. */
export function groupSecret(secret: string): string {
  return secret.replace(/(.{4})/g, '$1 ').trim();
}

function fieldError(error: unknown, field: string): string | undefined {
  return error instanceof ApiError ? error.fieldMessage(field) : undefined;
}

function generalError(error: unknown): string | null {
  return error instanceof ApiError && error.fields.length === 0 ? error.message : null;
}

/** Codes de secours affichés une seule fois, à conserver. */
function RecoveryCodes({ codes, onDone }: { codes: string[]; onDone: () => void }) {
  const [saved, setSaved] = useState(false);
  const download = () => {
    const text = `Codes de secours — Maison connectée\nChaque code ne fonctionne qu'une fois.\n\n${codes.join('\n')}\n`;
    const url = URL.createObjectURL(new Blob([text], { type: 'text/plain;charset=utf-8' }));
    const a = Object.assign(document.createElement('a'), { href: url, download: 'codes-de-secours-maison-connectee.txt' });
    a.click();
    URL.revokeObjectURL(url);
  };
  return (
    <div className="flex flex-col gap-3">
      <p className="rounded-lg bg-warning-soft p-3 text-sm text-ink">
        Conservez ces codes en lieu sûr (gestionnaire de mots de passe, papier) : ils permettent de vous connecter si vous perdez votre téléphone. Ils ne seront plus
        affichés.
      </p>
      <ul className="grid grid-cols-2 gap-2 font-mono text-sm text-ink" aria-label="Codes de secours">
        {codes.map((c) => (
          <li key={c} className="rounded-md bg-surface-2 px-2 py-1 text-center">
            {c}
          </li>
        ))}
      </ul>
      <div className="flex flex-wrap gap-2">
        <Button
          size="sm"
          onClick={() => {
            download();
            setSaved(true);
          }}
        >
          <Download className="size-4" aria-hidden /> Télécharger
        </Button>
        <label className="inline-flex items-center gap-2 text-sm text-ink">
          <input type="checkbox" className="size-4 accent-accent" checked={saved} onChange={(e) => setSaved(e.target.checked)} />
          J'ai conservé ces codes
        </label>
        <Button size="sm" variant="primary" className="ml-auto" disabled={!saved} onClick={onDone}>
          Terminer
        </Button>
      </div>
    </div>
  );
}

/** Activation, codes de secours et désactivation de la double authentification du compte. */
export function TwoFactorCard() {
  const qc = useQueryClient();
  const { push } = useToast();
  const status = useQuery({ queryKey: keys.totp, queryFn: api.totpStatus });
  const [step, setStep] = useState<'idle' | 'password' | 'scan' | 'codes' | 'disable' | 'regenerate'>('idle');
  const [password, setPassword] = useState('');
  const [code, setCode] = useState('');
  const [setup, setSetup] = useState<TotpSetup | null>(null);
  const [codes, setCodes] = useState<string[]>([]);
  const reset = (next: typeof step = 'idle') => {
    setStep(next);
    setPassword('');
    setCode('');
  };
  const refresh = () => void qc.invalidateQueries({ queryKey: keys.totp });

  const begin = useMutation({
    mutationFn: () => api.totpSetup(password),
    onSuccess: (s) => {
      setSetup(s);
      reset('scan');
    },
  });
  const enable = useMutation({
    mutationFn: () => api.totpEnable(code.trim()),
    onSuccess: (r) => {
      setCodes(r.recovery_codes);
      setSetup(null);
      reset('codes');
      refresh();
      push({ title: 'Double authentification activée', message: 'Vos autres sessions ont été déconnectées.', tone: 'success' });
    },
  });
  const regenerate = useMutation({
    mutationFn: () => api.totpRecoveryCodes(code.trim()),
    onSuccess: (r) => {
      setCodes(r.recovery_codes);
      reset('codes');
      refresh();
    },
  });
  const disable = useMutation({
    mutationFn: () => api.totpDisable(password, code.trim()),
    onSuccess: () => {
      reset();
      refresh();
      push({ title: 'Double authentification désactivée', tone: 'warning' });
    },
  });

  const s = status.data;
  return (
    <Card>
      <CardHeader
        title="Double authentification"
        description="Après le mot de passe, un code à 6 chiffres de votre application d'authentification (Aegis, Google Authenticator, 2FAS, Bitwarden…) est demandé."
        icon={<ShieldCheck className="size-4" aria-hidden />}
        actions={s && <Badge tone={s.enabled ? 'good' : 'neutral'}>{s.enabled ? 'Activée' : 'Désactivée'}</Badge>}
      />
      <CardBody className="flex max-w-xl flex-col gap-3">
        {status.isLoading && <LoadingState rows={1} />}
        {status.isError && <ErrorState error={status.error} onRetry={() => void status.refetch()} />}

        {step === 'codes' && <RecoveryCodes codes={codes} onDone={() => reset()} />}

        {s && !s.enabled && step === 'idle' && (
          <div>
            <Button variant="primary" onClick={() => setStep('password')}>
              <ShieldCheck className="size-4" aria-hidden /> Activer
            </Button>
          </div>
        )}

        {step === 'password' && (
          <form className="flex flex-col gap-3" onSubmit={(e) => (e.preventDefault(), begin.mutate())}>
            <Field label="Mot de passe actuel" error={fieldError(begin.error, 'password')}>
              {(p) => <Input {...p} type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} autoFocus />}
            </Field>
            <FormError message={generalError(begin.error)} />
            <div className="flex gap-2">
              <Button onClick={() => reset()}>Annuler</Button>
              <Button type="submit" variant="primary" loading={begin.isPending} disabled={!password}>
                Continuer
              </Button>
            </div>
          </form>
        )}

        {step === 'scan' && setup && (
          <form className="flex flex-col gap-3" onSubmit={(e) => (e.preventDefault(), enable.mutate())}>
            <p className="text-sm text-ink-2">1. Scannez ce QR code avec votre application d'authentification :</p>
            <img src={svgDataUri(setup.qr_svg)} alt="QR code de configuration de l'application d'authentification" className="size-52 rounded-lg bg-white p-2" />
            <p className="text-xs text-ink-2">
              Ou saisissez la clé : <code className="font-mono text-ink select-all">{groupSecret(setup.secret)}</code>
            </p>
            <Field label="2. Code affiché par l'application" error={fieldError(enable.error, 'code')}>
              {(p) => <Input {...p} inputMode="numeric" autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} autoFocus />}
            </Field>
            <FormError message={generalError(enable.error)} />
            <div className="flex gap-2">
              <Button
                onClick={() => {
                  setSetup(null);
                  reset();
                }}
              >
                Annuler
              </Button>
              <Button type="submit" variant="primary" loading={enable.isPending} disabled={code.trim().length < 6}>
                Activer
              </Button>
            </div>
          </form>
        )}

        {s?.enabled && step === 'idle' && (
          <>
            <p className={s.recovery_codes_left <= 2 ? 'text-sm text-warning' : 'text-sm text-ink-2'}>{s.recovery_codes_left} code(s) de secours inutilisé(s).</p>
            <div className="flex flex-wrap gap-2">
              <Button onClick={() => setStep('regenerate')}>Nouveaux codes de secours</Button>
              <Button variant="ghost" onClick={() => setStep('disable')}>
                <ShieldOff className="size-4" aria-hidden /> Désactiver
              </Button>
            </div>
          </>
        )}

        {step === 'regenerate' && (
          <form className="flex flex-col gap-3" onSubmit={(e) => (e.preventDefault(), regenerate.mutate())}>
            <Field label="Code de l'application" hint="Les codes de secours actuels seront invalidés." error={fieldError(regenerate.error, 'code')}>
              {(p) => <Input {...p} inputMode="numeric" autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} autoFocus />}
            </Field>
            <div className="flex gap-2">
              <Button onClick={() => reset()}>Annuler</Button>
              <Button type="submit" variant="primary" loading={regenerate.isPending} disabled={code.trim().length < 6}>
                Générer
              </Button>
            </div>
          </form>
        )}

        {step === 'disable' && (
          <form className="flex flex-col gap-3" onSubmit={(e) => (e.preventDefault(), disable.mutate())}>
            <Field label="Mot de passe actuel" error={fieldError(disable.error, 'password')}>
              {(p) => <Input {...p} type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} autoFocus />}
            </Field>
            <Field label="Code de l'application ou code de secours" error={fieldError(disable.error, 'code')}>
              {(p) => <Input {...p} autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} />}
            </Field>
            <div className="flex gap-2">
              <Button onClick={() => reset()}>Annuler</Button>
              <Button type="submit" variant="danger" loading={disable.isPending} disabled={!password || !code.trim()}>
                Désactiver
              </Button>
            </div>
          </form>
        )}
      </CardBody>
    </Card>
  );
}
