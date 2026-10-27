# Restauration d'une sauvegarde (Windows / PowerShell). Remplace la base actuelle.
# Usage : .\deploy\scripts\restore.ps1 -File backups\smarthome-AAAA-MM-JJ_HHMMSS.dump
param([Parameter(Mandatory = $true)][string]$File)
Set-Location (Join-Path $PSScriptRoot "..\..")
if (-not (Test-Path $File)) { throw "Fichier introuvable : $File" }
$answer = Read-Host "La base actuelle va être remplacée par $File. Continuer ? [o/N]"
if ($answer -ne "o") { Write-Output "Annulé."; exit 0 }

function Invoke-Step([scriptblock]$Step, [string]$Message) {
    & $Step 2>$null | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "$Message (code $LASTEXITCODE)" }
}

Invoke-Step { docker compose stop backend } "arrêt du backend impossible"
try {
    Invoke-Step { docker compose cp $File postgres:/tmp/restore.dump } "copie de la sauvegarde impossible"
    Invoke-Step { docker compose exec -T postgres sh -c 'pg_restore -U "$POSTGRES_USER" -d "$POSTGRES_DB" --clean --if-exists --no-owner /tmp/restore.dump; status=$?; rm -f /tmp/restore.dump; exit $status' } "pg_restore a échoué"
} finally {
    docker compose start backend 2>$null | Out-Null
}
Write-Output "Restauration terminée. APP_SECRET_KEY doit être celle utilisée lors de la sauvegarde pour relire les secrets chiffrés."
