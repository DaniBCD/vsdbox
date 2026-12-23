#!/usr/bin/env sh
# One-line installer for vsdbox (CLI, MCP server, and AI agent SKILL.md)
# Usage: curl -fsSL https://raw.githubusercontent.com/DaniBCD/vsdbox/main/tools/install.sh | sh

set -eu

REPO="DaniBCD/vsdbox"
INSTALL_DIR="${VSDBOX_INSTALL_DIR:-$HOME/.local/bin}"
RAW_BASE="https://raw.githubusercontent.com/${REPO}/main"

OS="$(uname -s)"
ARCH="$(uname -m)"

case "${OS}" in
  Linux)  OS_TAG="linux" ;;
  Darwin) OS_TAG="macos" ;;
  *)
    echo "Unsupported OS: ${OS}. Install from source with: cargo install --git https://github.com/${REPO} vsdbox-cli" >&2
    exit 1
    ;;
esac

case "${ARCH}" in
  x86_64|amd64)  ARCH_TAG="x86_64" ;;
  arm64|aarch64) ARCH_TAG="aarch64" ;;
  *)
    echo "Unsupported architecture: ${ARCH}. Install from source with: cargo install --git https://github.com/${REPO} vsdbox-cli" >&2
    exit 1
    ;;
esac

ASSET="vsdbox-${OS_TAG}-${ARCH_TAG}"
DOWNLOAD_URL="https://github.com/${REPO}/releases/latest/download/${ASSET}"

mkdir -p "${INSTALL_DIR}"

echo "==> Installing vsdbox (${OS_TAG}/${ARCH_TAG}) to ${INSTALL_DIR}/vsdbox ..."
if curl -fsSL -o "${INSTALL_DIR}/vsdbox" "${DOWNLOAD_URL}" 2>/dev/null; then
  chmod +x "${INSTALL_DIR}/vsdbox"
  echo "    Downloaded prebuilt binary from GitHub Releases."
else
  echo "    No prebuilt release binary found yet for ${ASSET}."
  if command -v cargo >/dev/null 2>&1; then
    echo "==> Building vsdbox from source via cargo..."
    cargo install --git "https://github.com/${REPO}" vsdbox-cli --locked || cargo install --git "https://github.com/${REPO}" vsdbox-cli
    if [ -x "$HOME/.cargo/bin/vsdbox" ]; then
      cp "$HOME/.cargo/bin/vsdbox" "${INSTALL_DIR}/vsdbox"
    fi
  else
    echo "Error: curl download failed and Rust/cargo is not installed." >&2
    echo "Install Rust from https://rustup.rs and re-run this script." >&2
    exit 1
  fi
fi

# Install agent SKILL.md for Claude Code / Codex / generic agents
install_skill() {
  TARGET_DIR="$1"
  mkdir -p "${TARGET_DIR}"
  if curl -fsSL -o "${TARGET_DIR}/SKILL.md" "${RAW_BASE}/skills/vsdbox/SKILL.md" 2>/dev/null; then
    echo "    Installed agent skill -> ${TARGET_DIR}/SKILL.md"
  fi
}

echo "==> Installing AI agent SKILL.md ..."
install_skill "$HOME/.claude/skills/vsdbox"
if [ -d "$HOME/.codex" ]; then
  install_skill "$HOME/.codex/skills/vsdbox"
fi

echo ""
echo "vsdbox installed successfully!"
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    echo ""
    echo "Add ${INSTALL_DIR} to your PATH:"
    echo "  export PATH=\"${INSTALL_DIR}:\$PATH\""
    ;;
esac

echo ""
echo "Quick check:"
echo "  vsdbox spec"
echo ""
echo "MCP server config (Claude Desktop / Cursor / Windsurf):"
cat <<EOF
{
  "mcpServers": {
    "vsdbox": {
      "command": "${INSTALL_DIR}/vsdbox",
      "args": ["mcp"]
    }
  }
}
EOF
