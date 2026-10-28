import { useQuery, useQueryClient } from '@tanstack/react-query';
import { createContext, useCallback, useContext, useMemo, type ReactNode } from 'react';
import { api, keys } from '@/api/endpoints';
import type { AuthUser, MeResponse } from '@/types/api';

interface AuthContextValue {
  me: MeResponse | undefined;
  user: AuthUser | null;
  isAdmin: boolean;
  /** Consultation possible (connecté ou mode kiosque). */
  canView: boolean;
  loading: boolean;
  error: unknown;
  /** Renvoie le défi de double authentification si un code est attendu. */
  login: (username: string, password: string) => Promise<{ challenge?: string }>;
  loginTotp: (challenge: string, code: string) => Promise<void>;
  logout: () => Promise<void>;
}

const AuthContext = createContext<AuthContextValue | null>(null);

export function AuthProvider({ children }: { children: ReactNode }) {
  const qc = useQueryClient();
  const meQuery = useQuery({ queryKey: keys.me, queryFn: api.me, staleTime: 60_000, retry: 1 });

  const signedIn = useCallback(
    async (me: MeResponse) => {
      qc.setQueryData(keys.me, me);
      await qc.invalidateQueries({ predicate: (q) => q.queryKey[0] !== 'me' });
    },
    [qc],
  );

  const login = useCallback(
    async (username: string, password: string) => {
      const me = await api.login(username, password);
      if (me.totp_challenge) return { challenge: me.totp_challenge };
      await signedIn(me);
      return {};
    },
    [signedIn],
  );

  const loginTotp = useCallback(async (challenge: string, code: string) => signedIn(await api.loginTotp(challenge, code)), [signedIn]);

  const logout = useCallback(async () => {
    try {
      await api.logout();
    } finally {
      qc.removeQueries({ predicate: (q) => q.queryKey[0] !== 'me' });
      await qc.invalidateQueries({ queryKey: keys.me });
    }
  }, [qc]);

  const value = useMemo<AuthContextValue>(() => {
    const me = meQuery.data;
    const user = me?.user ?? null;
    return {
      me,
      user,
      isAdmin: user?.role === 'admin',
      canView: Boolean(user) || Boolean(me?.anonymous_read),
      loading: meQuery.isLoading,
      error: meQuery.error,
      login,
      loginTotp,
      logout,
    };
  }, [meQuery.data, meQuery.isLoading, meQuery.error, login, loginTotp, logout]);

  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}

export function useAuth(): AuthContextValue {
  const ctx = useContext(AuthContext);
  if (!ctx) throw new Error('useAuth doit être utilisé dans <AuthProvider>');
  return ctx;
}
