# Testes da Ilhota num comando só. Imprime um resumo no fim e sai com código 1 se
# algo falhou. Saída completa em target\testes\ultimo.log.
#
#   powershell -ExecutionPolicy Bypass -File scripts\testar.ps1
#   ... -AceitarImagens   aprova as imagens de teste atuais como referência
#   ... -AoVivo           roda também os testes que usam internet/hardware
#   ... -Rapido           pula a compilação release e as imagens
param(
    [switch]$AceitarImagens,
    [switch]$AoVivo,
    [switch]$Rapido
)

$ErrorActionPreference = 'Continue'
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch {}
$raiz = Split-Path -Parent $PSScriptRoot
Set-Location $raiz
$saida = Join-Path $raiz 'target\testes'
New-Item -ItemType Directory -Force $saida | Out-Null
# o exe e os testes gravam config/log aqui, nunca em %APPDATA%\Ilhota
$env:ILHOTA_DIR = Join-Path $saida 'config'
$log = Join-Path $saida 'ultimo.log'
"Testes da Ilhota - $(Get-Date -Format 'dd/MM/yyyy HH:mm:ss')" | Out-File $log -Encoding utf8

$resultados = New-Object System.Collections.ArrayList

function Passo([string]$nome, [string]$comando) {
    Write-Host "== $nome" -ForegroundColor Cyan
    $inicio = Get-Date
    # cmd junta stderr no stdout sem o PowerShell transformar em erro
    $texto = & cmd /c "$comando 2>&1" | Out-String
    $codigo = $LASTEXITCODE
    $seg = [int]((Get-Date) - $inicio).TotalSeconds
    "`n===== $nome ($comando) -> codigo $codigo, ${seg}s =====`n$texto" | Out-File $log -Append -Encoding utf8
    $erros = ($texto -split "`r?`n") | Where-Object { $_ -cmatch '^(error|warning)(\[|:)|FAILED|panicked' } | Select-Object -First 15
    $resumo = ($texto -split "`r?`n") | Where-Object { $_ -match '^test result:' } | Select-Object -Last 1
    $ok = ($codigo -eq 0) -and -not ($erros | Where-Object { $_ -cmatch '^(error|warning)' })
    [void]$resultados.Add([pscustomobject]@{ Passo = $nome; Ok = $ok; Seg = $seg; Detalhe = $resumo; Erros = $erros })
    if ($ok) { Write-Host "   ok ($seg s) $resumo" -ForegroundColor Green } else { Write-Host "   FALHOU (codigo $codigo)" -ForegroundColor Red; $erros | ForEach-Object { Write-Host "   $_" -ForegroundColor Red } }
    return $ok
}

# 1. compila (sem avisos)
if (-not $Rapido) {
    $compilou = Passo 'Compilar (release)' 'cargo build --release'
} else {
    $compilou = $true
}

# 2. testes de unidade
Passo 'Testes de unidade' 'cargo test --release' | Out-Null

# 3. Linux (se o alvo estiver instalado)
$alvos = & cmd /c "rustup target list --installed 2>&1" | Out-String
if ($alvos -match 'x86_64-unknown-linux-gnu') {
    $env:PKG_CONFIG_ALLOW_CROSS = "1"
    $env:PKG_CONFIG = Join-Path $PSScriptRoot "pkg-config-falso.cmd"
    Passo 'Linux (cargo check)' 'cargo check --target x86_64-unknown-linux-gnu' | Out-Null
} else {
    Write-Host "== Linux: alvo x86_64-unknown-linux-gnu não instalado, pulando" -ForegroundColor Yellow
}

# 4. testes ao vivo (internet, microfone, rede)
if ($AoVivo) {
    Passo 'Testes ao vivo' 'cargo test --release -- --ignored --nocapture --test-threads=1' | Out-Null
}

