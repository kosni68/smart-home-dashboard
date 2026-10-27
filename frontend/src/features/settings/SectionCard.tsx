import type { ReactNode } from 'react';
import { errorMessage } from '@/api/client';
import { ErrorState, LoadingState } from '@/components/states';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { FormError } from '@/components/ui/form';

export function SectionCard({
  title,
  description,
  loading,
  loadError,
  dirty,
  saving,
  error,
  onSave,
  onReset,
  children,
}: {
  title: string;
  description?: ReactNode;
  loading?: boolean;
  loadError?: unknown;
  dirty?: boolean;
  saving?: boolean;
  error?: unknown;
  onSave?: () => void;
  onReset?: () => void;
  children: ReactNode;
}) {
  return (
    <Card>
      <CardHeader title={title} description={description} />
      <CardBody>
        {loading ? (
          <LoadingState rows={2} />
        ) : loadError ? (
          <ErrorState error={loadError} />
        ) : (
          <form
            className="flex flex-col gap-4"
            onSubmit={(e) => {
              e.preventDefault();
              onSave?.();
            }}
          >
            {children}
            {error ? <FormError message={errorMessage(error)} /> : null}
            {onSave && (
              <div className="flex flex-wrap justify-end gap-2 border-t border-line pt-4">
                {onReset && (
                  <Button onClick={onReset} disabled={!dirty || saving}>
                    Annuler les modifications
                  </Button>
                )}
                <Button type="submit" variant="primary" loading={saving} disabled={!dirty}>
                  Enregistrer
                </Button>
              </div>
            )}
          </form>
        )}
      </CardBody>
    </Card>
  );
}
