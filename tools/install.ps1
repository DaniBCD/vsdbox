# One-line Windows PowerShell installer for vsdbox (CLI, MCP server, and AI agent SKILL.md)
# Usage: irm https://raw.githubusercontent.com/DaniBCD/vsdbox/main/tools/install.ps1 | iex

$ErrorActionPreference = "Stop"

$Repo = "DaniBCD/vsdbox"
$InstallDir = if ($env:VSDBOX_INSTALL_DIR) { $env:VSDBOX_INSTALL_DIR } else { Join-Path $HOME ".local\bin" }
$BinPath = Join-Path $InstallDir "vsdbox.exe"
$DownloadUrl = "https://github.com/$Repo/releases/latest/download/vsdbox-windows-x86_64.exe"
$SkillUrl = "https://raw.githubusercontent.com/$Repo/main/skills/vsdbox/SKILL.md"

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

Write-Host "==> Installing vsdbox to $BinPath ..."
try {
    Invoke-WebRequest -Uri $DownloadUrl -OutFile $BinPath -UseBasicParsing
    Write-Host "    Downloaded prebuilt binary from GitHub Releases."
} catch {
    Write-Host "    No prebuilt release binary found yet; falling back to cargo install..."
    if (Get-Command cargo -ErrorAction SilentlyContinue) {
        cargo install --git "https://github.com/$Repo" vsdbox-cli
        $CargoBin = Join-Path $HOME ".cargo\bin\vsdbox.exe"
        if (Test-Path $CargoBin) {
            Copy-Item $CargoBin $BinPath -Force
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
Write-Host "vsdbox installed successfully!"
Write-Host "Add $InstallDir to your PATH if not already present, then run: vsdbox spec"
Write-Host ""
Write-Host "MCP server config (Claude Desktop / Cursor):"
Write-Host "{ `"mcpServers`": { `"vsdbox`": { `"command`": `"$($BinPath -replace '\\','\\')`", `"args`": [`"mcp`"] } } }"
