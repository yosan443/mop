#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# Derive the default version from the workspace Cargo.toml so a release only
# needs a single version bump. VERSION can still be overridden from the env.
WORKSPACE_VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "${ROOT_DIR}/Cargo.toml" | head -n 1)"
VERSION="${VERSION:-${WORKSPACE_VERSION}}"
ARCH="${ARCH:-$(uname -m)}"
TARGET_TAR_DIR="${ROOT_DIR}/target/tarball"
STAGE_DIR="${TARGET_TAR_DIR}/mop-${VERSION}-linux-${ARCH}"

echo "=== Building standalone tarball for mop v${VERSION} (${ARCH}) ==="

# 1. Build web frontend
if [ "${SKIP_WEB:-false}" != "true" ]; then
    echo "--> Building web frontend..."
    cd "${ROOT_DIR}/web"
    if command -v pnpm >/dev/null 2>&1; then
        pnpm install --frozen-lockfile || pnpm install
        pnpm build
    else
        echo "pnpm is required to build web frontend" >&2
        exit 1
    fi
fi

# 2. Build Rust binaries in release mode
RELEASE_BIN="${RELEASE_BIN:-${ROOT_DIR}/target/release}"
if [ "${SKIP_BUILD:-false}" != "true" ]; then
    echo "--> Building Rust binaries (release)..."
    cd "${ROOT_DIR}"
    cargo build --release \
        -p mop-cli \
        -p mop-plugin-helper \
        -p mop-plugin-manga \
        -p mop-plugin-video \
        -p mop-plugin-download \
        -p mop-plugin-torrent \
        -p mop-plugin-hello
fi

mkdir -p "${TARGET_TAR_DIR}"
rm -rf "${STAGE_DIR}" "${TARGET_TAR_DIR}/mop-${VERSION}-linux-${ARCH}.tar.gz"
mkdir -p "${STAGE_DIR}/bin" \
    "${STAGE_DIR}/plugins/mop.manga/${VERSION}/ui" \
    "${STAGE_DIR}/plugins/mop.video/${VERSION}/ui" \
    "${STAGE_DIR}/plugins/mop.download/${VERSION}/ui" \
    "${STAGE_DIR}/plugins/mop.torrent/${VERSION}/ui" \
    "${STAGE_DIR}/plugins/mop.hello/${VERSION}/ui" \
    "${STAGE_DIR}/deploy"

# Copy main binary and privileged plugin helper
cp "${RELEASE_BIN}/mop" "${STAGE_DIR}/bin/mop"
chmod 0755 "${STAGE_DIR}/bin/mop"
cp "${RELEASE_BIN}/mop-plugin-helper" "${STAGE_DIR}/bin/mop-plugin-helper"
chmod 0755 "${STAGE_DIR}/bin/mop-plugin-helper"

# Copy plugins
cp "${RELEASE_BIN}/mop-plugin-manga" "${STAGE_DIR}/plugins/mop.manga/${VERSION}/mop-plugin-manga"
cp "${ROOT_DIR}/plugins/manga/plugin.toml" "${STAGE_DIR}/plugins/mop.manga/${VERSION}/plugin.toml"
cp "${ROOT_DIR}/plugins/manga/ui/index.js" "${STAGE_DIR}/plugins/mop.manga/${VERSION}/ui/index.js"

cp "${RELEASE_BIN}/mop-plugin-video" "${STAGE_DIR}/plugins/mop.video/${VERSION}/mop-plugin-video"
cp "${ROOT_DIR}/plugins/video/plugin.toml" "${STAGE_DIR}/plugins/mop.video/${VERSION}/plugin.toml"
cp "${ROOT_DIR}/plugins/video/ui/index.js" "${STAGE_DIR}/plugins/mop.video/${VERSION}/ui/index.js"

cp "${RELEASE_BIN}/mop-plugin-download" "${STAGE_DIR}/plugins/mop.download/${VERSION}/mop-plugin-download"
cp "${ROOT_DIR}/plugins/download/plugin.toml" "${STAGE_DIR}/plugins/mop.download/${VERSION}/plugin.toml"
cp "${ROOT_DIR}/plugins/download/ui/index.js" "${STAGE_DIR}/plugins/mop.download/${VERSION}/ui/index.js"

cp "${RELEASE_BIN}/mop-plugin-torrent" "${STAGE_DIR}/plugins/mop.torrent/${VERSION}/mop-plugin-torrent"
cp "${ROOT_DIR}/plugins/torrent/plugin.toml" "${STAGE_DIR}/plugins/mop.torrent/${VERSION}/plugin.toml"
cp "${ROOT_DIR}/plugins/torrent/ui/index.js" "${STAGE_DIR}/plugins/mop.torrent/${VERSION}/ui/index.js"