# 5. imagens de teste comparadas com a referência aprovada
$mudaram = @()
$novas = @()
if (-not $Rapido -and $compilou) {
    Write-Host "== Imagens de teste" -ForegroundColor Cyan
    $pasta = Join-Path $saida 'imagens'
    Remove-Item -Recurse -Force $pasta -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $pasta | Out-Null
    # o .exe é de janela: Start-Process -Wait espera ele terminar
    $p = Start-Process -FilePath (Join-Path $raiz 'target\release\ilhota.exe') -ArgumentList @('--snapshot', "`"$pasta`"") -Wait -PassThru -WindowStyle Hidden
    $gerou = $p.ExitCode -eq 0 -and (Test-Path $pasta)
    $p2 = Start-Process -FilePath (Join-Path $raiz 'target\release\ilhota.exe') -ArgumentList @('--strip-snapshot', "`"$(Join-Path $pasta 'faixa-fps.png')`"") -Wait -PassThru -WindowStyle Hidden
    $gerou = $gerou -and $p2.ExitCode -eq 0
    $ref = Join-Path $raiz 'tests\imagens.sha256'
    $atual = @{}
    if ($gerou) {
        Get-ChildItem $pasta -Filter *.png | Sort-Object Name | ForEach-Object { $atual[$_.Name] = (Get-FileHash $_.FullName -Algorithm SHA256).Hash }
    }
    if (-not $gerou -or $atual.Count -eq 0) {
        [void]$resultados.Add([pscustomobject]@{ Passo = 'Imagens de teste'; Ok = $false; Seg = 0; Detalhe = 'não gerou as imagens'; Erros = @() })
        Write-Host "   FALHOU: não gerou as imagens" -ForegroundColor Red
    } elseif ($AceitarImagens -or -not (Test-Path $ref)) {
        New-Item -ItemType Directory -Force (Split-Path $ref) | Out-Null
        ($atual.Keys | Sort-Object | ForEach-Object { "$($atual[$_])  $_" }) | Out-File $ref -Encoding ascii
        [void]$resultados.Add([pscustomobject]@{ Passo = 'Imagens de teste'; Ok = $true; Seg = 0; Detalhe = "$($atual.Count) imagens aprovadas como referência"; Erros = @() })
        Write-Host "   $($atual.Count) imagens salvas como referência" -ForegroundColor Green
    } else {
        $antes = @{}
        Get-Content $ref | Where-Object { $_ -match '^(\w+)\s+(.+)$' } | ForEach-Object { if ($_ -match '^(\w+)\s+(.+)$') { $antes[$Matches[2]] = $Matches[1] } }
        foreach ($n in ($atual.Keys | Sort-Object)) {
            if (-not $antes.ContainsKey($n)) { $novas += $n } elseif ($antes[$n] -ne $atual[$n]) { $mudaram += $n }
        }
        $sumiram = @($antes.Keys | Where-Object { -not $atual.ContainsKey($_) })
        $det = "$($atual.Count) imagens · $($mudaram.Count) mudaram · $($novas.Count) novas · $($sumiram.Count) sumiram"
        # imagem diferente não é erro: pode ser mudança visual de propósito. Quem
        # olha decide e aprova com -AceitarImagens.
        [void]$resultados.Add([pscustomobject]@{ Passo = 'Imagens de teste'; Ok = ($sumiram.Count -eq 0); Seg = 0; Detalhe = $det; Erros = @($sumiram | ForEach-Object { "sumiu: $_" }) })
        Write-Host "   $det" -ForegroundColor $(if ($mudaram.Count + $novas.Count + $sumiram.Count -eq 0) { 'Green' } else { 'Yellow' })
    }
}

# resumo
$falhas = @($resultados | Where-Object { -not $_.Ok })
Write-Host ""
Write-Host "================ RESUMO ================"
foreach ($r in $resultados) {
    $marca = if ($r.Ok) { 'OK    ' } else { 'FALHOU' }
    Write-Host ("{0}  {1}  {2}" -f $marca, $r.Passo, $r.Detalhe)
    foreach ($e in $r.Erros) { Write-Host "        $e" }
}
if ($mudaram.Count -gt 0) { Write-Host "Imagens que mudaram (olhe em target\testes\imagens): $($mudaram -join ', ')" }
if ($novas.Count -gt 0) { Write-Host "Imagens novas: $($novas -join ', ')" }
Write-Host "Log completo: $log"
if ($falhas.Count -gt 0) {
    Write-Host "RESULTADO: FALHOU ($($falhas.Count) passo(s))" -ForegroundColor Red
    exit 1
}
Write-Host "RESULTADO: OK" -ForegroundColor Green
exit 0
