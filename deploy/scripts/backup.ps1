# Sauvegarde de la base PostgreSQL (Windows / PowerShell), puis suppression
# des sauvegardes les plus anciennes.
# Usage : .\deploy\scripts\backup.ps1 [-Destination backups] [-Keep 14]
#   -Keep : nombre de sauvegardes conservées (0 = toutes) ; défaut : $env:BACKUP_KEEP, sinon 14.
param(
    [string]$Destination = "backups",
    [int]$Keep = $(if ($env:BACKUP_KEEP) { [int]$env:BACKUP_KEEP } else { 14 })
)
if ($Keep -lt 0) { throw "Nombre de sauvegardes à conserver invalide : $Keep" }
Set-Location (Join-Path $PSScriptRoot "..\..")
New-Item -ItemType Directory -Force $Destination | Out-Null
$file = Join-Path $Destination ("smarthome-{0}.dump" -f (Get-Date -Format "yyyy-MM-dd_HHmmss"))
# Fichier temporaire : une sauvegarde interrompue n'est jamais prise pour une
# sauvegarde valide, ni comptée dans la rotation.
$partial = "$file.partial"

# Les outils docker écrivent leur progression sur stderr : on contrôle les codes de sortie.
function Invoke-Step([scriptblock]$Step, [string]$Message) {
    & $Step 2>$null | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "$Message (code $LASTEXITCODE)" }
}

# Copie binaire via un fichier temporaire du conteneur (évite toute conversion d'encodage).
Invoke-Step { docker compose exec -T postgres sh -c 'pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB" --format=custom -f /tmp/backup.dump' } "pg_dump a échoué"
try {
    Invoke-Step { docker compose cp postgres:/tmp/backup.dump $partial } "copie de la sauvegarde impossible"
    if (-not (Test-Path $partial) -or (Get-Item $partial).Length -eq 0) { throw "Sauvegarde vide : abandon." }
    Move-Item -LiteralPath $partial -Destination $file
} finally {
    docker compose exec -T postgres rm -f /tmp/backup.dump 2>$null | Out-Null
    if (Test-Path $partial) { Remove-Item -LiteralPath $partial -Force }
}
Write-Output ("Sauvegarde créée : {0} ({1:N0} Ko)" -f $file, ((Get-Item $file).Length / 1KB))
Write-Output "Ce fichier contient l'historique domestique et des secrets chiffrés : conservez-le en lieu sûr."

# Rotation, après une sauvegarde réussie uniquement : seuls les fichiers créés
# par ce script sont concernés (noms horodatés, du plus récent au plus ancien).
if ($Keep -gt 0) {
    Get-ChildItem -LiteralPath $Destination -File |
        Where-Object { $_.Name -match '^smarthome-\d{4}-\d{2}-\d{2}_\d{6}\.dump$' } |
        Sort-Object Name -Descending |
        Select-Object -Skip $Keep |
        ForEach-Object {
            Remove-Item -LiteralPath $_.FullName -Force
            Write-Output "Ancienne sauvegarde supprimée : $($_.FullName)"
        }
}
