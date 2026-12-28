# One-line Windows PowerShell installer for vsdbox (CLI, Desktop Launcher, MCP server, and AI agent SKILL.md)
# Usage: irm https://raw.githubusercontent.com/DaniBCD/vsdbox/main/tools/install.ps1 | iex

$ErrorActionPreference = "Stop"

$Repo = "DaniBCD/vsdbox"
$InstallDir = if ($env:VSDBOX_INSTALL_DIR) { $env:VSDBOX_INSTALL_DIR } else { Join-Path $HOME ".local\bin" }
$BinPath = Join-Path $InstallDir "vsdbox.exe"
$ClientPath = Join-Path $InstallDir "vsdbox-client.exe"
$DownloadUrl = "https://github.com/$Repo/releases/latest/download/vsdbox-windows-x86_64.zip"
$SkillUrl = "https://raw.githubusercontent.com/$Repo/main/skills/vsdbox/SKILL.md"

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

Write-Host "==> Installing vsdbox + Desktop Launcher to $InstallDir ..."
$TmpZip = Join-Path ([System.IO.Path]::GetTempPath()) "vsdbox-windows-x86_64.zip"
try {
    Invoke-WebRequest -Uri $DownloadUrl -OutFile $TmpZip -UseBasicParsing
    Expand-Archive -Path $TmpZip -DestinationPath $InstallDir -Force
    Remove-Item $TmpZip -ErrorAction SilentlyContinue
    Write-Host "    Downloaded prebuilt CLI + Desktop Launcher bundle from GitHub Releases."
} catch {
    Remove-Item $TmpZip -ErrorAction SilentlyContinue
    Write-Host "    No prebuilt release bundle found yet; falling back to cargo install..."
    if (Get-Command cargo -ErrorAction SilentlyContinue) {
        cargo install --git "https://github.com/$Repo" vsdbox-cli vsdbox-client
        $CargoCli = Join-Path $HOME ".cargo\bin\vsdbox.exe"
        $CargoClient = Join-Path $HOME ".cargo\bin\vsdbox-client.exe"
        if (Test-Path $CargoCli) {
            Copy-Item $CargoCli $BinPath -Force
        }
        if (Test-Path $CargoClient) {
            Copy-Item $CargoClient $ClientPath -Force
        }
    } else {
        Write-Error "Download failed and Rust/cargo is not installed. Install Rust from https://rustup.rs and retry."
        exit 1
    }
}

Write-Host "==> Installing AI agent SKILL.md ..."
$SkillDir = Join-Path $HOME ".claude\skills\vsdbox"
New-Item -ItemType Directory -Force -Path $SkillDir | Out-Null
try {
    Invoke-WebRequest -Uri $SkillUrl -OutFile (Join-Path $SkillDir "SKILL.md") -UseBasicParsing
    Write-Host "    Installed agent skill -> $(Join-Path $SkillDir 'SKILL.md')"
} catch {
    Write-Host "    Warning: could not fetch SKILL.md"
}

Write-Host ""
Write-Host "vsdbox + Desktop Launcher installed successfully!"
Write-Host "Add $InstallDir to your PATH if not already present, then run:"
Write-Host "  vsdbox play    # Open the Desktop Launcher & Player"
Write-Host "  vsdbox spec    # View the compact DSL spec"
Write-Host ""
Write-Host "MCP server config (Claude Desktop / Cursor):"
Write-Host "{ `"mcpServers`": { `"vsdbox`": { `"command`": `"$($BinPath -replace '\\','\\')`", `"args`": [`"mcp`"] } } }"
