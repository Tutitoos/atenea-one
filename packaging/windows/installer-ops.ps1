# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Operaciones con privilegios que el instalador NSIS (installer.nsi) delega aquí (ADR-023, ADR-017 §9). Se ejecuta
# desde el directorio protegido de instalación, nunca desde %TEMP%.
# Salida distinta de 0 = fallo; el motivo va a stderr/stdout y el instalador lo muestra.
#
# El instalador NO registra ningún servicio: cada red crea el suyo (`atenea-one network up`, AteneaOneNetwork-<id8>). Si ya
# existe el servicio heredado `AteneaAgent` (instalaciones anteriores), se respeta.
# ADR-042: `Migrate` traslada una instalación con los nombres anteriores (carpetas `Atenea`, servicios
# `AteneaNetwork-<id8>`, tuberías `atenea-*`) a los de Atenea One y deja uniones en las carpetas antiguas.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Check', 'Prepare', 'Stop', 'Migrate', 'Protect', 'Start', 'Remove')][string]$Action,
    [Parameter(Mandatory)][string]$Bin,
    [Parameter(Mandatory)][string]$Data,
    # Start: servicios que estaban en marcha antes de actualizar, separados por comas (salida de Stop).
    [string]$Names = '',
    [switch]$Purge,
    # Con -Purge, confirma borrar también las identidades de las redes que sigan unidas.
    [switch]$Force
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$sc = Join-Path $env:SystemRoot 'System32/sc.exe'
$sddl = 'O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)'
$trusted = @('S-1-5-18', 'S-1-5-32-544')
$legacy = 'AteneaAgent'
# Carpetas anteriores a ADR-042, junto a las nuevas.
$oldBin = Join-Path (Split-Path -Parent $Bin) 'Atenea'
$oldData = Join-Path (Split-Path -Parent $Data) 'Atenea'

function Invoke-Sc([string]$Arguments) {
    # Process.Start pasa la línea tal cual (PowerShell 5.1 descarta el argumento vacío de actions=).
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $sc
    $info.Arguments = $Arguments
    $info.UseShellExecute = $false
    # La salida de sc.exe («[SC] ... SUCCESS») no debe mezclarse con la del asistente: `Stop` imprime los nombres de
    # los servicios que el instalador leerá. Se lee aparte para no bloquear el proceso.
    $info.RedirectStandardOutput = $true
    $process = [Diagnostics.Process]::Start($info)
    try {
        $output = $process.StandardOutput.ReadToEndAsync()
        if (-not $process.WaitForExit(15000)) { $process.Kill(); throw "sc ${Arguments}: plazo agotado" }
        if ($process.ExitCode -ne 0) { throw "sc $Arguments falló ($($process.ExitCode)): $($output.Result)" }
    } finally { $process.Dispose() }
}

function Set-Protected([string]$Path) {
    $acl = [Security.AccessControl.DirectorySecurity]::new()
    $acl.SetSecurityDescriptorSddlForm($sddl)
    Set-Acl -LiteralPath $Path -AclObject $acl
}

# Servicios de Atenea: el heredado y uno por red, con el nombre nuevo y el anterior a ADR-042.
function Get-AteneaServices {
    @(Get-Service -Name $legacy, 'AteneaOneNetwork-*', 'AteneaNetwork-*' -ErrorAction SilentlyContinue)
}

