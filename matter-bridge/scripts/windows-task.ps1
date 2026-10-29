# Démarrage automatique du pont Matter sous Windows (poste de développement).
# Docker Desktop ne relie pas ses conteneurs au réseau local : le pont tourne
# hors Docker, lancé sans fenêtre à l'ouverture de session par une tâche
# planifiée. Il attend que le tableau de bord réponde (docker compose up -d)
# avant de se présenter aux assistants, et signale ses appareils hors ligne
# quand le tableau de bord s'arrête. Journal : matter-bridge\.matter\pont.log
# Usage (dossier matter-bridge) :
#   npm run windows:install    installe la tâche et démarre le pont
#   npm run windows:restart    relance le pont (après une mise à jour du code)
#   npm run windows:uninstall  arrête le pont et supprime la tâche
param(
    [Parameter(Mandatory)][ValidateSet("install", "restart", "uninstall")][string]$Action
)
$ErrorActionPreference = "Stop"

$TaskName = "Smart Home Dashboard - pont Matter"
$bridge = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$runner = Join-Path $PSScriptRoot "run-windows.cmd"
$main = Join-Path $bridge "dist\main.js"
$log = Join-Path $bridge ".matter\pont.log"

function Get-Task { Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue }

# Arrête la tâche, puis la boucle de relance et le pont s'ils lui survivent.
function Stop-Bridge {
    if (Get-Task) { Stop-ScheduledTask -TaskName $TaskName }
    Get-CimInstance Win32_Process -Filter "Name = 'cmd.exe' OR Name = 'node.exe'" |
        Where-Object {
            $_.CommandLine -and ($_.CommandLine.IndexOf($runner, [StringComparison]::OrdinalIgnoreCase) -ge 0 -or
                $_.CommandLine.IndexOf($main, [StringComparison]::OrdinalIgnoreCase) -ge 0)
        } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}

function Invoke-Npm([string[]]$Arguments) {
    & npm.cmd @Arguments
    if ($LASTEXITCODE -ne 0) { throw "npm $($Arguments -join ' ') a échoué (code $LASTEXITCODE)" }
}

switch ($Action) {
    "install" {
        if (-not (Test-Path (Join-Path $bridge "..\.env"))) { throw "Fichier .env du tableau de bord introuvable." }
        Push-Location $bridge
        try {
            if (-not (Test-Path "node_modules")) { Invoke-Npm @("ci") }
            Invoke-Npm @("run", "build")
        } finally {
            Pop-Location
        }
        $user = "$env:USERDOMAIN\$env:USERNAME"
        # conhost --headless : console invisible, sans fenêtre à l'ouverture de session.
        $taskAction = New-ScheduledTaskAction -Execute "$env:SystemRoot\System32\conhost.exe" `
            -Argument "--headless cmd.exe /d /c `"$runner`"" -WorkingDirectory $bridge
        $trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
        # Sans limite de durée (72 h par défaut), y compris sur batterie.
        $settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew `
            -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
        $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited
        Stop-Bridge
        Register-ScheduledTask -TaskName $TaskName -Action $taskAction -Trigger $trigger -Settings $settings `
            -Principal $principal -Description "Pont Matter du Smart Home Dashboard (commande vocale)" -Force | Out-Null
        # Un pont encore lancé à la main garde le stockage : la tâche attend son arrêt.
        $manual = Get-NetUDPEndpoint -LocalPort 5540 -ErrorAction SilentlyContinue |
            Where-Object { (Get-Process -Id $_.OwningProcess -ErrorAction SilentlyContinue).ProcessName -eq "node" }
        Start-ScheduledTask -TaskName $TaskName
        Write-Output "Tâche « $TaskName » installée : le pont démarre à chaque ouverture de session."
        Write-Output "Il se présente aux assistants dès que le tableau de bord répond (docker compose up -d)."
        Write-Output "Journal : $log"
        if ($manual) {
            Write-Output "Un pont lancé à la main (npm run start:local) tourne encore : arrêtez-le (Ctrl+C), la tâche prendra le relais sous 30 s."
        }
    }
    "restart" {
        if (-not (Get-Task)) { throw "Tâche absente : lancez d'abord npm run windows:install." }
        Stop-Bridge
        Start-ScheduledTask -TaskName $TaskName
        Write-Output "Pont relancé. Journal : $log"
    }
    "uninstall" {
        Stop-Bridge
        if (Get-Task) { Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false }
        Write-Output "Tâche « $TaskName » supprimée, pont arrêté."
    }
}
