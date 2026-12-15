# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
#Requires -RunAsAdministrator
# Comprobaciones del instalador único (ADR-023) antes de la aceptación del agente. SOLO para la VM desechable de CI:
# instala y desinstala en %ProgramFiles% y %ProgramData%. Termina con Atenea INSTALADO, sin arrancar, para el smoke.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$OlderInstaller,
    # Versión de transición (ADR-042): la actualización parte de su instalación. run.ps1 la descarga y la comprueba.
    [Parameter(Mandatory)][string]$Transition,
    # Instalador 0.1.45 publicado: esta versión debe rechazarlo sin tocar nada (ADR-042, salto directo).
    [Parameter(Mandatory)][string]$Release0145
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Solo se permite la VM desechable de GitHub Actions.' }
$bin = Join-Path $env:ProgramFiles 'Atenea One'
$data = Join-Path $env:ProgramData 'Atenea One'
# Carpetas anteriores a ADR-042: la 0.1.45 las usa como estado real; la versión de transición deja uniones en ellas.
$oldBin = Join-Path $env:ProgramFiles 'Atenea'
$oldData = Join-Path $env:ProgramData 'Atenea'
$key = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\AteneaOne'
$appExe = Join-Path $bin 'atenea-one-desktop.exe'
$shortcut = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\Atenea One.lnk'
$installerLog = Join-Path $env:TEMP 'atenea-one-installer.log'
$script:lastLog = ''
# Alias de binario de la versión de transición (ADR-042) y su original: N+1 no los instala y debe retirarlos.
$legacyAliases = @{ 'atenea.exe' = 'atenea-one.exe'; 'atenea-agent.exe' = 'atenea-one-agent.exe'; 'atenea-desktop.exe' = 'atenea-one-desktop.exe' }
# Versión del instalador a probar: build-installer.ps1 la pone en el nombre (atenea-one-<versión>-windows-amd64.exe).
$installerVersion = [regex]::Match((Split-Path -Leaf $Installer), '^atenea-one-(.+)-windows-amd64\.exe$').Groups[1].Value

# En silencio el instalador deja su motivo en este registro: UTF-16LE en NSIS Unicode (FileWrite), ANSI en otro caso.
function Read-InstallerLog {
    if (-not (Test-Path -LiteralPath $installerLog)) { return '' }
    $bytes = [IO.File]::ReadAllBytes($installerLog)
    if (($bytes.Length -ge 2 -and $bytes[0] -eq 0xFF -and $bytes[1] -eq 0xFE) -or ($bytes.Length -ge 2 -and $bytes[1] -eq 0)) { return [Text.Encoding]::Unicode.GetString($bytes) }
    return [Text.Encoding]::Default.GetString($bytes)
}
function Invoke-Setup([string]$Path, [string[]]$Arguments) {
    # `_?=` hace que el desinstalador espere en lugar de copiarse a %TEMP% y volver al instante.
    Remove-Item -LiteralPath $installerLog -ErrorAction SilentlyContinue
    $p = Start-Process -FilePath $Path -ArgumentList $Arguments -Wait -PassThru
    $script:lastLog = Read-InstallerLog
    if ($p.ExitCode -ne 0 -and $script:lastLog) { Write-Host "Salida $($p.ExitCode) de ${Path}:"; Write-Host $script:lastLog }
    Remove-Item -LiteralPath $installerLog -ErrorAction SilentlyContinue
    return $p.ExitCode
}
function Assert-True($Condition, [string]$Message) { if (-not $Condition) { throw "FALLO: $Message" } }
function Install([string]$Path) { Invoke-Setup $Path @('/S') }
function Uninstall([string[]]$Extra) { Invoke-Setup (Join-Path $bin 'uninstall.exe') (@('/S') + $Extra + @("_?=$bin")) }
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

