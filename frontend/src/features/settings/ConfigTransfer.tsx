import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { AlertTriangle, Download, FileJson, Upload } from 'lucide-react';
import { useRef, useState } from 'react';
import { ApiError, errorMessage } from '@/api/client';
import { api } from '@/api/endpoints';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { ConfirmDialog } from '@/components/ui/dialog';
import { Field, FormError, Input } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { useToast } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import { formatDateTime } from '@/lib/format';
import type { ConfigFile, ConfigImportReport, ConfigImportRequest, ConfigSection, ImportMode } from '@/types/api';

export const CONFIG_FORMAT = 'smart-home-dashboard/config';
const MIN_PASSPHRASE = 10;
/** Noms supprimés affichés avant « et N autres ». */
const MAX_NAMES = 8;
const PREVIEW_KEY = 'config-import-preview';

/** Sections du fichier, dans l'ordre d'application. */
export const sectionLabels: Record<ConfigSection, string> = {
  settings: 'Paramètres',
  rooms: 'Pièces',
  devices: 'Équipements et topics MQTT',
  cameras: 'Caméras',
  alert_rules: "Règles d'alerte",
  automations: 'Scénarios',
  floor_plans: 'Plans de la maison',
  discovery_ignored: 'Capteurs écartés de la découverte',
};

const settingsLabels: Record<string, string> = {
  general: 'Général',
  weather: 'Météo',
  retention: 'Rétention',
  cameras: 'Caméras',
  mqtt: 'MQTT',
  security: 'Sécurité',
  notifications: 'Notifications',
  automation: 'Scénarios',
  energy: 'Énergie',
  comfort: 'Confort',
  matter: 'Commande vocale',
  babyphone: 'Babyphone',
};

