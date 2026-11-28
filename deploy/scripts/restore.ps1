# Restauration d'une sauvegarde (Windows / PowerShell). Remplace la base actuelle.
# Usage : .\deploy\scripts\restore.ps1 -File backups\smarthome-AAAA-MM-JJ_HHMMSS.dump [-Yes]
#   -Yes : sans demande de confirmation.
# Les vidéos des favoris copiées par le service « backup » (dossiers videos et
# videos-retirees à côté du fichier) sont remises en place ; le backend efface
# ensuite celles que la base restaurée ne connaît pas.
param([Parameter(Mandatory = $true)][string]$File, [switch]$Yes)
Set-Location (Join-Path $PSScriptRoot "..\..")
if (-not (Test-Path $File)) { throw "Fichier introuvable : $File" }
$dir = Split-Path -Parent (Resolve-Path $File).Path
if (-not $Yes) {
    $answer = Read-Host "La base actuelle va être remplacée par $File. Continuer ? [o/N]"
    if ($answer -ne "o") { Write-Output "Annulé."; exit 0 }
}

function Invoke-Step([scriptblock]$Step, [string]$Message) {
    & $Step 2>$null | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "$Message (code $LASTEXITCODE)" }
}

# Sauvegarde automatique arrêtée aussi : une sauvegarde de la base en cours de
# restauration remplacerait une bonne sauvegarde dans la rotation.
Invoke-Step { docker compose stop backup backend } "arrêt du backend impossible"
try {
    Invoke-Step { docker compose cp $File postgres:/tmp/restore.dump } "copie de la sauvegarde impossible"
    Invoke-Step { docker compose exec -T postgres sh -c 'pg_restore -U "$POSTGRES_USER" -d "$POSTGRES_DB" --clean --if-exists --no-owner /tmp/restore.dump; status=$?; rm -f /tmp/restore.dump; exit $status' } "pg_restore a échoué"

    $videos = @(foreach ($sub in 'videos', 'videos-retirees') {
        Get-ChildItem -LiteralPath (Join-Path $dir $sub) -Filter *.mp4 -File -ErrorAction SilentlyContinue
    })
    if ($videos.Count -gt 0) {
        # Volume des vidéos monté depuis le conteneur du backend (arrêté) ; même
        # image que le service « backup ».
        $backend = (docker compose ps -aq backend) | Select-Object -First 1
        $script = Join-Path (Get-Location) "deploy\backup\sauvegarde-auto.sh"
        $output = docker run --rm --volumes-from $backend -v "$($dir):/backups:ro" -v "$($script):/sauvegarde-auto.sh:ro" --entrypoint sh postgres:17-alpine /sauvegarde-auto.sh restaurer-videos 2>$null
        if ($LASTEXITCODE -ne 0) { throw "vidéos des favoris non restaurées (code $LASTEXITCODE)" }
        Write-Output $output
    }
} finally {
    docker compose start backend 2>$null | Out-Null
    docker compose start backup 2>$null | Out-Null
}
Write-Output "Restauration terminée. APP_SECRET_KEY doit être celle utilisée lors de la sauvegarde pour relire les secrets chiffrés."
