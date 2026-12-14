# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
#Requires -RunAsAdministrator
# Comprobaciones del instalador único (ADR-023) antes de la aceptación del agente. SOLO para la VM desechable de CI:
# instala y desinstala en %ProgramFiles% y %ProgramData%. Termina con Atenea INSTALADO, sin arrancar, para el smoke.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$OlderInstaller,
    # Instalador 0.1.45 publicado (run.ps1 lo descarga y comprueba): punto de partida de la migración de ADR-042.
    [Parameter(Mandatory)][string]$Release0145
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Solo se permite la VM desechable de GitHub Actions.' }
$bin = Join-Path $env:ProgramFiles 'Atenea One'
$data = Join-Path $env:ProgramData 'Atenea One'
$oldBin = Join-Path $env:ProgramFiles 'Atenea'
$oldData = Join-Path $env:ProgramData 'Atenea'
$key = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\AteneaOne'
$appExe = Join-Path $bin 'atenea-one-desktop.exe'
$shortcut = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\Atenea One.lnk'

function Invoke-Setup([string]$Path, [string[]]$Arguments) {
    # `_?=` hace que el desinstalador espere en lugar de copiarse a %TEMP% y volver al instante.
    $p = Start-Process -FilePath $Path -ArgumentList $Arguments -Wait -PassThru
    $log = Join-Path $env:TEMP 'atenea-one-installer.log'
    if ($p.ExitCode -ne 0 -and (Test-Path $log)) { Write-Host "Salida $($p.ExitCode) de $Path; registro:"; Write-Host ((Get-Content $log) -join "`n"); Remove-Item $log }
    return $p.ExitCode
}
function Assert-True($Condition, [string]$Message) { if (-not $Condition) { throw "FALLO: $Message" } }
function Install([string]$Path) { Invoke-Setup $Path @('/S') }
function Uninstall([string[]]$Extra) { Invoke-Setup (Join-Path $bin 'uninstall.exe') (@('/S') + $Extra + @("_?=$bin")) }

Assert-True (-not (Test-Path $bin) -and -not (Test-Path $data) -and -not (Test-Path $oldBin) -and -not (Test-Path $oldData) -and -not (Get-Service AteneaAgent -ErrorAction SilentlyContinue)) 'el runner no está limpio'

