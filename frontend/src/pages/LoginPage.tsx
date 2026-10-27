import { Home, KeyRound } from 'lucide-react';
import { useState, type FormEvent } from 'react';
import { Navigate, useLocation, useNavigate } from 'react-router';
import { errorMessage } from '@/api/client';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Field, FormError, Input } from '@/components/ui/form';
import { useAuth } from '@/hooks/useAuth';

export function LoginPage() {
  const { login, user, me } = useAuth();
  const navigate = useNavigate();
  const location = useLocation();
  const from = (location.state as { from?: string } | null)?.from ?? '/';
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  if (user) return <Navigate to={from} replace />;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    setSubmitting(true);
    try {
      await login(username.trim(), password);
      navigate(from, { replace: true });
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="grid min-h-dvh place-items-center bg-page p-4">
      <Card className="w-full max-w-sm p-6">
        <div className="mb-6 flex items-center gap-3">
          <span className="grid size-10 place-items-center rounded-xl bg-accent text-white">
            <Home className="size-5" aria-hidden />
          </span>
          <div>
            <h1 className="text-lg font-semibold text-ink">Maison connectée</h1>
            <p className="text-sm text-ink-2">Connexion au tableau de bord</p>
          </div>
        </div>
        {me?.setup_required && (
          <div className="mb-4 rounded-lg border border-warning/50 bg-warning-soft p-3 text-sm text-ink">
            Aucun compte n'existe encore. Définissez <code>ADMIN_USERNAME</code> et <code>ADMIN_INITIAL_PASSWORD</code> dans le fichier
            <code> .env</code>, puis redémarrez le backend.
          </div>
        )}
        <form onSubmit={submit} className="flex flex-col gap-4" noValidate>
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
        {me?.anonymous_read && (
          <Button variant="ghost" className="mt-3 w-full" onClick={() => navigate('/')}>
            Consulter sans se connecter (lecture seule)
          </Button>
        )}
        {me?.version && <p className="mt-6 text-center text-xs text-muted">Version {me.version}</p>}
      </Card>
    </div>
  );
}