cp "${RELEASE_BIN}/mop-plugin-hello" "${STAGE_DIR}/plugins/mop.hello/${VERSION}/mop-plugin-hello"
cp "${ROOT_DIR}/plugins/hello/plugin.toml" "${STAGE_DIR}/plugins/mop.hello/${VERSION}/plugin.toml"
cp "${ROOT_DIR}/plugins/hello/ui/index.js" "${STAGE_DIR}/plugins/mop.hello/${VERSION}/ui/index.js"

# Copy deploy files
cp "${ROOT_DIR}/deploy/mop.service" "${STAGE_DIR}/deploy/mop.service"
cp "${ROOT_DIR}/deploy/mop-plugin-helper.service" "${STAGE_DIR}/deploy/mop-plugin-helper.service"
cp "${ROOT_DIR}/deploy/50-mop.rules" "${STAGE_DIR}/deploy/50-mop.rules"

# Example config
cat << 'EOF' > "${STAGE_DIR}/config.toml.example"
[server]
bind = "127.0.0.1:8787"

[database]
path = "/var/lib/mop/mop.db"

[auth]
registration = "first_user"
min_password_len = 10
session_hours = 12

[resources.systemd]
units = []
allow_actions = ["start", "stop", "restart"]

[resources.docker]
containers = []
label_selector = "mop.managed=true"
allow_actions = ["start", "stop", "restart"]

# Optional: ntfy-compatible webhook for terminal job notifications.
# The bearer token is read at runtime from a file (0640 root:mop) or an
# environment variable and is never written to the database.
# [notifications.webhook]
# endpoint = "https://ntfy.example.com"
# topic = "mop"
# bearer_file = "/etc/mop/webhook-token"
EOF

# install.sh
cat << 'EOF' > "${STAGE_DIR}/install.sh"
#!/usr/bin/env bash
set -euo pipefail

if [ "$(id -u)" -ne 0 ]; then
    echo "Error: install.sh must be run as root (sudo ./install.sh)" >&2
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DEST="/usr/local/bin/mop"

echo "=== Installing mop ==="

# 1. Groups & Users
echo "--> Creating system users and groups..."
if ! getent group mop >/dev/null; then
    addgroup --system mop
fi
if ! getent group mop-ipc >/dev/null; then
    addgroup --system mop-ipc
fi

if ! getent passwd mop >/dev/null; then
    adduser --system --ingroup mop --home /var/lib/mop --no-create-home --gecos "mop daemon" mop
fi

adduser mop mop-ipc || true
if getent group systemd-journal >/dev/null; then
    adduser mop systemd-journal || true
fi
if getent group docker >/dev/null; then
    adduser mop docker || true
fi

# Dedicated plugin users
if ! getent passwd mop-plugin-manga >/dev/null; then
    adduser --system --ingroup mop-ipc --home /nonexistent --no-create-home --gecos "mop manga plugin" mop-plugin-manga
fi
if ! getent passwd mop-plugin-video >/dev/null; then
    adduser --system --ingroup mop-ipc --home /nonexistent --no-create-home --gecos "mop video plugin" mop-plugin-video
fi
if ! getent passwd mop-plugin-download >/dev/null; then
    adduser --system --ingroup mop-ipc --home /nonexistent --no-create-home --gecos "mop download plugin" mop-plugin-download
fi
if ! getent passwd mop-plugin-torrent >/dev/null; then
    adduser --system --ingroup mop-ipc --home /nonexistent --no-create-home --gecos "mop torrent plugin" mop-plugin-torrent
fi

# 2. Directories
echo "--> Setting up state and configuration directories..."
mkdir -p /etc/mop /var/lib/mop/plugins /var/lib/mop/backups /var/log/mop
# /var/lib/mop is owned by mop (0711): the daemon can create its database
# while dedicated plugin users can traverse but not list it.
# /var/lib/mop/plugins remains root-owned (0755) so that the host provenance
# check keeps trusting packaged plugins. Never chown recursively: plugin data
# directories belong to their own plugin users (group mop-ipc).
chown mop:mop /var/lib/mop
chown root:root /var/lib/mop/plugins
chown mop:mop /var/lib/mop/backups /var/log/mop
chmod 0711 /var/lib/mop
chmod 0750 /var/lib/mop/backups /var/log/mop

# 3. Binary
echo "--> Installing binary to ${BIN_DEST}..."
cp "${SCRIPT_DIR}/bin/mop" "${BIN_DEST}"
chmod 0755 "${BIN_DEST}"
mkdir -p /usr/libexec/mop
cp "${SCRIPT_DIR}/bin/mop-plugin-helper" /usr/libexec/mop/mop-plugin-helper
chmod 0755 /usr/libexec/mop/mop-plugin-helper

# 4. Plugins
echo "--> Installing first-party plugins to /var/lib/mop/plugins..."
cp -r "${SCRIPT_DIR}/plugins/"* /var/lib/mop/plugins/
chown -R root:root /var/lib/mop/plugins
chmod -R 0755 /var/lib/mop/plugins