function Test-Reparse([string]$Path) {
    (Test-Path -LiteralPath $Path) -and [bool]((Get-Item -LiteralPath $Path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)
}

# Directorio real con contenido (una unión o un directorio vacío no son estado).
function Test-State([string]$Path) {
    (Test-Path -LiteralPath $Path -PathType Container) -and -not (Test-Reparse $Path) -and @(Get-ChildItem -LiteralPath $Path -Force).Count -gt 0
}

# Quita una unión sin tocar su destino: Remove-Item -Recurse de PowerShell 5.1 la atraviesa y borraría el contenido.
function Remove-Junction([string]$Path) {
    if (Test-Reparse $Path) { [IO.Directory]::Delete($Path, $false) }
}

# Mueve la carpeta anterior a la nueva (mismo volumen: renombrar, conserva la DACL) y deja una unión en su lugar.
# `Check` ya rechazó el caso con estado en las dos.
function Move-AteneaState([string]$Old, [string]$New) {
    if ((Test-Path -LiteralPath $Old) -and -not (Test-Reparse $Old)) {
        if (Test-State $Old) {
            if (Test-Path -LiteralPath $New) { Remove-Item -LiteralPath $New -Force }
            Move-Item -LiteralPath $Old -Destination $New
        } else {
            Remove-Item -LiteralPath $Old -Force
        }
    }
    if ((Test-Path -LiteralPath $New) -and -not (Test-Path -LiteralPath $Old)) {
        New-Item -ItemType Junction -Path $Old -Target $New | Out-Null
    }
}

# Rutas de datos y tuberías de un agent.toml (escritas con barras simples o escapadas) a los nombres nuevos. Se sustituye
# con File.Replace, que conserva la DACL del fichero.
function Update-AgentConfig([string]$Path) {
    $text = [IO.File]::ReadAllText($Path)
    $new = [regex]::Replace($text, '(?i)(ProgramData(?:\\\\|\\|/))Atenea(?=\\|/|"|'')', '${1}Atenea One')
    $new = [regex]::Replace($new, '(?i)(pipe(?:\\\\|\\))atenea-(?!one-)', '${1}atenea-one-')
    if ($new -ceq $text) { return }
    $tmp = "$Path.migrate"
    [IO.File]::WriteAllText($tmp, $new, [Text.UTF8Encoding]::new($false))
    [IO.File]::Replace($tmp, $Path, [NullString]::Value)
}

# Cada `AteneaNetwork-<id8>` pasa a `AteneaOneNetwork-<id8>` con la línea de órdenes que escribe `atenea-one network up`
# y el mismo inicio (manual con disparador o deshabilitado). Los que estaban en marcha los arranca `Start`.
function Rename-NetworkServices {
    $networks = @(Get-JoinedNetworks)
    foreach ($old in @(Get-CimInstance Win32_Service -Filter "Name LIKE 'AteneaNetwork-%'")) {
        $short = $old.Name.Substring('AteneaNetwork-'.Length)
        $network = @($networks | Where-Object { $_.Id.EndsWith($short) })
        if ($network.Count -ne 1) {
            # Sin su red no hay a qué apuntar: un resto de una red ya borrada.
            Invoke-Sc "delete $($old.Name)"
            continue
        }
        $name = $network[0].Service
        if (-not (Get-Service -Name $name -ErrorAction SilentlyContinue)) {
            $path = '"{0}" run --service --config "{1}"' -f (Join-Path $Bin 'atenea-one-agent.exe'), $network[0].Config
            $startup = if ($old.StartMode -eq 'Disabled') { 'Disabled' } else { 'Manual' }
            # La descripción la pone el siguiente `atenea-one network up`.
            New-Service -Name $name -DisplayName "Atenea One ($short)" -StartupType $startup -BinaryPathName $path | Out-Null
            if ($startup -eq 'Manual') { Invoke-Sc "triggerinfo $name start/networkon" }
            Invoke-Sc "failure $name reset= 86400 actions= restart/5000/restart/15000/restart/60000"
            Invoke-Sc "failureflag $name 1"
        }
        Invoke-Sc "delete $($old.Name)"
    }
}

# Redes unidas: directorios con UUID en %ProgramData%\Atenea One\networks (las identidades). El nombre sale del índice público.
function Get-JoinedNetworks {
    $root = Join-Path $Data 'networks'
    if (-not (Test-Path -LiteralPath $root)) { return @() }
    @(Get-ChildItem -LiteralPath $root -Directory -Force | Where-Object { $_.Name -match '^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$' } | ForEach-Object {
        $name = $_.Name
        try { $name = (Get-Content -LiteralPath (Join-Path $Data "public\$($_.Name).json") -Raw -Encoding UTF8 | ConvertFrom-Json).name } catch {}
        [pscustomobject]@{ Id = $_.Name; Name = $name; Config = (Join-Path $_.FullName 'device\agent.toml'); Service = "AteneaOneNetwork-$($_.Name.Substring(28))" }
    })
}

# La aplicación de escritorio no tiene estado propio (ADR-019) y un ejecutable en uso no se puede sustituir ni borrar:
# se cierra solo la copia de este directorio (la bandeja la mantiene abierta sin ventana). NSIS es de 32 bits y lanza
# este script con el PowerShell de 32 bits, que no puede leer `Process.Path` de un proceso de 64 bits: la ruta sale de CIM.
function Stop-App {
    # ADR-042: el ejecutable nuevo y su alias de la transición, en la carpeta actual y en la anterior.
    $exes = foreach ($dir in $Bin, $oldBin) { foreach ($name in 'atenea-one-desktop.exe', 'atenea-desktop.exe') { Join-Path $dir $name } }
    foreach ($process in @(Get-CimInstance -ClassName Win32_Process -Filter "Name = 'atenea-one-desktop.exe' OR Name = 'atenea-desktop.exe'")) {
        $exe = $process.ExecutablePath
        if ($exes -contains $exe) {
            # Puede haber salido ya entre la consulta CIM y aquí; si sigue vivo, lo detecta la comprobación de abajo.
            Stop-Process -Id $process.ProcessId -Force -ErrorAction SilentlyContinue
            Wait-Process -Id $process.ProcessId -Timeout 10 -ErrorAction SilentlyContinue
            if (Get-Process -Id $process.ProcessId -ErrorAction SilentlyContinue) { throw "No se pudo cerrar $exe (proceso $($process.ProcessId))." }
        }
    }
}

function Stop-AteneaService($service) {
    if ($service.Status -eq 'Stopped') { return }
    # Una salida con error durante la parada no debe provocar un reinicio por recuperación SCM.
    Invoke-Sc "failure $($service.Name) reset= 0 actions= `"`""
    $service.Stop()
    $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
}

# Limpia rutas, DNS y adaptador propios con el servicio parado; si falla, se conserva la instalación para repararla.
function Invoke-AgentCleanup([string]$Config) {
    if (-not (Test-Path -LiteralPath $Config)) { return }
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = Join-Path $Bin 'atenea-one-agent.exe'
    $info.Arguments = 'cleanup --config "{0}"' -f $Config
    $info.UseShellExecute = $false
    $cleanup = [Diagnostics.Process]::Start($info)
    try {
        if (-not $cleanup.WaitForExit(30000)) { $cleanup.Kill(); throw 'Timeout de cleanup; se conserva la instalación para poder repararla.' }
        if ($cleanup.ExitCode -ne 0) { throw "Falló cleanup (salida $($cleanup.ExitCode)); se conserva la instalación para poder repararla." }
    } finally { $cleanup.Dispose() }
}

switch ($Action) {
    'Check' {
        if ((Test-State $oldData) -and (Test-State $Data)) {
            throw "Hay datos en $oldData y en ${Data}: deje solo una de las dos carpetas y vuelva a instalar. No se ha cambiado nada."
        }
        foreach ($path in @($Bin, $Data)) {
            if ((Test-Path -LiteralPath $path) -and ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw "No se admiten enlaces ni puntos de reanálisis: $path"
            }
        }
        # ProgramData lo puede crear cualquier usuario: se reutiliza solo si todo su contenido es de SYSTEM/Administradores.
        # También la carpeta anterior a ADR-042, que `Migrate` adoptará; una unión que dejó una versión anterior no se recorre.
        foreach ($root in @($Data, $oldData)) {
            if (-not (Test-Path -LiteralPath $root) -or (($root -eq $oldData) -and (Test-Reparse $root))) { continue }
            foreach ($item in @(Get-Item -LiteralPath $root -Force) + @(Get-ChildItem -LiteralPath $root -Recurse -Force)) {
                if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "No se admiten enlaces ni puntos de reanálisis: $($item.FullName)" }
                $owner = (Get-Acl -LiteralPath $item.FullName).GetOwner([Security.Principal.SecurityIdentifier]).Value
                if ($trusted -notcontains $owner) { throw "$($item.FullName) no pertenece a SYSTEM ni a Administradores; revise y retire $root antes de instalar." }
            }
        }
    }
    'Prepare' {
        foreach ($path in @($Bin, $Data)) {
            New-Item -ItemType Directory -Force -Path $path | Out-Null
            Set-Protected $path
        }
    }
    'Stop' {
        # Para los servicios en marcha (el heredado y los de las redes) y imprime sus nombres, separados por comas,
        # para que el instalador solo vuelva a arrancar esos tras actualizar.
        $running = @(Get-AteneaServices | Where-Object { $_.Status -ne 'Stopped' })
        Stop-App
        foreach ($service in $running) { Stop-AteneaService $service }
        Write-Output (($running | ForEach-Object { $_.Name }) -join ',')
    }
    'Migrate' {
        Move-AteneaState $oldData $Data
        if (Test-Path -LiteralPath $Data) {
            foreach ($config in @(@(Join-Path $Data 'agent.toml') + @(Get-JoinedNetworks | ForEach-Object { $_.Config }))) {
                if (Test-Path -LiteralPath $config -PathType Leaf) { Update-AgentConfig $config }
            }
        }
        Rename-NetworkServices
        # El servicio heredado apuntaba a las carpetas anteriores; las uniones no pasan la comprobación de binario confiable.
        $service = Get-CimInstance Win32_Service -Filter "Name='$legacy'"
        if ($service) {
            $path = $service.PathName -ireplace '\\Program Files\\Atenea\\', '\Program Files\Atenea One\' -ireplace '\\ProgramData\\Atenea\\', '\ProgramData\Atenea One\' -ireplace '\\atenea-agent\.exe', '\atenea-one-agent.exe'
            if ($path -cne $service.PathName) { Invoke-Sc ('config {0} binPath= "{1}"' -f $legacy, $path.Replace('"', '\"')) }
        }
        # Binarios anteriores: los nuevos ya están en $Bin; la carpeta vieja queda como unión para los scripts.
        if ((Test-Path -LiteralPath $oldBin) -and -not (Test-Reparse $oldBin) -and ($oldBin -ne $Bin)) {
            foreach ($name in 'atenea.exe', 'atenea-agent.exe', 'atenea-one.exe', 'atenea-one-agent.exe', 'atenea-desktop.exe', 'wintun.dll', 'WINTUN-LICENSE.txt', 'BUILD-INFO.json', 'installer-ops.ps1', 'uninstall.exe') {
                Remove-Item -LiteralPath (Join-Path $oldBin $name) -Force -ErrorAction SilentlyContinue
            }
            if (@(Get-ChildItem -LiteralPath $oldBin -Force).Count -eq 0) { Remove-Item -LiteralPath $oldBin -Force }
        }
        if (-not (Test-Path -LiteralPath $oldBin)) { New-Item -ItemType Junction -Path $oldBin -Target $Bin | Out-Null }
    }
    'Protect' {
        # Los usuarios pueden ejecutar la CLI, pero no sustituir los servicios ni la DLL.
        $acl = Get-Acl -LiteralPath $Bin
        $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
            [Security.Principal.SecurityIdentifier]::new('S-1-5-32-545'), 'ReadAndExecute', 'ContainerInherit,ObjectInherit', 'None', 'Allow'))
        Set-Acl -LiteralPath $Bin -AclObject $acl
    }
    'Start' {
        # `Stop` pudo dar los nombres anteriores a ADR-042: tras `Migrate` el servicio se llama AteneaOneNetwork-<id8>.
        foreach ($name in ($Names -split ',' | Where-Object { $_ -match '^(AteneaAgent|Atenea(One)?Network-[0-9a-f]{8})$' } | ForEach-Object { $_ -replace '^AteneaNetwork-', 'AteneaOneNetwork-' })) {
            # `Stop` dejó sin recuperación el servicio; se restablece el reinicio con espera creciente, también ante salidas con error.
            Invoke-Sc "failure $name reset= 86400 actions= restart/5000/restart/15000/restart/60000"
            Invoke-Sc "failureflag $name 1"
            Start-Service -Name $name
        }
    }
    'Remove' {
        # @(...): una función que no emite nada devuelve $null, y `.Count` sobre $null falla con StrictMode.
        $networks = @(Get-JoinedNetworks)
        # La guarda va primero: antes de parar ni tocar nada.
        if ($Purge -and -not $Force -and $networks.Count -gt 0) {
            $list = ($networks | ForEach-Object { "  $($_.Name) ($($_.Id))" }) -join [Environment]::NewLine
            throw ("Siguen unidas estas redes y /PURGE borraría sus identidades:$([Environment]::NewLine)$list$([Environment]::NewLine)" +
                'Salga de cada una con `atenea-one network leave <red>` (revoca el dispositivo en el servidor) o repita con /PURGE /FORCE para borrarlas sin revocar.')
        }
        $legacyService = Get-Service -Name $legacy -ErrorAction SilentlyContinue
        Stop-App
        foreach ($service in Get-AteneaServices) { Stop-AteneaService $service }
        Invoke-AgentCleanup (Join-Path $Data 'agent.toml')
        foreach ($network in $networks) { Invoke-AgentCleanup $network.Config }
        if ($legacyService) { Invoke-Sc "delete $legacy" }
        # Restos con el nombre anterior a ADR-042: ya no los gestiona nada.
        foreach ($old in @(Get-Service -Name 'AteneaNetwork-*' -ErrorAction SilentlyContinue)) { Invoke-Sc "delete $($old.Name)" }
        Remove-Junction $oldBin
        Remove-Junction $oldData
        foreach ($network in $networks) {
            if (Get-Service -Name $network.Service -ErrorAction SilentlyContinue) {
                # Con /PURGE desaparecen las identidades y el servicio no tiene a qué volver; si no, queda parado y
                # deshabilitado y `atenea-one network up` lo reactiva tras reinstalar.
                if ($Purge) { Invoke-Sc "delete $($network.Service)" } else { Invoke-Sc "config $($network.Service) start= disabled" }
            }
        }
        # Los binarios los retira el desinstalador NSIS; los datos solo con /PURGE.
        if ($Purge -and (Test-Path -LiteralPath $Data)) { Remove-Item -LiteralPath $Data -Recurse -Force }
    }
}
