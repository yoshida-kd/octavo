# =====================================================================
#  octavo を Windows で動かすための導入（winget）。Linux / macOS は setup.sh。
#  Installs what octavo needs on Windows (winget). Linux / macOS: setup.sh.
#
#    powershell -ExecutionPolicy Bypass -File setup.ps1
#        ふだん使う一式 / the everyday set:
#        Typst, quarto, fonts, R (CRAN), renv, uv, octavo
#        （pandoc は octavo が Typst を自分で組めないときだけ / pandoc only when octavo cannot set Typst itself）
#    -WithPandoc             pandoc も（Word に要る）/ pandoc too (for Word)
#    -NoQuarto               Quarto を入れない / leave out Quarto
#    -NoR                    R を入れない / leave out R
#    -OctavoVersion X        octavo を PyPI の X で入れる / install octavo X from PyPI
#    -Check                  何を入れるか見るだけ / only show what would be done
#
#  Windows は Linux・macOS の次の扱い。TeX（LaTeX / Beamer）はここでは入れない。
#  Windows comes after Linux and macOS. TeX (LaTeX / Beamer) is not installed here.
#  VS Code の拡張機能の「セットアップ」も、`octavo setup` も、これを実行する。
#  同じことを何度実行しても問題ない / Safe to run again: what is there is skipped.
# =====================================================================
param(
    [switch]$WithPandoc,
    [switch]$NoQuarto,
    [switch]$NoR,
    [string]$OctavoVersion = '',
    [switch]$Check
)
$ErrorActionPreference = 'Continue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

# 動作を確かめた版（setup.sh と同じ数字にそろえる。テストが見張っている）
$PANDOC_VER = '3.11'
$TYPST_VER = '0.15.1'
$QUARTO_VER = '1.10.18'
$UV_VER = '0.12.18'
# R は版を固定しない（CRAN の最新）。パッケージはプロジェクトごとに renv で持つ。

$lang = if ($env:OCTAVO_LANG) { $env:OCTAVO_LANG } else { (Get-Culture).Name }
$JA = $lang -like 'ja*'
function M([string]$ja, [string]$en) { if ($JA) { $ja } else { $en } }
function Say([string]$ja, [string]$en) { Write-Host ''; Write-Host ('== ' + (M $ja $en)) -ForegroundColor Cyan }
function Info([string]$ja, [string]$en) { Write-Host ('   ' + (M $ja $en)) }

$BIN = Join-Path $HOME '.local\bin'

# winget や uv が PATH を書き換えても、このプロセスには届かない。登録簿から読み直す。
function Update-Path {
    $machine = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    $user = [Environment]::GetEnvironmentVariable('Path', 'User')
    $env:Path = "$BIN;$machine;$user"
}

function Version-Of([string]$cmd, [string[]]$arg) {
    $exe = Get-Command $cmd -ErrorAction SilentlyContinue
    if (-not $exe) { return $null }
    # Rscript --version は標準エラーに出すので、そちらも読む
    $out = (& $exe.Source @arg 2>&1 | Select-Object -First 1 | Out-String)
    if ($out -match '(\d+(\.\d+)+)') { return [version]($Matches[1]) }
    return $null
}

# winget-Install <コマンド> <版の引数> <winget の ID> <固定の版（空なら最新）>
function Winget-Install([string]$cmd, [string[]]$arg, [string]$id, [string]$want) {
    $have = Version-Of $cmd $arg
    if ($have -and (-not $want -or $have -ge [version]$want)) {
        Info "入っている: $cmd $have" "installed: $cmd $have"
        return
    }
    if ($have) { Info "いまの $have は動作を確かめた $want より古いので入れ直す" "$have is older than the tested $want, reinstalling" }
    $wargs = @('install', '--id', $id, '--exact', '--silent',
               '--accept-package-agreements', '--accept-source-agreements')
    if ($want) { $wargs += @('--version', $want) }
    if ($Check) { Info "(実行しない) winget $($wargs -join ' ')" "(not run) winget $($wargs -join ' ')"; return }
    & winget @wargs
    if ($LASTEXITCODE -ne 0) {
        Info "入らなかった（後で winget install --id ${id}）" "failed (later: winget install --id $id)"
    }
    Update-Path
}