# Tipo de una ruta: ausente, unión (la deja la versión de transición) o directorio real.
function Get-PathKind([string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    if ($null -eq $item) { 'ausente' } elseif ([bool]($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { 'union' } else { 'directorio' }
}
# Lo observable de la instalación: servicios de Atenea, carpetas (anteriores y actuales), versión y el hash de los ficheros
# de identidad que se pasen.
function Get-State([string[]]$Files = @()) {
    $entry = Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue
    [pscustomobject]@{
        Services = @(Get-CimInstance Win32_Service -Filter "Name LIKE 'Atenea%'" | Sort-Object Name | ForEach-Object { '{0} {1} {2} {3}' -f $_.Name, $_.State, $_.StartMode, $_.PathName })
        Folders = @(foreach ($dir in $oldBin, $oldData, $bin, $data) { '{0}={1}' -f $dir, (Get-PathKind $dir) })
        Files = @($Files | ForEach-Object { '{0}={1}' -f $_, (Get-FileHash -Algorithm SHA256 -LiteralPath $_).Hash })
        Version = $(if ($entry) { $entry.DisplayVersion } else { '' })
    }
}
function Assert-Same($Before, $After, [string]$What) {
    $was = (@($Before) -join "`n")
    $now = (@($After) -join "`n")
    Assert-True ($was -ceq $now) "${What}: antes [$was], ahora [$now]"
}
# Ningún rastro de Atenea en el equipo: carpetas (nuevas o anteriores), servicios y entrada de desinstalación.
function Assert-Clean([string]$When) {
    Assert-True (-not (Test-Path -LiteralPath $bin) -and -not (Test-Path -LiteralPath $data) -and -not (Test-Path -LiteralPath $oldBin) -and -not (Test-Path -LiteralPath $oldData)) "${When}: quedan carpetas"
    Assert-True (@(Get-Service 'AteneaAgent', 'AteneaNetwork-*', 'AteneaOneNetwork-*' -ErrorAction SilentlyContinue).Count -eq 0) "${When}: quedan servicios"
    Assert-True (-not (Test-Path -LiteralPath $key)) "${When}: queda la entrada de desinstalación"
}

# Dos redes como las dejaba cada versión: clave de raíz, dispositivo, agent.toml con sus rutas y tuberías, índice público y
# servicio creado por `network up`. La red A queda en marcha y la B detenida y deshabilitada.
function New-Networks([string]$Cli, [string]$DataRoot, [string]$Prefix, [string]$Service, [string]$RootKey, [object[]]$Nets) {
    $anchor = (Invoke-Native $Cli root-init --out $RootKey).Trim()
    foreach ($n in $Nets) {
        $device = Join-Path $DataRoot "networks\$($n.Id)\device"
        New-Item -ItemType Directory -Force -Path $device, (Join-Path $DataRoot 'public') | Out-Null
        $n.DeviceId = [regex]::Match((Invoke-Native $Cli device-init --dir $device), 'device_id=([0-9a-f]+)').Groups[1].Value
        $slash = $device.Replace('\', '/')
        $text = "interface = `"atn_$($n.Short)`"`nlisten = `"127.0.0.1:$($n.Port)`"`nipc_socket = '\\.\pipe\$Prefix$($n.Short)-control'`nstatus_socket = '\\.\pipe\$Prefix$($n.Short)-status'`nstatus_gid = 545`nnoise_key_file = `"$slash/noise.key`"`nidentity_key_file = `"$slash/identity.key`"`nconfig_file = `"$slash/config.bin`"`nstate_dir = `"$slash/state`"`nnetwork_id = `"$($n.Id.Replace('-', ''))`"`ndevice_id = `"$($n.DeviceId)`"`ntrust_anchor = `"$anchor`"`n"
        [IO.File]::WriteAllText((Join-Path $device 'agent.toml'), $text, [Text.UTF8Encoding]::new($false))
        icacls (Join-Path $device 'agent.toml') /inheritance:r /grant:r '*S-1-5-18:F' '*S-1-5-32-544:F' | Out-Null
        $index = @{ network_id = $n.Id; name = "prueba-$($n.Short)"; server = 'control.example.test'; url = 'https://control.example.test'; root_anchor_fingerprint = 'f'; device_id = $n.DeviceId; device_fingerprint = 'p'; interface = "atn_$($n.Short)"; listen_port = $n.Port; created = 1; join_status = 'aprobada' } | ConvertTo-Json
        [IO.File]::WriteAllText((Join-Path $DataRoot "public\$($n.Id).json"), $index, [Text.UTF8Encoding]::new($false))
        Invoke-Native $Cli network up $n.Short | Out-Null
    }
    Invoke-Native $Cli network down $Nets[1].Short | Out-Null
    $a = Get-CimInstance Win32_Service -Filter "Name='$Service$($Nets[0].Short)'"
    Assert-True ($null -ne $a -and $a.State -eq 'Running') "la red A ($Service$($Nets[0].Short)) no está en marcha"
}

# Tras actualizar desde la versión de transición: sin uniones ni alias ni servicios AteneaNetwork-*; la versión es la nueva;
# las redes siguen como estaban (A en marcha, B detenida y deshabilitada) con la misma identidad.
function Assert-Upgraded([string]$When, $Before, [string[]]$IdentityFiles, [object[]]$Nets) {
    $after = Get-State $IdentityFiles
    Assert-Same $Before.Services $after.Services "${When}: servicios"
    Assert-Same $Before.Files $after.Files "${When}: identidad"
    Assert-True ($installerVersion -and $after.Version -eq $installerVersion) "${When}: versión [$($after.Version)], se esperaba [$installerVersion]"
    Assert-True ((Get-PathKind $oldBin) -eq 'ausente' -and (Get-PathKind $oldData) -eq 'ausente') "${When}: quedan uniones de la versión de transición"
    Assert-True ((Get-PathKind $bin) -eq 'directorio' -and (Get-PathKind $data) -eq 'directorio') "${When}: faltan las carpetas nuevas"
    foreach ($file in $legacyAliases.Keys) {
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $bin $file))) "${When}: queda el alias $file"
    }
    Assert-True (@(Get-Service 'AteneaNetwork-*' -ErrorAction SilentlyContinue).Count -eq 0) "${When}: quedan servicios AteneaNetwork-*"
    $a = Get-CimInstance Win32_Service -Filter "Name='AteneaOneNetwork-$($Nets[0].Short)'"
    $b = Get-CimInstance Win32_Service -Filter "Name='AteneaOneNetwork-$($Nets[1].Short)'"
    Assert-True ($null -ne $a -and $null -ne $b -and $a.State -eq 'Running' -and $a.StartMode -eq 'Manual' -and $b.State -eq 'Stopped' -and $b.StartMode -eq 'Disabled') "${When}: A $($a.State)/$($a.StartMode), B $($b.State)/$($b.StartMode)"
    $trigger = & "$env:SystemRoot/System32/sc.exe" qtriggerinfo $a.Name | Out-String
    Assert-True ($trigger -match '4f27f2de-14e2-430b-a549-7cd48cbc8245') "${When}: A sin el disparador de primera IP: $trigger"
    Assert-True (Wait-Pipe (Join-Path $bin 'atenea-one.exe') "\\.\pipe\atenea-one-$($Nets[0].Short)-status") "${When}: A no responde por su tubería"
}

Assert-Clean 'el runner no está limpio'

# ---- ADR-042, salto directo: la 0.1.45 no se actualiza a esta versión; se rechaza sin tocar nada ----
$nets0145 = @(
    @{ Id = '00000000-0000-4000-8000-0000cccc3333'; Short = 'cccc3333'; Port = 51897 },
    @{ Id = '00000000-0000-4000-8000-0000dddd4444'; Short = 'dddd4444'; Port = 51898 })
Assert-True ((Install $Release0145) -eq 0) 'instalación de la 0.1.45'
New-Networks (Join-Path $oldBin 'atenea.exe') $oldData 'atenea-' 'AteneaNetwork-' (Join-Path $env:RUNNER_TEMP 'root-0145.key') $nets0145
# La heredada, registrada como la dejaban las instalaciones anteriores (parada).
New-Service -Name AteneaAgent -DisplayName 'Atenea Client' -StartupType Manual -BinaryPathName ('"{0}" run --service --config "{1}"' -f (Join-Path $oldBin 'atenea-agent.exe'), (Join-Path $oldData 'agent.toml')) | Out-Null
$identity0145 = @($nets0145 | ForEach-Object { Join-Path $oldData "networks\$($_.Id)\device\identity.key"; Join-Path $oldData "networks\$($_.Id)\device\noise.key" })
$before0145 = Get-State $identity0145
Assert-True ((Install $Installer) -eq 2) 'debía rechazar la instalación directa sobre la 0.1.45'
# El motivo es el del contrato (ADR-042): nombra la ruta con estado y la versión de transición.
Assert-True ($script:lastLog.Contains('Atenea One no se puede instalar directamente sobre la 0.1.45 o anterior: hay estado en ') -and $script:lastLog.Contains($oldBin) -and $script:lastLog.Contains('Instale antes la versión de transición 0.1.46 y después esta.')) "motivo del rechazo: $($script:lastLog)"
$after0145 = Get-State $identity0145
Assert-Same $before0145.Services $after0145.Services 'el rechazo cambió los servicios'
Assert-Same $before0145.Folders $after0145.Folders 'el rechazo cambió las carpetas'
Assert-Same $before0145.Files $after0145.Files 'el rechazo cambió la identidad'
Assert-Same $before0145.Version $after0145.Version 'el rechazo cambió la versión'
Assert-True (-not (Test-Path -LiteralPath $bin) -and -not (Test-Path -LiteralPath $data)) 'el rechazo dejó carpetas de la versión nueva'
# La 0.1.45 se retira con su desinstalador (con redes unidas, /FORCE) para dejar el equipo limpio.
Assert-True ((Invoke-Setup (Join-Path $oldBin 'uninstall.exe') @('/S', '/PURGE', '/FORCE', "_?=$oldBin")) -eq 0) 'desinstalación de la 0.1.45 tras el rechazo'
Remove-Item -LiteralPath $oldBin -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $oldData -Recurse -Force -ErrorAction SilentlyContinue
Assert-Clean 'tras retirar la 0.1.45'
Write-Output 'RECHAZO DESDE 0.1.45: OK'

# ---- ADR-042: actualizar desde la versión de transición, con la heredada y dos redes (A en marcha, B detenida) ----
Assert-True ((Install $Transition) -eq 0) 'instalación de la versión de transición'
$nets = @(
    @{ Id = '00000000-0000-4000-8000-0000eeee5555'; Short = 'eeee5555'; Port = 51901 },
    @{ Id = '00000000-0000-4000-8000-0000ffff6666'; Short = 'ffff6666'; Port = 51902 })
New-Networks (Join-Path $bin 'atenea-one.exe') $data 'atenea-one-' 'AteneaOneNetwork-' (Join-Path $env:RUNNER_TEMP 'root-transicion.key') $nets
$identity = @($nets | ForEach-Object { Join-Path $data "networks\$($_.Id)\device\identity.key"; Join-Path $data "networks\$($_.Id)\device\noise.key" })
# La heredada, con la línea de órdenes de la versión de transición (su nombre no cambió).
New-Service -Name AteneaAgent -DisplayName 'Atenea Client' -StartupType Manual -BinaryPathName ('"{0}" run --service --config "{1}"' -f (Join-Path $bin 'atenea-one-agent.exe'), (Join-Path $data 'agent.toml')) | Out-Null
# Lo que deja la versión de transición: uniones en las carpetas anteriores y alias de binario.
# Si la versión de transición ya las dejó, se comprueba que sean uniones; si no, se crean.
foreach ($link in @(@($oldBin, $bin), @($oldData, $data))) {
    if (Test-Path -LiteralPath $link[0]) {
        Assert-True ((Get-Item -LiteralPath $link[0] -Force).LinkType -eq 'Junction') "$($link[0]) existe y no es una unión (la dejó la versión de transición)"
    } else {
        New-Item -ItemType Junction -Path $link[0] -Target $link[1] | Out-Null
    }
}
foreach ($alias in $legacyAliases.Keys) { Copy-Item -LiteralPath (Join-Path $bin $legacyAliases[$alias]) -Destination (Join-Path $bin $alias) }
$stateBefore = Get-State $identity
Assert-True ((Install $Installer) -eq 0) 'actualización desde la versión de transición'
Assert-Upgraded 'tras actualizar' $stateBefore $identity $nets
Assert-True ((Install $Installer) -eq 0) 'segunda instalación tras actualizar'
Assert-Upgraded 'tras repetir' $stateBefore $identity $nets
# Desinstalar con /PURGE /FORCE limpia servicios, uniones y datos.
Assert-True ((Uninstall @('/PURGE', '/FORCE')) -eq 0) 'desinstalación tras actualizar'
Remove-Item (Join-Path $bin 'uninstall.exe') -ErrorAction SilentlyContinue
Remove-Item $bin -Recurse -Force -ErrorAction SilentlyContinue
Assert-Clean 'tras desinstalar la actualización'
Write-Output 'ACTUALIZACION DESDE LA VERSION DE TRANSICION: OK'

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
foreach ($f in 'atenea-one.exe', 'atenea-one-agent.exe', 'atenea-one-desktop.exe', 'WINTUN-LICENSE.txt', 'BUILD-INFO.json', 'uninstall.exe') {
    Assert-True (Test-Path (Join-Path $bin $f)) "falta $f"
}
# ADR-042, versión de retirada: no queda ningún alias de la transición.
foreach ($f in $legacyAliases.Keys) {
    Assert-True (-not (Test-Path (Join-Path $bin $f))) "queda el alias $f"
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