# Plugin data directories (only create missing ones; never chown existing data)
for dir in /var/lib/mop/manga \
           /var/lib/mop/manga/incoming \
           /var/lib/mop/manga/output \
           /var/lib/mop/manga/unknown \
           /var/lib/mop/manga/work; do
    if [ ! -d "$dir" ]; then
        install -d -o mop-plugin-manga -g mop-ipc -m 0750 "$dir"
    fi
done
for dir in /var/lib/mop/video \
           /var/lib/mop/video/incoming \
           /var/lib/mop/video/output \
           /var/lib/mop/video/work; do
    if [ ! -d "$dir" ]; then
        install -d -o mop-plugin-video -g mop-ipc -m 0750 "$dir"
    fi
done
if [ ! -d /var/lib/mop/downloads ]; then
    install -d -o mop-plugin-download -g mop-ipc -m 0750 /var/lib/mop/downloads
fi
for dir in /var/lib/mop/torrents /var/lib/mop/torrents/output /var/lib/mop/torrents/state; do
    if [ ! -d "$dir" ]; then
        install -d -o mop-plugin-torrent -g mop-ipc -m 0750 "$dir"
    fi
done

# 5. Configuration
if [ ! -f /etc/mop/config.toml ]; then
    echo "--> Installing initial configuration to /etc/mop/config.toml..."
    cp "${SCRIPT_DIR}/config.toml.example" /etc/mop/config.toml
else
    echo "--> Existing /etc/mop/config.toml preserved."
fi
# The web UI applies host config changes as the mop service user.
# Keep the file root-owned while allowing the mop group to write it.
if [ -f /etc/mop/config.toml ]; then
    chown root:mop /etc/mop/config.toml
    chmod 0660 /etc/mop/config.toml
fi

# 6. Polkit rules
if [ -d /etc/polkit-1/rules.d ]; then
    echo "--> Generating polkit rules..."
    "${BIN_DEST}" --config /etc/mop/config.toml polkit-rules --output /etc/polkit-1/rules.d/50-mop.rules || true
    chmod 0644 /etc/polkit-1/rules.d/50-mop.rules 2>/dev/null || true
fi

# 7. systemd service
if [ -d /etc/systemd/system ]; then
    echo "--> Installing systemd service..."
    # Adjust ExecStart path if installing to /usr/local/bin
    sed "s|ExecStart=/usr/bin/mop|ExecStart=${BIN_DEST}|g" "${SCRIPT_DIR}/deploy/mop.service" > /etc/systemd/system/mop.service
    chmod 0644 /etc/systemd/system/mop.service
    cp "${SCRIPT_DIR}/deploy/mop-plugin-helper.service" /etc/systemd/system/mop-plugin-helper.service
    chmod 0644 /etc/systemd/system/mop-plugin-helper.service
    systemctl daemon-reload
    systemctl enable mop-plugin-helper.service
    systemctl restart mop-plugin-helper.service
    systemctl enable mop.service
    echo "--> mop.service and mop-plugin-helper.service enabled. Start mop with: sudo systemctl start mop.service"
fi

echo "=== mop installation complete! ==="
EOF
chmod 0755 "${STAGE_DIR}/install.sh"

# uninstall.sh
cat << 'EOF' > "${STAGE_DIR}/uninstall.sh"
#!/usr/bin/env bash
set -euo pipefail

if [ "$(id -u)" -ne 0 ]; then
    echo "Error: uninstall.sh must be run as root (sudo ./uninstall.sh)" >&2
    exit 1
fi

echo "=== Uninstalling mop ==="

if [ -d /run/systemd/system ]; then
    systemctl stop mop.service 2>/dev/null || true
    systemctl disable mop.service 2>/dev/null || true
    systemctl stop mop-plugin-helper.service 2>/dev/null || true
    systemctl disable mop-plugin-helper.service 2>/dev/null || true
fi

rm -f /etc/systemd/system/mop.service
rm -f /etc/systemd/system/mop-plugin-helper.service
rm -f /usr/libexec/mop/mop-plugin-helper
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload 2>/dev/null || true
fi

rm -f /usr/local/bin/mop
rm -f /etc/polkit-1/rules.d/50-mop.rules
rm -rf /var/lib/mop/plugins

echo "Removed binaries, plugins, polkit rules, and systemd service."
echo "Note: Database (/var/lib/mop/mop.db) and configuration (/etc/mop) were preserved."
echo "To remove all data, run: sudo rm -rf /var/lib/mop /etc/mop /var/log/mop"
echo "=== Uninstallation complete ==="
EOF
chmod 0755 "${STAGE_DIR}/uninstall.sh"

# Pack tarball
echo "--> Creating tarball archive..."
TAR_NAME="mop-${VERSION}-linux-${ARCH}.tar.gz"
tar -czf "${TARGET_TAR_DIR}/${TAR_NAME}" -C "${TARGET_TAR_DIR}" "mop-${VERSION}-linux-${ARCH}"

echo "✓ Built standalone tarball: ${TARGET_TAR_DIR}/${TAR_NAME}"
ls -lh "${TARGET_TAR_DIR}/${TAR_NAME}"