# ---------------------------------------------------------------------
Say '環境' 'System'
Write-Host "   Windows $([Environment]::OSVersion.Version)  ($env:PROCESSOR_ARCHITECTURE)"
if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
    Info 'winget がない。Microsoft Store の「アプリ インストーラー」を入れてから、もう一度実行すること' `
         'winget is missing. Install "App Installer" from the Microsoft Store, then run this again'
    exit 1
}
Info 'インストーラーが管理者の許可を求めることがある（R・Quarto）' `
     'Some installers ask for administrator permission (R, quarto)'
Update-Path

# ---------------------------------------------------------------------
# pandoc は Word のときだけ要る（Typst の PDF は octavo の中の Rust の octavo が組む）。
# -WithPandoc でなければ、octavo を入れたあとで Rust の octavo が動くかを見て決める
if ($WithPandoc) {
    Say 'pandoc' 'pandoc'
    Winget-Install 'pandoc' @('--version') 'JohnMacFarlane.Pandoc' $PANDOC_VER
}

if (-not $NoQuarto) {
    Say 'quarto' 'quarto'
    Winget-Install 'quarto' @('--version') 'Posit.Quarto' $QUARTO_VER
}

# ---------------------------------------------------------------------
# 既定の書体（octavo/backends/typst.py の FONTS）。Windows にも BIZ UD は入っているが
# 名前が違う（「BIZ UDMincho Medium」）ので、Linux・Mac と同じ名前の Google Fonts 版を
# 利用者のフォントとして入れる（管理者は要らない）。なくても游明朝・游ゴシックに落ちる。
Say 'フォント' 'Fonts'
$FONT_DIR = Join-Path $env:LOCALAPPDATA 'Microsoft\Windows\Fonts'
$FONT_REG = 'HKCU:\Software\Microsoft\Windows NT\CurrentVersion\Fonts'
$GF = 'https://raw.githubusercontent.com/google/fonts/main/ofl'
$fonts = @(
    @{ File = 'BIZUDMincho-Regular.ttf'; Name = 'BIZ UDMincho (TrueType)'; Url = "$GF/bizudmincho/BIZUDMincho-Regular.ttf" },
    @{ File = 'BIZUDMincho-Bold.ttf'; Name = 'BIZ UDMincho Bold (TrueType)'; Url = "$GF/bizudmincho/BIZUDMincho-Bold.ttf" },
    @{ File = 'BIZUDGothic-Regular.ttf'; Name = 'BIZ UDGothic (TrueType)'; Url = "$GF/bizudgothic/BIZUDGothic-Regular.ttf" },
    @{ File = 'BIZUDGothic-Bold.ttf'; Name = 'BIZ UDGothic Bold (TrueType)'; Url = "$GF/bizudgothic/BIZUDGothic-Bold.ttf" }
)
$interNeeded = -not (Test-Path (Join-Path $FONT_DIR 'Inter-Regular.ttf'))
if (-not $Check) {
    New-Item -ItemType Directory -Force -Path $FONT_DIR | Out-Null
    if (-not (Test-Path $FONT_REG)) { New-Item -Path $FONT_REG -Force | Out-Null }
}
foreach ($f in $fonts) {
    $dest = Join-Path $FONT_DIR $f.File
    if (Test-Path $dest) { Info "入っている: $($f.File)" "installed: $($f.File)"; continue }
    if ($Check) { Info "(実行しない) $($f.Url)" "(not run) $($f.Url)"; continue }
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $f.Url -OutFile $dest
        New-ItemProperty -Path $FONT_REG -Name $f.Name -Value $dest -PropertyType String -Force | Out-Null
        Info "入れた: $($f.File)" "installed: $($f.File)"
    } catch {
        Info "取れなかった: $($f.File)（游明朝・游ゴシックで組む）" "could not fetch $($f.File) (Yu Mincho / Yu Gothic is used)"
    }
}
if ($interNeeded) {
    $url = 'https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip'
    if ($Check) {
        Info "(実行しない) $url" "(not run) $url"
    } else {
        try {
            $tmp = Join-Path ([IO.Path]::GetTempPath()) ('octavo-inter-' + [guid]::NewGuid())
            New-Item -ItemType Directory -Force -Path $tmp | Out-Null
            Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile (Join-Path $tmp 'inter.zip')
            Expand-Archive -Path (Join-Path $tmp 'inter.zip') -DestinationPath $tmp -Force
            foreach ($style in 'Regular', 'Bold', 'Italic', 'BoldItalic') {
                $file = "Inter-$style.ttf"
                $dest = Join-Path $FONT_DIR $file
                Copy-Item (Join-Path $tmp "extras\ttf\$file") $dest -Force
                New-ItemProperty -Path $FONT_REG -Name "Inter $style (TrueType)" -Value $dest -PropertyType String -Force | Out-Null
            }
            Remove-Item -Recurse -Force $tmp
            Info '入れた: Inter' 'installed: Inter'
        } catch {
            Info '取れなかった: Inter（Typst の既定の書体で組む）' 'could not fetch Inter (a fallback font is used)'
        }
    }
} else {
    Info '入っている: Inter' 'installed: Inter'
}

