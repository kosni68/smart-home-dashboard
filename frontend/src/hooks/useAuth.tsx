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
  login: (username: string, password: string) => Promise<void>;
  logout: () => Promise<void>;
}

const AuthContext = createContext<AuthContextValue | null>(null);

export function AuthProvider({ children }: { children: ReactNode }) {
  const qc = useQueryClient();
  const meQuery = useQuery({ queryKey: keys.me, queryFn: api.me, staleTime: 60_000, retry: 1 });

  const login = useCallback(
    async (username: string, password: string) => {
      const me = await api.login(username, password);
      qc.setQueryData(keys.me, me);
      await qc.invalidateQueries({ predicate: (q) => q.queryKey[0] !== 'me' });
    },
    [qc],
  );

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
      logout,
    };
  }, [meQuery.data, meQuery.isLoading, meQuery.error, login, logout]);

  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}

export function useAuth(): AuthContextValue {
  const ctx = useContext(AuthContext);
  if (!ctx) throw new Error('useAuth doit être utilisé dans <AuthProvider>');
  return ctx;
}
