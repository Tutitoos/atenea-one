# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
#Requires -RunAsAdministrator
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Solo se permite la VM desechable de GitHub Actions.' }
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$installer = (Get-ChildItem (Join-Path $repo 'target/windows-installer/atenea-one-*-windows-amd64.exe')).FullName
$older = (Get-ChildItem (Join-Path $repo 'target/windows-installer-older/atenea-one-*-windows-amd64.exe')).FullName
$stage = Join-Path $env:ProgramFiles 'Atenea One'
# ADR-042: el salto directo desde la 0.1.45 se comprueba contra su instalador publicado. La actualización parte de la versión
# de transición N, por etiqueta (ATENEA_ONE_WINDOWS_TRANSITION_REF, v0.1.46 por defecto) hasta que esté publicada.
$transitionRef = if ($env:ATENEA_ONE_WINDOWS_TRANSITION_REF) { $env:ATENEA_ONE_WINDOWS_TRANSITION_REF } else { 'v0.1.46' }
$windowsPS = Join-Path $env:SystemRoot 'System32/WindowsPowerShell/v1.0/powershell.exe'
$failure = $null
$cleanupFailures = @()
function Invoke-Bounded([string]$Command, [int]$Seconds) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $windowsPS
    $info.UseShellExecute = $false
    $info.Arguments = '-NoProfile -NonInteractive -OutputFormat Text -EncodedCommand ' + [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes("`$ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[Text.UTF8Encoding]::new(`$false); `$ErrorActionPreference='Stop'; " + $Command))
    $info.EnvironmentVariables['PSModulePath'] = Join-Path $env:SystemRoot 'System32/WindowsPowerShell/v1.0/Modules'
    $info.EnvironmentVariables.Remove('PSHOME')
    $info.EnvironmentVariables.Remove('POWERSHELL_DISTRIBUTION_CHANNEL')
    $process = [Diagnostics.Process]::Start($info)
    try {
        if (-not $process.WaitForExit(($Seconds - 5) * 1000)) {
            # Mata el árbol, incluidos auxiliares Python bloqueados en ctypes o pipes.
            $killer = Start-Process -FilePath "$env:SystemRoot/System32/taskkill.exe" -ArgumentList @('/PID', $process.Id, '/T', '/F') -PassThru -NoNewWindow
            try {
                if (-not $killer.WaitForExit(2000)) { $killer.Kill(); $killer.WaitForExit(1000) | Out-Null }
            } finally { $killer.Dispose() }
            if (-not $process.WaitForExit(2000)) { throw "No terminó el árbol tras el watchdog: $Command" }
            throw "Watchdog de ${Seconds}s: $Command"
        }
        if ($process.ExitCode -ne 0) { throw "Salida $($process.ExitCode): $Command" }
    } finally { $process.Dispose() }
}
function Show-FinalDiagnostics {
    Write-Output "Registro del agente: $env:ProgramData/Atenea One/agent.log"
    try { Invoke-Bounded "& '$PSScriptRoot/diagnostics.ps1'" 25 }
    catch { Write-Warning "Falló la recogida de diagnóstico: $_" }
}
# Instalador publicado de una etiqueta, comprobado contra el SHA256SUMS de esa misma versión.
function Get-ReleaseInstaller([string]$Tag) {
    $version = $Tag.TrimStart('v')
    $file = "atenea-one-$version-windows-amd64.exe"
    $base = "https://github.com/Tutitoos/atenea-one/releases/download/$Tag"
    $path = Join-Path $repo "target/windows-installer-release-$version/$file"
    New-Item -ItemType Directory -Force -Path (Split-Path $path) | Out-Null
    Invoke-WebRequest -UseBasicParsing -Uri "$base/$file" -OutFile $path
    $sums = (Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS").Content
    $sums = if ($sums -is [byte[]]) { [Text.Encoding]::UTF8.GetString($sums) } else { [string]$sums }
    $want = $null
    foreach ($line in $sums -split "`n") { if ($line -match ('^([0-9a-f]{64})\s+\*?' + [regex]::Escape($file) + '\s*$')) { $want = $Matches[1] } }
    if (-not $want -or (Get-FileHash -Algorithm SHA256 $path).Hash -ne $want.ToUpperInvariant()) { throw "El instalador $Tag no coincide con su SHA256SUMS." }
    return $path
}
if ((Test-Path -LiteralPath $stage) -or (Test-Path -LiteralPath (Join-Path $env:ProgramFiles 'Atenea'))) {
    Show-FinalDiagnostics
    throw 'Atenea ya está instalado en el runner.'
}
try {
    $release0145 = Get-ReleaseInstaller 'v0.1.45'
    $transition = Get-ReleaseInstaller $transitionRef
    # Un solo plazo cubre la recogida PS5.1 real y todos los lectores, antes de instalar.
    Invoke-Bounded "& '$PSScriptRoot/json-fixtures.ps1' -Out '$repo/target/windows-json-fixtures.json'; & python -u '$PSScriptRoot/check_ps51_fixtures.py' '$repo/target/windows-json-fixtures.json'; if (`$LASTEXITCODE -ne 0) {exit `$LASTEXITCODE}" 30
    Invoke-Bounded "& '$PSScriptRoot/installer-checks.ps1' -Installer '$installer' -OlderInstaller '$older' -Transition '$transition' -Release0145 '$release0145'" 900
    Invoke-Bounded "& '$PSScriptRoot/network-checks.ps1' -Installer '$installer'" 1500
    Invoke-Bounded "& python -u '$PSScriptRoot/smoke.py'; if (`$LASTEXITCODE -ne 0) {exit `$LASTEXITCODE}" 360
} catch {
    $failure = $_
    Write-Output ($_ | Format-List * -Force | Out-String)
} finally {
    Show-FinalDiagnostics
    # El watchdog puede haber matado Python antes de su finally; SCM no es hijo suyo.
    try {
        Invoke-Bounded '$s=Get-Service AteneaAgent -ErrorAction SilentlyContinue; if ($null -eq $s) {exit 0}; if ($s.Status -ne "Stopped") {$s.Stop(); $s.WaitForStatus("Stopped", [TimeSpan]::FromSeconds(30))}' 40
    } catch {
        $cleanupFailures += $_
        Write-Warning "Fallo de parada SCM: $_"
        Show-FinalDiagnostics
        try {
            Invoke-Bounded '$s=Get-CimInstance Win32_Service -Filter "Name=''AteneaAgent''"; if ($null -ne $s -and $s.ProcessId -gt 0) {$p=Get-Process -Id $s.ProcessId -ErrorAction SilentlyContinue; if ($null -ne $p) {$p.Kill(); if (-not $p.WaitForExit(10000)) {throw "El agente no terminó"}}}' 20
        } catch { $cleanupFailures += $_; Write-Warning "Fallo de terminación del agente: $_" }
    }
    try { if (Test-Path -LiteralPath "$stage/uninstall.exe") { Invoke-Bounded "`$p = Start-Process -FilePath '$stage/uninstall.exe' -ArgumentList '/S','/PURGE','_?=$stage' -Wait -PassThru; if (`$p.ExitCode -ne 0) {exit `$p.ExitCode}; Remove-Item -LiteralPath '$stage' -Recurse -Force" 90 } }
    catch { $cleanupFailures += $_; Write-Warning "Falló la desinstalación: $_" }
    Show-FinalDiagnostics
}
if ($failure) { throw $failure }
if (@($cleanupFailures).Count -gt 0) { throw ('Falló la limpieza: ' + ($cleanupFailures -join '; ')) }
if (Get-Service AteneaAgent -ErrorAction SilentlyContinue) { throw 'Quedó registrado el servicio.' }
foreach ($name in 'Atenea One', 'Atenea') {
    if (Test-Path -LiteralPath (Join-Path $env:ProgramFiles $name)) { throw "Quedaron binarios instalados ($name)." }
    if (Test-Path -LiteralPath (Join-Path $env:ProgramData $name)) { throw "Quedaron claves, configuración o estado tras -Purge ($name)." }
}