# ---------------------------------------------------------------------
# R は CRAN の Windows 版の最新。パッケージは CRAN のビルド済みがそのまま使えるので、
# Linux のような取得先の設定は要らない。R のインストーラーは PATH に足さないので、
# 利用者の PATH に bin を足す（octavo doctor と octavo env が Rscript を見つけられるように）。
function Add-RToPath {
    if (Get-Command Rscript -ErrorAction SilentlyContinue) { return }
    $rbin = Get-ChildItem (Join-Path $env:ProgramFiles 'R') -Directory -ErrorAction SilentlyContinue |
            Sort-Object { [version](($_.Name -replace '^R-', '') -replace '[^\d.]', '') } |
            Select-Object -Last 1 | ForEach-Object { Join-Path $_.FullName 'bin' }
    if ($rbin -and (Test-Path (Join-Path $rbin 'Rscript.exe')) -and -not $Check) {
        $user = [Environment]::GetEnvironmentVariable('Path', 'User')
        [Environment]::SetEnvironmentVariable('Path', ($user.TrimEnd(';') + ";$rbin").TrimStart(';'), 'User')
        Update-Path
        Info "R を利用者の PATH に足した: $rbin" "added R to your PATH: $rbin"
    }
}

if (-not $NoR) {
    Say 'R（CRAN の最新）' 'R (latest from CRAN)'
    Add-RToPath          # 入っているのに PATH にないだけなら、入れ直さない
    Winget-Install 'Rscript' @('--version') 'RProject.R' ''
    Add-RToPath
    if ((Get-Command Rscript -ErrorAction SilentlyContinue) -and -not $Check) {
        Say 'renv' 'renv'
        # 複数行を引数で渡すと Windows PowerShell が中の " を崩すので、ファイルにして渡す
        $rfile = Join-Path ([IO.Path]::GetTempPath()) 'octavo-renv.R'
        Set-Content -Path $rfile -Encoding ASCII -Value @'
if (requireNamespace("renv", quietly = TRUE)) {
  cat("   installed: renv", as.character(packageVersion("renv")), "\n")
} else {
  lib <- Sys.getenv("R_LIBS_USER")
  dir.create(lib, recursive = TRUE, showWarnings = FALSE)
  install.packages("renv", lib = lib, repos = "https://cloud.r-project.org")
}
'@
        & Rscript $rfile
        Remove-Item $rfile -ErrorAction SilentlyContinue
        # VS Code の R 拡張機能が使う languageserver を、依存ごと利用者のライブラリに入れる
        # （renv のプロジェクトで毎回「入れますか」と聞かれないように。octavo/envsetup.py の
        # R_EDITOR_SCRIPT と同じ中身）。renv の外（ホーム）で実行する。
        Say 'R のパッケージ（knitr・rmarkdown・languageserver）' 'R packages (knitr, rmarkdown, languageserver)'
        $lsfile = Join-Path ([IO.Path]::GetTempPath()) 'octavo-r-editor.R'
        Set-Content -Path $lsfile -Encoding ASCII -Value @'
octavo_repos <- function() {
  repos <- getOption("repos")
  if (is.null(repos)) repos <- character()
  cran <- if ("CRAN" %in% names(repos)) unname(repos[["CRAN"]]) else "@CRAN@"
  if (identical(cran, "@CRAN@")) {
    ppm <- "https://packagemanager.posit.co/cran/latest"
    ok <- identical(Sys.info()[["sysname"]], "Linux") && isTRUE(tryCatch(
      identical(attr(curlGetHeaders(paste0(ppm, "/src/contrib/PACKAGES"), timeout = 10L), "status"), 200L),
      error = function(e) FALSE))
    repos[["CRAN"]] <- if (ok) ppm else "https://cloud.r-project.org"
  }
  repos
}

lib <- path.expand(Sys.getenv("R_LIBS_USER"))
dir.create(lib, recursive = TRUE, showWarnings = FALSE)
repos <- octavo_repos()
# Ubuntu などで Posit Package Manager を向いているなら、Linux 用のビルド済みを取る（renv が
# プロジェクトの中でしているのと同じ）。ソースからだと開発用のライブラリ（libuv など）が要る
os <- if (file.exists("/etc/os-release")) readLines("/etc/os-release", warn = FALSE) else ""
code <- sub("^VERSION_CODENAME=", "", grep("^VERSION_CODENAME=", os, value = TRUE))
if (length(code) == 1L && nzchar(code) && grepl("packagemanager.posit.co/cran/", repos[["CRAN"]], fixed = TRUE) &&
    !grepl("__linux__", repos[["CRAN"]], fixed = TRUE)) {
  repos[["CRAN"]] <- sub("/cran/", paste0("/cran/__linux__/", code, "/"), repos[["CRAN"]], fixed = TRUE)
  options(HTTPUserAgent = sprintf("R/%s R (%s)", getRversion(),
    paste(getRversion(), R.version$platform, R.version$arch, R.version$os)))
}
# renv の中では R 本体のライブラリ（.Library）と足したライブラリしか見えない。サイトライブラリに
# ある依存（callr など）も含めて、利用者のライブラリに全部そろえる
ap <- available.packages(repos = repos)
want <- c("knitr", "rmarkdown", "languageserver")
deps <- unique(c(want, unlist(tools::package_dependencies(
  want, db = ap, recursive = TRUE, which = c("Depends", "Imports", "LinkingTo")))))
base <- rownames(installed.packages(lib.loc = .Library))
need <- setdiff(deps, c(base, rownames(installed.packages(lib.loc = lib))))
if (length(need)) {
  install.packages(need, lib = lib, repos = repos)
} else {
  cat("   installed: knitr, rmarkdown, languageserver\n")
}
.libPaths(lib, include.site = FALSE)   # renv と同じ見え方（R 本体 + これだけ）で読めるか
ok <- all(vapply(want, requireNamespace, logical(1), quietly = TRUE))
cat("library: ", normalizePath(lib, winslash = "/", mustWork = FALSE), "\n", sep = "")
quit(save = "no", status = if (ok) 0 else 1)
'@
        Push-Location $HOME
        & Rscript $lsfile
        Pop-Location
        Remove-Item $lsfile -ErrorAction SilentlyContinue
    }
}

