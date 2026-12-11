# Instance PostgreSQL jetable des tests de pilote (docs/moteur-rust.md § R3.1).
# Pendant PowerShell de tools/db/postgres-test.sh, mêmes noms et même comportement.
#
#   powershell -File tools\db\postgres-test.ps1 up|env|down
#
# Le rôle doctrust_test n'est ni superutilisateur, ni créateur de bases ou de rôles.
# L'URL n'est écrite que dans un fichier d'environnement privé hors du dépôt, à passer
# à docker par --env-file.
param([Parameter(Mandatory = $true)][ValidateSet('up', 'env', 'down')][string]$Action)
$ErrorActionPreference = 'Stop'

$Image = if ($env:DOCTRUST_PG_IMAGE) { $env:DOCTRUST_PG_IMAGE } else { 'postgres:18.3-trixie' }
$Container = 'doctrust-pg-test'
$Network = 'doctrust-test'
$EnvFile = if ($env:DOCTRUST_PG_ENV) { $env:DOCTRUST_PG_ENV } else { Join-Path $env:TEMP 'doctrust-pg-test.env' }

function New-Secret {
    $bytes = New-Object byte[] 16
    [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
    -join ($bytes | ForEach-Object { $_.ToString('x2') })
}

# Écrit un fichier neuf lisible du seul utilisateur courant ; refuse un lien.
function Set-PrivateFile([string]$Path, [string]$Value) {
    if (Test-Path $Path) {
        if ((Get-Item $Path -Force).Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
            throw "postgres-test: $Path est un lien, refusé"
        }
        Remove-Item $Path -Force
    }
    New-Item -ItemType File -Path $Path | Out-Null
    icacls $Path /inheritance:r /grant:r "${env:USERNAME}:(R,W)" | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "postgres-test: droits privés impossibles sur $Path" }
    Set-Content -Path $Path -Value $Value -Encoding ascii
}

function Start-TestServer {
    docker network inspect $Network *> $null
    if ($LASTEXITCODE -ne 0) { docker network create $Network | Out-Null }
    docker rm -f $Container *> $null
    $admin = New-Secret
    $user = New-Secret
    $adminFile = [System.IO.Path]::GetTempFileName()
    try {
        Set-PrivateFile $adminFile "POSTGRES_PASSWORD=$admin"
        docker run -d --name $Container --network $Network --env-file $adminFile --tmpfs /var/lib/postgresql $Image | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'postgres-test: démarrage du conteneur impossible' }
    } finally {
        Remove-Item $adminFile -Force -ErrorAction SilentlyContinue
    }
    $tries = 0
    while ($true) {
        docker exec $Container pg_isready -U postgres -h 127.0.0.1 *> $null
        if ($LASTEXITCODE -eq 0) { break }
        $tries++
        if ($tries -ge 60) { throw 'postgres-test: serveur non prêt après 60 s' }
        Start-Sleep -Seconds 1
    }
    $sql = "CREATE ROLE doctrust_test LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD '$user';`nCREATE DATABASE doctrust_test OWNER doctrust_test;"
    $sql | docker exec -i $Container psql -q -v ON_ERROR_STOP=1 -U postgres | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'postgres-test: création du rôle impossible' }
    Set-PrivateFile $EnvFile "ORM_TEST_POSTGRES_URL=postgres://doctrust_test:$user@${Container}:5432/doctrust_test"
    $version = docker exec $Container postgres --version
    Write-Output "postgres-test: prêt ($version, réseau $Network, rôle doctrust_test non privilégié)"
    Write-Output "postgres-test: environnement dans $EnvFile"
}

function Stop-TestServer {
    docker rm -f $Container *> $null
    docker network rm $Network *> $null
    if (Test-Path $EnvFile) { Remove-Item $EnvFile -Force }
    Write-Output 'postgres-test: instance supprimée'
}

switch ($Action) {
    'up' { Start-TestServer }
    'down' { Stop-TestServer }
    'env' {
        if (-not (Test-Path $EnvFile)) { throw 'postgres-test: lancer d''abord « up »' }
        Write-Output $EnvFile
    }
}
