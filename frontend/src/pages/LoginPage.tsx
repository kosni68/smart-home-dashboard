import { Home, KeyRound, ShieldCheck } from 'lucide-react';
import { useState, type FormEvent } from 'react';
import { Navigate, useLocation, useNavigate } from 'react-router';
import { ApiError, errorMessage } from '@/api/client';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Field, FormError, Input } from '@/components/ui/form';
import { useAuth } from '@/hooks/useAuth';

export function LoginPage() {
  const { login, loginTotp, user, me } = useAuth();
  const navigate = useNavigate();
  const location = useLocation();
  const from = (location.state as { from?: string } | null)?.from ?? '/';
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [challenge, setChallenge] = useState<string | null>(null);
  const [code, setCode] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  if (user) return <Navigate to={from} replace />;

  const run = async (action: () => Promise<void>) => {
    setError(null);
    setSubmitting(true);
    try {
      await action();
    } catch (err) {
      setError(err instanceof ApiError && err.fields.length ? err.fields[0]!.message : errorMessage(err));
      // Défi expiré ou trop d'essais : retour au mot de passe.
      if (err instanceof ApiError && (err.code === 'conflict' || err.code === 'too_many_requests')) {
        setChallenge(null);
        setCode('');
      }
    } finally {
      setSubmitting(false);
    }
  };

  const submitPassword = (e: FormEvent) => {
    e.preventDefault();
    void run(async () => {
      const result = await login(username.trim(), password);
      if (result.challenge) {
        setChallenge(result.challenge);
        setPassword('');
      } else {
        navigate(from, { replace: true });
      }
    });
  };

  const submitCode = (e: FormEvent) => {
    e.preventDefault();
    void run(async () => {
      await loginTotp(challenge!, code.trim());
      navigate(from, { replace: true });
    });
  };

  return (
    <div className="grid min-h-dvh place-items-center p-4">
      <Card className="w-full max-w-sm p-6">
        <div className="mb-6 flex items-center gap-3">
          <span className="grid size-10 place-items-center rounded-xl bg-accent text-on-accent">
            <Home className="size-5" aria-hidden />
          </span>
          <div>
            <h1 className="text-lg font-semibold text-ink">Maison connectée</h1>
            <p className="text-sm text-ink-2">{challenge ? 'Double authentification' : 'Connexion au tableau de bord'}</p>
          </div>
        </div>
        {me?.setup_required && (
          <div className="mb-4 rounded-lg border border-warning/50 bg-warning-soft p-3 text-sm text-ink">
            Aucun compte n'existe encore. Définissez <code>ADMIN_USERNAME</code> et <code>ADMIN_INITIAL_PASSWORD</code> dans le fichier
            <code> .env</code>, puis redémarrez le backend.
          </div>
        )}
        {challenge ? (
          <form onSubmit={submitCode} className="flex flex-col gap-4" noValidate>
            <Field label="Code de l'application" hint="6 chiffres affichés par votre application d'authentification, ou un code de secours">
              {(p) => <Input {...p} autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} required autoFocus />}
            </Field>
            <FormError message={error} />
            <Button type="submit" variant="primary" loading={submitting} disabled={!code.trim()}>
              <ShieldCheck className="size-4" aria-hidden />
              Valider
            </Button>
            <Button
              variant="ghost"
              onClick={() => {
                setChallenge(null);
                setCode('');
                setError(null);
              }}
            >
              Retour
            </Button>
          </form>
        ) : (
          <form onSubmit={submitPassword} className="flex flex-col gap-4" noValidate>
            <Field label="Identifiant">
              {(p) => <Input {...p} autoComplete="username" value={username} onChange={(e) => setUsername(e.target.value)} required autoFocus />}
            </Field>
            <Field label="Mot de passe">
              {(p) => <Input {...p} type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} required />}
            </Field>
            <FormError message={error} />
            <Button type="submit" variant="primary" loading={submitting} disabled={!username || !password}>
              <KeyRound className="size-4" aria-hidden />
              Se connecter
            </Button>
          </form>
        )}
        {me?.anonymous_read && !challenge && (
          <Button variant="ghost" className="mt-3 w-full" onClick={() => navigate('/')}>
            Consulter sans se connecter (lecture seule)
          </Button>
        )}
        {me?.version && <p className="mt-6 text-center text-xs text-muted">Version {me.version}</p>}
      </Card>
    </div>
  );
}
