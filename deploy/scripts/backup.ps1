# Sauvegarde de la base PostgreSQL (Windows / PowerShell).
# Usage : .\deploy\scripts\backup.ps1 [-Destination backups]
param([string]$Destination = "backups")
Set-Location (Join-Path $PSScriptRoot "..\..")
New-Item -ItemType Directory -Force $Destination | Out-Null
$file = Join-Path $Destination ("smarthome-{0}.dump" -f (Get-Date -Format "yyyy-MM-dd_HHmmss"))

# Les outils docker écrivent leur progression sur stderr : on contrôle les codes de sortie.
function Invoke-Step([scriptblock]$Step, [string]$Message) {
    & $Step 2>$null | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "$Message (code $LASTEXITCODE)" }
}

# Copie binaire via un fichier temporaire du conteneur (évite toute conversion d'encodage).
Invoke-Step { docker compose exec -T postgres sh -c 'pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB" --format=custom -f /tmp/backup.dump' } "pg_dump a échoué"
try {
    Invoke-Step { docker compose cp postgres:/tmp/backup.dump $file } "copie de la sauvegarde impossible"
} finally {
    docker compose exec -T postgres rm -f /tmp/backup.dump 2>$null | Out-Null
}
Write-Output ("Sauvegarde créée : {0} ({1:N0} Ko)" -f $file, ((Get-Item $file).Length / 1KB))
Write-Output "Ce fichier contient l'historique domestique et des secrets chiffrés : conservez-le en lieu sûr."