/** Nom du fichier exporté (heure locale) : smarthome-config-AAAA-MM-JJ_HHMMSS.json. */
export function exportFileName(date = new Date()): string {
  const pad = (n: number) => String(n).padStart(2, '0');
  const day = `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
  return `smarthome-config-${day}_${pad(date.getHours())}${pad(date.getMinutes())}${pad(date.getSeconds())}.json`;
}

/** Contenu d'un fichier choisi ; erreur lisible si ce n'est pas une configuration exportée. */
export function parseConfigFile(text: string): ConfigFile {
  let data: unknown;
  try {
    data = JSON.parse(text);
  } catch {
    throw new Error('Fichier illisible : un fichier JSON est attendu.');
  }
  if (!data || typeof data !== 'object' || Array.isArray(data) || (data as { format?: unknown }).format !== CONFIG_FORMAT) {
    throw new Error("Ce fichier n'est pas une configuration exportée par le tableau de bord.");
  }
  return data as ConfigFile;
}

/** Sections présentes dans le fichier. */
export function fileSections(file: ConfigFile): ConfigSection[] {
  return (Object.keys(sectionLabels) as ConfigSection[]).filter((s) => file[s] !== undefined && file[s] !== null);
}

function readText(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ''));
    reader.onerror = () => reject(new Error('Lecture du fichier impossible.'));
    reader.readAsText(file);
  });
}

function download(file: ConfigFile) {
  const url = URL.createObjectURL(new Blob([JSON.stringify(file, null, 2)], { type: 'application/json' }));
  const link = document.createElement('a');
  link.href = url;
  link.download = exportFileName();
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}

export function ConfigTransfer() {
  return (
    <div className="flex flex-col gap-4">
      <ExportCard />
      <ImportCard />
    </div>
  );
}

function ExportCard() {
  const { push } = useToast();
  const [withSecrets, setWithSecrets] = useState(false);
  const [passphrase, setPassphrase] = useState('');
  const [confirmation, setConfirmation] = useState('');
  const tooShort = withSecrets && passphrase.length < MIN_PASSPHRASE;
  const mismatch = withSecrets && confirmation !== passphrase;
  const exporter = useMutation({
    mutationFn: () => api.exportConfig(withSecrets ? passphrase : undefined),
    onSuccess: (file) => {
      download(file);
      push({
        tone: 'success',
        title: 'Configuration exportée',
        message: withSecrets ? 'Mots de passe inclus, chiffrés par votre phrase de passe.' : 'Fichier sans mots de passe.',
      });
      setPassphrase('');
      setConfirmation('');
    },
  });

  return (
    <Card>
      <CardHeader
        icon={<Download className="size-4" />}
        title="Exporter la configuration"
        description="Fichier JSON : paramètres, pièces, équipements et topics MQTT, caméras, règles d'alerte, scénarios, plans de la maison (images comprises) et capteurs écartés de la découverte. Ni comptes, ni historique : utilisez les scripts de sauvegarde pour la base complète."
      />
      <CardBody className="flex flex-col gap-4">
        <Switch
          checked={withSecrets}
          onCheckedChange={setWithSecrets}
          label="Inclure les mots de passe"
          description="Mot de passe MQTT, jeton des notifications push et identifiants des caméras saisis dans l'interface, chiffrés par une phrase de passe. Sans eux, ils seront à saisir de nouveau après un import sur une autre installation."
        />
        {withSecrets && (
          <div className="grid gap-4 sm:grid-cols-2">
            <Field
              label="Phrase de passe"
              hint={`${MIN_PASSPHRASE} caractères au moins. Elle n'est enregistrée nulle part et sera demandée à l'import.`}
              error={passphrase && tooShort ? `${MIN_PASSPHRASE} caractères au moins` : undefined}
            >
              {(p) => <Input {...p} type="password" autoComplete="new-password" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} />}
            </Field>
            <Field label="Confirmation de la phrase de passe" error={confirmation && mismatch ? 'Les deux saisies diffèrent' : undefined}>
              {(p) => <Input {...p} type="password" autoComplete="new-password" value={confirmation} onChange={(e) => setConfirmation(e.target.value)} />}
            </Field>
          </div>
        )}
        <FormError message={exporter.error ? errorMessage(exporter.error) : null} />
        <div>
          <Button variant="primary" loading={exporter.isPending} disabled={tooShort || mismatch} onClick={() => exporter.mutate()}>
            <Download className="size-4" />
            Exporter
          </Button>
        </div>
      </CardBody>
    </Card>
  );
}

interface Loaded {
  /** Distingue deux chargements successifs du même fichier (aperçu). */
  id: number;
  name: string;
  file: ConfigFile;
}

function ImportCard() {
  const qc = useQueryClient();
  const { push } = useToast();
  const inputRef = useRef<HTMLInputElement>(null);
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const [readError, setReadError] = useState<string | null>(null);
  const [mode, setMode] = useState<ImportMode>('replace');
  const [excluded, setExcluded] = useState<ConfigSection[]>([]);
  const [passphraseDraft, setPassphraseDraft] = useState('');
  const [passphrase, setPassphrase] = useState('');
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [done, setDone] = useState<ConfigImportReport | null>(null);

  const available = loaded ? fileSections(loaded.file) : [];
  const selected = available.filter((s) => !excluded.includes(s));
  const hasSecrets = loaded?.file.secrets !== undefined && loaded?.file.secrets !== null;
  const request = (dry_run: boolean): ConfigImportRequest => ({
    file: loaded?.file ?? { format: CONFIG_FORMAT, version: 1 },
    mode,
    sections: selected,
    passphrase: passphrase || undefined,
    dry_run,
  });

  const preview = useQuery({
    queryKey: [PREVIEW_KEY, loaded?.id, mode, selected.join(','), passphrase],
    queryFn: () => api.importConfig(request(true)),
    enabled: !!loaded && selected.length > 0,
    retry: false,
    staleTime: Infinity,
    gcTime: 0,
  });
  const importer = useMutation({
    mutationFn: () => api.importConfig(request(false)),
    onSuccess: (report) => {
      setConfirmOpen(false);
      setLoaded(null);
      setDone(report);
      // Tout est à relire, sauf l'aperçu : il ne correspond plus à rien.
      qc.removeQueries({ queryKey: [PREVIEW_KEY] });
      void qc.invalidateQueries({ predicate: (q) => q.queryKey[0] !== PREVIEW_KEY });
      push({ tone: 'success', title: 'Configuration importée', message: report.warnings.length > 0 ? `${report.warnings.length} point(s) à vérifier.` : undefined });
    },
    onError: () => setConfirmOpen(false),
  });

  const onFile = async (f: File | undefined) => {
    setReadError(null);
    setDone(null);
    importer.reset();
    if (inputRef.current) inputRef.current.value = '';
    if (!f) return;
    try {
      const file = parseConfigFile(await readText(f));
      setLoaded({ id: Date.now(), name: f.name, file });
      setExcluded([]);
      setPassphrase('');
      setPassphraseDraft('');
    } catch (e) {
      setLoaded(null);
      setReadError(e instanceof Error ? e.message : 'Fichier illisible.');
    }
  };

  const report = preview.data;
  const passphraseError = preview.error instanceof ApiError ? preview.error.fieldMessage('passphrase') : undefined;
  const deleted = report ? Object.values(report.sections).reduce((n, s) => n + (s?.deleted ?? 0), 0) : 0;
  const deletedDevices = report?.sections.devices?.deleted ?? 0;

  return (
    <Card>
      <CardHeader
        icon={<Upload className="size-4" />}
        title="Importer une configuration"
        description="Restaure un fichier exporté depuis cette installation ou une autre. Un aperçu détaille l'effet de l'import avant toute modification ; exportez d'abord la configuration actuelle pour pouvoir revenir en arrière."
      />
      <CardBody className="flex flex-col gap-5">
        <div className="flex flex-wrap items-center gap-3">
          <input ref={inputRef} type="file" accept=".json,application/json" className="sr-only" aria-label="Fichier de configuration" onChange={(e) => void onFile(e.target.files?.[0])} />
          <Button onClick={() => inputRef.current?.click()}>
            <FileJson className="size-4" />
            Choisir un fichier…
          </Button>
          {loaded && (
            <span className="text-sm text-ink-2">
              {loaded.name}
              {loaded.file.exported_at && <> · exporté le {formatDateTime(loaded.file.exported_at)}</>}
              {loaded.file.app_version && <> · version {loaded.file.app_version}</>}
            </span>
          )}
        </div>
        <FormError message={readError} />

        {done && <DoneSummary report={done} />}

        {loaded && (
          <>
            <fieldset className="flex flex-col gap-2">
              <legend className="mb-1 text-sm font-medium text-ink">Mode</legend>
              {(
                [
                  ['replace', 'Remplacer', "Chaque section importée remplace la configuration actuelle : les éléments absents du fichier sont supprimés (les équipements, avec leur historique)."],
                  ['merge', 'Fusionner', 'Ajoute les éléments du fichier et met à jour ceux qui existent déjà, sans rien supprimer.'],
                ] as const
              ).map(([value, label, description]) => (
                <label key={value} className="flex items-start gap-2 text-sm">
                  <input type="radio" name="import-mode" className="mt-0.5 size-4 accent-accent" checked={mode === value} onChange={() => setMode(value)} />
                  <span>
                    <span className="text-ink">{label}</span>
                    <span className="block text-xs text-muted">{description}</span>
                  </span>
                </label>
              ))}
            </fieldset>

            <fieldset className="flex flex-col gap-2">
              <legend className="mb-1 text-sm font-medium text-ink">Sections à importer</legend>
              {available.length === 0 && <p className="text-sm text-muted">Le fichier ne contient aucune section.</p>}
              {available.map((s) => (
                <label key={s} className="flex items-center gap-2 text-sm text-ink">
                  <input
                    type="checkbox"
                    className="size-4 accent-accent"
                    checked={!excluded.includes(s)}
                    onChange={(e) => setExcluded(e.target.checked ? excluded.filter((x) => x !== s) : [...excluded, s])}
                  />
                  {sectionLabels[s]}
                </label>
              ))}
              <p className="text-xs text-muted">Les sections non cochées restent inchangées.</p>
            </fieldset>

            {hasSecrets && (
              <div className="flex flex-col gap-2">
                <form
                  className="flex flex-wrap items-end gap-2"
                  onSubmit={(e) => {
                    e.preventDefault();
                    setPassphrase(passphraseDraft);
                  }}
                >
                  <Field
                    label="Phrase de passe des mots de passe"
                    hint="Le fichier contient des mots de passe chiffrés. Sans phrase de passe, ils ne sont pas importés et ceux enregistrés sont conservés."
                    error={passphraseError}
                    className="min-w-60 flex-1"
                  >
                    {(p) => <Input {...p} type="password" autoComplete="off" value={passphraseDraft} onChange={(e) => setPassphraseDraft(e.target.value)} />}
                  </Field>
                  <Button type="submit" disabled={!passphraseDraft || passphraseDraft === passphrase}>
                    Déverrouiller
                  </Button>
                </form>
                {report?.secrets === 'unlocked' && (
                  <p>
                    <Badge tone="good">Mots de passe déchiffrés : ils seront importés</Badge>
                  </p>
                )}
              </div>
            )}

            {selected.length > 0 && preview.isFetching && <p className="text-sm text-muted">Vérification du fichier…</p>}
            {preview.error && !passphraseError && <ImportErrors error={preview.error} />}
            {report && !preview.isFetching && (
              <Preview report={report} sections={selected} />
            )}
            <FormError message={importer.error && !(importer.error instanceof ApiError && importer.error.fields.length > 0) ? errorMessage(importer.error) : null} />
            {importer.error instanceof ApiError && importer.error.fields.length > 0 && <ImportErrors error={importer.error} />}

            <div className="flex flex-wrap gap-2">
              <Button variant={deleted > 0 ? 'danger' : 'primary'} disabled={!report || preview.isFetching || selected.length === 0} onClick={() => setConfirmOpen(true)}>
                <Upload className="size-4" />
                Importer
              </Button>
              <Button variant="ghost" onClick={() => setLoaded(null)}>
                Annuler
              </Button>
            </div>
          </>
        )}

        <ConfirmDialog
          open={confirmOpen}
          onOpenChange={setConfirmOpen}
          title="Importer cette configuration ?"
          description={
            deleted > 0
              ? `${deleted} élément(s) seront supprimés${deletedDevices > 0 ? `, dont ${deletedDevices} équipement(s) avec leur historique de mesures` : ''}. La configuration est modifiée immédiatement.`
              : 'La configuration est modifiée immédiatement.'
          }
          confirmLabel="Importer"
          danger={deleted > 0}
          loading={importer.isPending}
          onConfirm={() => importer.mutate()}
        />
      </CardBody>
    </Card>
  );
}

function SectionCounts({ report }: { report: { created: number; updated: number; deleted: number } }) {
  return (
    <span className="flex flex-wrap gap-1.5">
      {report.created > 0 && <Badge tone="good">{report.created} ajouté(s)</Badge>}
      {report.updated > 0 && <Badge>{report.updated} mis à jour</Badge>}
      {report.deleted > 0 && <Badge tone="critical">{report.deleted} supprimé(s)</Badge>}
      {report.created + report.updated + report.deleted === 0 && <Badge>aucun élément</Badge>}
    </span>
  );
}

function Preview({ report, sections }: { report: ConfigImportReport; sections: ConfigSection[] }) {
  return (
    <div className="flex flex-col gap-3">
      <h3 className="text-sm font-medium text-ink">Effet de l'import</h3>
      <ul className="divide-y divide-line rounded-lg border border-line">
        {sections.map((s) => {
          const r = report.sections[s];
          const names = r?.deleted_names ?? [];
          return (
            <li key={s} className="flex flex-col gap-1 px-3 py-2 text-sm">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-ink">{sectionLabels[s]}</span>
                {s === 'settings' ? (
                  <Badge>{report.settings_sections.length} rubrique(s) remplacée(s)</Badge>
                ) : (
                  r && <SectionCounts report={r} />
                )}
              </div>
              {s === 'settings' && report.settings_sections.length > 0 && (
                <span className="text-xs text-muted">{report.settings_sections.map((x) => settingsLabels[x] ?? x).join(', ')}</span>
              )}
              {names.length > 0 && (
                <span className={cn('text-xs', s === 'devices' ? 'text-critical' : 'text-muted')}>
                  {s === 'devices' ? 'Supprimés avec leur historique : ' : 'Supprimés : '}
                  {names.slice(0, MAX_NAMES).join(', ')}
                  {names.length > MAX_NAMES && ` et ${names.length - MAX_NAMES} autre(s)`}
                </span>
              )}
            </li>
          );
        })}
      </ul>
      <Warnings warnings={report.warnings} />
    </div>
  );
}

function Warnings({ warnings }: { warnings: string[] }) {
  if (warnings.length === 0) return null;
  return (
    <ul className="flex flex-col gap-1.5 rounded-lg border border-warning/40 bg-warning-soft px-3 py-2 text-sm text-ink" aria-label="Points à vérifier">
      {warnings.map((w) => (
        <li key={w} className="flex items-start gap-2">
          <AlertTriangle className="mt-0.5 size-4 shrink-0 text-warning" />
          {w}
        </li>
      ))}
    </ul>
  );
}

function ImportErrors({ error }: { error: unknown }) {
  if (!(error instanceof ApiError) || error.fields.length === 0) return <FormError message={errorMessage(error)} />;
  return (
    <div role="alert" className="rounded-lg border border-critical/40 bg-critical-soft px-3 py-2 text-sm text-ink">
      <p className="font-medium">Le fichier ne peut pas être importé :</p>
      <ul className="mt-1 list-disc pl-5">
        {error.fields.map((f) => (
          <li key={`${f.field}-${f.message}`}>
            {f.message} <span className="text-xs text-muted">({f.field})</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

function DoneSummary({ report }: { report: ConfigImportReport }) {
  const sections = (Object.keys(sectionLabels) as ConfigSection[]).filter((s) => report.sections[s] || (s === 'settings' && report.settings_sections.length > 0));
  return (
    <div className="flex flex-col gap-2" role="status">
      <p className="text-sm text-ink">
        <Badge tone="good">Import terminé</Badge> {sections.map((s) => sectionLabels[s]).join(', ')}
        {report.secrets === 'unlocked' && ' · mots de passe importés'}
      </p>
      <Warnings warnings={report.warnings} />
    </div>
  );
}