# ---- ADR-042: actualizar desde la 0.1.45 publicada, con la heredada y dos redes (A en marcha, B detenida) ----
function Test-Junction([string]$Path, [string]$Target) {
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    return ($null -ne $item) -and [bool]($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -and (@($item.Target)[0] -eq $Target)
}
function Invoke-Native([string]$Exe) {
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try { $out = & $Exe @args 2>&1 | Out-String; $code = $LASTEXITCODE } finally { $ErrorActionPreference = $previous }
    if ($code) { throw "$Exe $args salió con ${code}: $out" }
    return $out
}
function Wait-Pipe([string]$Cli, [string]$Pipe) {
    $deadline = (Get-Date).AddSeconds(120)
    while ((Get-Date) -lt $deadline) {
        try { Invoke-Native $Cli status --socket $Pipe | Out-Null; return $true } catch { Start-Sleep -Milliseconds 300 }
    }
    return $false
}
Assert-True ((Install $Release0145) -eq 0) 'instalación de la 0.1.45'
$cli0145 = Join-Path $oldBin 'atenea.exe'
$rootKey = Join-Path $env:RUNNER_TEMP 'migracion-root.key'
$anchor = (Invoke-Native $cli0145 root-init --out $rootKey).Trim()
$migrated = @(
    @{ Id = '00000000-0000-4000-8000-0000cccc3333'; Short = 'cccc3333'; Port = 51897 },
    @{ Id = '00000000-0000-4000-8000-0000dddd4444'; Short = 'dddd4444'; Port = 51898 })
foreach ($n in $migrated) {
    $device = Join-Path $oldData "networks\$($n.Id)\device"
    New-Item -ItemType Directory -Force -Path $device, (Join-Path $oldData 'public') | Out-Null
    $deviceId = [regex]::Match((Invoke-Native $cli0145 device-init --dir $device), 'device_id=([0-9a-f]+)').Groups[1].Value
    $n.DeviceId = $deviceId
    $slash = $device.Replace('\', '/')
    # Como las escribía la 0.1.45: rutas con barras y tuberías `atenea-<id8>-*`.
    $text = "interface = `"atn_$($n.Short)`"`nlisten = `"127.0.0.1:$($n.Port)`"`nipc_socket = '\\.\pipe\atenea-$($n.Short)-control'`nstatus_socket = '\\.\pipe\atenea-$($n.Short)-status'`nstatus_gid = 545`nnoise_key_file = `"$slash/noise.key`"`nidentity_key_file = `"$slash/identity.key`"`nconfig_file = `"$slash/config.bin`"`nstate_dir = `"$slash/state`"`nnetwork_id = `"$($n.Id.Replace('-', ''))`"`ndevice_id = `"$deviceId`"`ntrust_anchor = `"$anchor`"`n"
    $config = Join-Path $device 'agent.toml'
    [IO.File]::WriteAllText($config, $text, [Text.UTF8Encoding]::new($false))
    icacls $config /inheritance:r /grant:r '*S-1-5-18:F' '*S-1-5-32-544:F' | Out-Null
    $index = @{ network_id = $n.Id; name = "migrada-$($n.Short)"; server = 'control.example.test'; url = 'https://control.example.test'; root_anchor_fingerprint = 'f'; device_id = $deviceId; device_fingerprint = 'p'; interface = "atn_$($n.Short)"; listen_port = $n.Port; created = 1; join_status = 'aprobada' } | ConvertTo-Json
    [IO.File]::WriteAllText((Join-Path $oldData "public\$($n.Id).json"), $index, [Text.UTF8Encoding]::new($false))
    Invoke-Native $cli0145 network up $n.Short | Out-Null
}
Invoke-Native $cli0145 network down $migrated[1].Short | Out-Null
$a = Get-CimInstance Win32_Service -Filter "Name='AteneaNetwork-$($migrated[0].Short)'"
Assert-True ($null -ne $a -and $a.State -eq 'Running') "0.1.45: la red A no está en marcha ($($a | Out-String))"
# La heredada, registrada como la dejaban las instalaciones anteriores (parada).
New-Service -Name AteneaAgent -DisplayName 'Atenea Client' -StartupType Manual -BinaryPathName ('"{0}" run --service --config "{1}"' -f (Join-Path $oldBin 'atenea-agent.exe'), (Join-Path $oldData 'agent.toml')) | Out-Null

function Assert-Migrated([string]$When) {
    Assert-True ((Test-Junction $oldBin $bin) -and (Test-Junction $oldData $data)) "${When}: faltan las uniones de las carpetas anteriores"
    Assert-True (@(Get-Service 'AteneaNetwork-*' -ErrorAction SilentlyContinue).Count -eq 0) "${When}: quedan servicios AteneaNetwork-*"
    $cli = Join-Path $bin 'atenea-one.exe'
    foreach ($n in $migrated) {
        $s = Get-CimInstance Win32_Service -Filter "Name='AteneaOneNetwork-$($n.Short)'"
        $config = Join-Path $data "networks\$($n.Id)\device\agent.toml"
        Assert-True ($null -ne $s -and $s.PathName -ieq "`"$bin\atenea-one-agent.exe`" run --service --config `"$config`"") "${When}: servicio de $($n.Short): $($s | Out-String)"
        $text = [IO.File]::ReadAllText($config)
        Assert-True ($text -match 'ProgramData/Atenea One/' -and $text -match "atenea-one-$($n.Short)-status" -and $text -notmatch "pipe\\atenea-$($n.Short)") "${When}: agent.toml de $($n.Short): $text"
        Assert-True ($text -match $n.DeviceId) "${When}: cambió la identidad de $($n.Short)"
    }
    $a = Get-CimInstance Win32_Service -Filter "Name='AteneaOneNetwork-$($migrated[0].Short)'"
    $b = Get-CimInstance Win32_Service -Filter "Name='AteneaOneNetwork-$($migrated[1].Short)'"
    Assert-True ($a.State -eq 'Running' -and $a.StartMode -eq 'Manual' -and $b.State -eq 'Stopped' -and $b.StartMode -eq 'Disabled') "${When}: A $($a.State)/$($a.StartMode), B $($b.State)/$($b.StartMode)"
    $trigger = & "$env:SystemRoot/System32/sc.exe" qtriggerinfo $a.Name | Out-String
    Assert-True ($trigger -match '4f27f2de-14e2-430b-a549-7cd48cbc8245') "${When}: A sin el disparador de primera IP: $trigger"
    Assert-True (Wait-Pipe $cli "\\.\pipe\atenea-one-$($migrated[0].Short)-status") "${When}: A no responde por su tubería nueva"
    $legacyPath = (Get-CimInstance Win32_Service -Filter "Name='AteneaAgent'").PathName
    Assert-True ($legacyPath -ieq ('"{0}" run --service --config "{1}"' -f (Join-Path $bin 'atenea-one-agent.exe'), (Join-Path $data 'agent.toml'))) "${When}: AteneaAgent: $legacyPath"
}
Assert-True ((Install $Installer) -eq 0) 'actualización desde la 0.1.45'
Assert-Migrated 'tras actualizar'
Assert-True (-not (Test-Path (Join-Path $bin 'atenea-agent.exe'))) 'quedó atenea-agent.exe'
Assert-True ((Install $Installer) -eq 0) 'segunda instalación tras migrar'
Assert-Migrated 'tras repetir'
# Desinstalar con /PURGE /FORCE limpia los dos nombres: servicios, uniones y datos.
Assert-True ((Uninstall @('/PURGE', '/FORCE')) -eq 0) 'desinstalación tras migrar'
Remove-Item (Join-Path $bin 'uninstall.exe') -ErrorAction SilentlyContinue
Remove-Item $bin -Recurse -Force -ErrorAction SilentlyContinue
Assert-True (@(Get-Service 'AteneaNetwork-*', 'AteneaOneNetwork-*', 'AteneaAgent' -ErrorAction SilentlyContinue).Count -eq 0) 'la desinstalación dejó servicios'
Assert-True (-not (Test-Path $oldBin) -and -not (Test-Path $oldData) -and -not (Test-Path $data)) 'la desinstalación dejó uniones o datos'
Write-Output 'MIGRACION DESDE 0.1.45: OK'

# Negativo: una carpeta que este instalador no creó (instalación antigua con install.ps1) no se adopta.
New-Item -ItemType Directory -Path $bin | Out-Null
Assert-True ((Install $Installer) -eq 2) 'debía rechazar una instalación previa no gestionada'
Assert-True (-not (Get-Service AteneaAgent -ErrorAction SilentlyContinue)) 'no debía registrar el servicio al rechazar'
Remove-Item $bin -Recurse -Force

Assert-True ((Install $Installer) -eq 0) 'instalación limpia'
# DLL oficial sin modificar: firma Authenticode válida y licencia junto a ella.
$dll = Join-Path $bin 'wintun.dll'
$signature = Get-AuthenticodeSignature -FilePath $dll
Assert-True ($signature.Status -eq 'Valid') "firma de wintun.dll: $($signature.Status)"
Write-Output "wintun.dll SHA-256 $((Get-FileHash -Algorithm SHA256 $dll).Hash)"
foreach ($f in 'atenea-one.exe', 'atenea-one-agent.exe', 'atenea.exe', 'atenea-one-desktop.exe', 'atenea-desktop.exe', 'WINTUN-LICENSE.txt', 'BUILD-INFO.json', 'uninstall.exe') {
    Assert-True (Test-Path (Join-Path $bin $f)) "falta $f"
}
# Solo SYSTEM y Administradores controlan los datos (el SDDL de ADR-017/023).
$sddl = (Get-Acl -LiteralPath $data).GetSecurityDescriptorSddlForm('Owner,Group,Access')
Assert-True ($sddl -match '^O:BAG:BAD:P(AI)?\(A;OICI;FA;;;SY\)\(A;OICI;FA;;;BA\)$') "DACL de ProgramData: $sddl"
# El instalador ya no registra ningún servicio (ADR-017 §9) y los usuarios pueden ejecutar la CLI, no sustituirla.
Assert-True (-not (Get-Service AteneaAgent -ErrorAction SilentlyContinue)) 'el instalador registró AteneaAgent'
Assert-True (-not (Get-Service 'AteneaOneNetwork-*', 'AteneaNetwork-*' -ErrorAction SilentlyContinue)) 'el instalador registró un servicio de red'
Assert-True ((Get-Acl -LiteralPath $bin).Sddl -match 'D:P.*\(A;[^)]*;;;BU\)') "DACL de Archivos de programa: $((Get-Acl -LiteralPath $bin).Sddl)"
# La aplicación: ejecutable en la carpeta protegida, acceso directo para todos los usuarios y el mismo inventario.
Assert-True (Test-Path $shortcut) 'falta el acceso directo del menú Inicio'
$link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
Assert-True ($link.TargetPath -eq $appExe -and $link.Arguments -eq '--open') "acceso directo: $($link.TargetPath) $($link.Arguments)"
$appHash = (Get-FileHash -Algorithm SHA256 $appExe).Hash
Assert-True ((Get-ItemProperty $key).DisplayIcon -eq $appExe) 'la entrada de desinstalación no apunta al icono de la aplicación'
Assert-True ((& (Join-Path $bin 'atenea-one.exe') network legacy --json) -match '"present":false') '`network legacy` veía una instalación heredada que no existe'
# Una instalación anterior (que sí registraba AteneaAgent) se respeta en las actualizaciones: se simula registrándolo.
& "$PSScriptRoot/register-legacy.ps1"
$service = Get-CimInstance Win32_Service -Filter "Name='AteneaAgent'"
Assert-True ($service.StartName -eq 'LocalSystem' -and $service.StartMode -eq 'Manual' -and $service.State -eq 'Stopped') "servicio: $($service.StartName)/$($service.StartMode)/$($service.State)"
$failure = & "$env:SystemRoot/System32/sc.exe" qfailure AteneaAgent | Out-String
Assert-True ($failure -match '5000' -and $failure -match '15000' -and $failure -match '60000') "recuperación SCM: $failure"
Assert-True ((Get-ItemProperty $key).DisplayVersion -ne $null) 'falta la entrada de desinstalación'

# `atenea-one network` (ADR-017): sin redes, `list` lo dice; con un índice público, lo lista como detenida (sin servicio);
# el servicio AteneaAgent instalado cuenta como instalación heredada.
$cli = Join-Path $bin 'atenea-one.exe'
Assert-True ((& $cli network list) -match 'No hay redes unidas') '`network list` sin redes'
$public = Join-Path $data 'public'
$netId = '00000000-0000-4000-8000-00001111aaaa'
New-Item -ItemType Directory -Force -Path $public | Out-Null
$index = @{ network_id = $netId; name = 'prueba'; server = 'control.example.test'; url = 'https://control.example.test'; root_anchor_fingerprint = 'f'; device_id = 'd'; device_fingerprint = 'p'; interface = 'atn_1111aaaa'; listen_port = 51820; created = 1; join_status = 'aprobada' } | ConvertTo-Json
# Sin BOM: el lector JSON del CLI no lo admite y Set-Content -Encoding utf8 lo escribe en PowerShell 5.1.
[IO.File]::WriteAllText((Join-Path $public "$netId.json"), $index, [Text.UTF8Encoding]::new($false))
$listed = @(& $cli network list --json | ConvertFrom-Json)
$first = @($listed)[0]
Assert-True ($first.name -eq 'prueba' -and $first.state -eq 'detenida' -and $first.backend -eq 'scm') "`network list --json`: $($first | ConvertTo-Json -Compress)"
Remove-Item $public -Recurse -Force
Assert-True ((& $cli network legacy --json) -match '"present":true') '`network legacy` no vio el servicio AteneaAgent'

# Una versión anterior no sustituye a la instalada.
$before = (Get-ItemProperty $key).DisplayVersion
Assert-True ((Install $OlderInstaller) -eq 2) 'debía rechazar el retroceso de versión'
Assert-True ((Get-ItemProperty $key).DisplayVersion -eq $before) 'el rechazo cambió la versión'

# Actualización en el sitio: conserva datos y deja el servicio como estaba (parado). Con la aplicación en marcha
# (un ejecutable en uso no se sustituye) la cierra y deja la copia nueva; la simula un `ping` renombrado.
$marker = Join-Path $data 'conservar.txt'
Set-Content -LiteralPath $marker -Value 'x'
Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\PING.EXE') -Destination $appExe -Force
$fake = Start-Process -FilePath $appExe -ArgumentList '-n', '120', '127.0.0.1' -PassThru -WindowStyle Hidden
Assert-True ((Install $Installer) -eq 0) 'actualización en el sitio con la aplicación en marcha'
$closed = $fake.WaitForExit(5000)
if (-not $closed) { Stop-Process -Id $fake.Id -Force }  # no dejar un ejecutable en uso que impida la limpieza
Assert-True $closed 'la actualización no cerró la aplicación en marcha'
Assert-True ((Get-FileHash -Algorithm SHA256 $appExe).Hash -eq $appHash) 'la actualización no dejó la aplicación nueva'
Assert-True (Test-Path $marker) 'la actualización borró datos'
Assert-True ((Get-Service AteneaAgent).Status -eq 'Stopped') 'la actualización arrancó un servicio parado'

# Desinstalar conserva los datos; /PURGE los borra.
Assert-True ((Uninstall @()) -eq 0) 'desinstalación'
Assert-True (-not (Test-Path $appExe) -and -not (Test-Path $shortcut)) 'la desinstalación dejó la aplicación o su acceso directo'
Remove-Item (Join-Path $bin 'uninstall.exe') -ErrorAction SilentlyContinue
Remove-Item $bin -Recurse -Force -ErrorAction SilentlyContinue
Assert-True (Test-Path $marker) 'la desinstalación borró datos sin /PURGE'
Assert-True (-not (Get-Service AteneaAgent -ErrorAction SilentlyContinue)) 'el servicio sigue registrado'
Assert-True (-not (Test-Path $key)) 'sigue la entrada de desinstalación'
Remove-Item $marker

Assert-True ((Install $Installer) -eq 0) 'reinstalación'
Write-Output 'INSTALADOR WINDOWS: OK'