# ---------------------------------------------------------------------
# uv: プロジェクトの .venv を作り（octavo env）、octavo 本体も入れる。~/.local/bin に入る。
Say 'uv' 'uv'
$uvv = Version-Of 'uv' @('--version')
if ($uvv -and $uvv -ge [version]$UV_VER) {
    Info "入っている: uv $uvv" "installed: uv $uvv"
} elseif ($Check) {
    Info "(実行しない) irm https://astral.sh/uv/$UV_VER/install.ps1 | iex" "(not run) irm https://astral.sh/uv/$UV_VER/install.ps1 | iex"
} else {
    $env:UV_NO_MODIFY_PATH = '1'
    try {
        Invoke-RestMethod "https://astral.sh/uv/$UV_VER/install.ps1" | Invoke-Expression
    } catch {
        Info '取得できなかった。https://docs.astral.sh/uv/ から手で' 'download failed. Install it by hand: https://docs.astral.sh/uv/'
    }
    Update-Path
}

# ---------------------------------------------------------------------
# octavo 本体（PyPI の octavo-kit）。~/.local/bin を利用者の PATH に足す（uv の入れ先）。
Say 'octavo コマンド' 'The octavo command'
$have = $null
if (Get-Command octavo -ErrorAction SilentlyContinue) {
    $v = (& octavo --version 2>$null)
    if ($v -match 'octavo (\S+)') { $have = $Matches[1] }
}
if ($OctavoVersion -and $have -eq $OctavoVersion) {
    Info "入っている: octavo $have" "installed: octavo $have"
} elseif ($Check) {
    Info "(実行しない) uv tool install --force octavo-kit$(if ($OctavoVersion) { "==$OctavoVersion" })" `
         "(not run) uv tool install --force octavo-kit$(if ($OctavoVersion) { "==$OctavoVersion" })"
} else {
    $spec = if ($OctavoVersion) { "octavo-kit==$OctavoVersion" } else { 'octavo-kit' }
    & uv tool install --force $spec
    if ($LASTEXITCODE -ne 0) { Info '入らなかった（後で uv tool install octavo-kit）' 'failed (later: uv tool install octavo-kit)' }
}
$user = [Environment]::GetEnvironmentVariable('Path', 'User')
if (-not $Check -and -not (($user -split ';') -contains $BIN)) {
    [Environment]::SetEnvironmentVariable('Path', ($user.TrimEnd(';') + ";$BIN").TrimStart(';'), 'User')
    Info "$BIN を利用者の PATH に足した（新しく開いたターミナルから効く）" "added $BIN to your PATH (for terminals opened from now on)"
}
Update-Path

# ---------------------------------------------------------------------
# Typst. The octavo-kit wheels for Windows (x64, ARM) carry the Rust octavo with Typst built in
# (octavo\bin\octavo.exe): when it runs, the Typst command is not needed.
Say 'Typst' 'Typst'
$builtIn = $false
if (-not $Check) {
    $toolDir = (& uv tool dir 2>$null)
    if ($toolDir) {
        $exe = Join-Path $toolDir 'octavo-kit\Lib\site-packages\octavo\bin\octavo.exe'
        if (Test-Path $exe) {
            $probe = (& $exe typst-server --probe 2>$null)
            $builtIn = ($probe -eq 'octavo typst-server 1')
        }
    }
}
if ($builtIn) {
    Info 'octavo に組み込まれているので、Typst のコマンドは入れない' 'built into octavo, so the Typst command is not installed'
} else {
    Winget-Install 'typst' @('--version') 'Typst.Typst' $TYPST_VER
}
if (-not $WithPandoc) {
    Say 'pandoc' 'pandoc'
    if ($builtIn) {
        Info 'octavo が PDF を自分で組むので入れない（Word に使うなら -WithPandoc。VS Code は要るときに取ってくる）' 'not installed: octavo sets PDFs itself (for Word: -WithPandoc; VS Code fetches it when needed)'
    } else {
        Winget-Install 'pandoc' @('--version') 'JohnMacFarlane.Pandoc' $PANDOC_VER
    }
}

# ---------------------------------------------------------------------
if ((Get-Command octavo -ErrorAction SilentlyContinue) -and -not $Check) {
    Say 'よく使う CSL スタイルを取っておく' 'Fetching common CSL styles'
    foreach ($s in 'chicago-author-date', 'apa', 'american-political-science-association',
                   'american-sociological-association', 'ieee') {
        & octavo csl get $s *> $null
        if ($LASTEXITCODE -eq 0) { Info "取れた: $s" "fetched: $s" }
        else { Info "取れなかった（後で octavo csl get ${s}）: $s" "failed (later: octavo csl get $s): $s" }
    }
    Say '診断' 'Diagnosis'
    $env:OCTAVO_LANG = if ($JA) { 'ja' } else { 'en' }
    & octavo doctor
}

Say 'できあがり' 'Done'
if ($JA) {
    Write-Host '   使いはじめる（VS Code なら、サイドバーの Octavo から同じことができる）:'
    Write-Host '     octavo init 2026-research           # プロジェクトのひな型を作る'
    Write-Host '     cd 2026-research'
    Write-Host '     octavo env                          # 分析の環境（.venv と renv）を用意する'
    Write-Host '     octavo new paper example-paper      # 論文を足す（何本でも）'
    Write-Host '     octavo build --compile              # 全部を PDF まで'
} else {
    Write-Host '   Getting started (in VS Code, the Octavo sidebar does the same):'
    Write-Host '     octavo init 2026-research           # write a project skeleton'
    Write-Host '     cd 2026-research'
    Write-Host '     octavo env                          # set up the analysis environment (.venv and renv)'
    Write-Host '     octavo new paper example-paper      # add a paper (as many as you like)'
    Write-Host '     octavo build --compile              # everything, to PDF'
}
exit 0
